use std::ffi::{CString, OsString, c_char, c_int, c_uint, c_void};
use std::ptr;
use std::sync::{Arc, Mutex, Weak};

use lg1xx_uapi::{GSGPU_INFO_ACCEL_WORKING, InfoDevice};

use crate::asic_ids;
use crate::bo::BoTable;
use crate::drm::{self, DeviceFd, lock, message};
use crate::info;
use crate::types::{GSGPU_GPU_VA_RANGE_GENERAL, GSGPU_SW_INFO_ADDRESS32_HI, GpuInfo};
use crate::va::VaManagers;

/// Words before `dev_info` in the C `struct gsgpu_device` (`gsgpu_internal.h`).
const C_PREFIX_WORDS: usize = 11;

static DEVICES: Mutex<Vec<Weak<Device>>> = Mutex::new(Vec::new());

// The C test program reads `info` through the handle (`tests/gsgpu/gsgpu_test.c`,
// `tests/gsgpu/vm_tests.c`), so `info` keeps its C offset.
#[repr(C)]
#[derive(Debug)]
pub struct Device {
    c_prefix: [u64; C_PREFIX_WORDS],
    pub(crate) dev_info: InfoDevice,
    pub(crate) info: GpuInfo,
    pub(crate) fd: DeviceFd,
    pub(crate) flink_fd: Mutex<Option<DeviceFd>>,
    major_version: u32,
    minor_version: u32,
    primary_node_name: Option<OsString>,
    marketing_name: Option<CString>,
    pub(crate) bo_table: Mutex<BoTable>,
    pub(crate) va_managers: VaManagers,
}

impl Device {
    /// Opens a device of its own for a file descriptor.
    fn new(fd: c_int, primary_node_name: Option<OsString>) -> Result<Self, c_int> {
        let Some([major, minor, patch_level]) = drm::version(fd) else {
            message("gsgpu_device_initialize: drmGetVersion failed\n");
            return Err(-libc::EBADF);
        };
        if !matches!(major, 0 | 1) {
            message(format!(
                "gsgpu_device_initialize: DRM version is {major}.{minor}.{patch_level} but this \
                 driver is only compatible with 0.x.x / 1.x.x.\n"
            ));
            return Err(-libc::EBADF);
        }
        let fd = DeviceFd::duplicate(fd);

        let mut accel_working = 0_u32;
        let code = info::query_value(
            &fd,
            GSGPU_INFO_ACCEL_WORKING,
            info::no_request(),
            &mut accel_working,
        );
        if code != 0 {
            return Err(failed("gsgpu_query_info(ACCEL_WORKING)", code));
        }
        if accel_working == 0 {
            message("gsgpu_device_initialize: GSGPU_INFO_ACCEL_WORKING = 0\n");
            return Err(-libc::EBADF);
        }
        let dev_info = info::query_device(&fd).inspect_err(|_| {
            message("gsgpu_device_initialize: gsgpu_query_gpu_info_init failed\n");
        })?;
        let info = GpuInfo::from(&dev_info);
        Ok(Self {
            c_prefix: [0; C_PREFIX_WORDS],
            va_managers: VaManagers::new(&dev_info),
            dev_info,
            marketing_name: asic_ids::marketing_name(info.asic_id, info.pci_rev_id),
            info,
            fd,
            flink_fd: Mutex::new(None),
            major_version: major.cast_unsigned(),
            minor_version: minor.cast_unsigned(),
            primary_node_name,
            bo_table: Mutex::default(),
        })
    }
}

/// Reports a failed step of `gsgpu_device_initialize` and passes its code on.
fn failed(step: &str, code: c_int) -> c_int {
    message(format!("gsgpu_device_initialize: {step} failed ({code})\n"));
    code
}

/// Returns the open device behind a file descriptor, or opens it.
fn find_or_open(devices: &mut Vec<Weak<Device>>, fd: c_int) -> Result<Arc<Device>, c_int> {
    let is_authenticated =
        drm::is_authenticated(fd).map_err(|code| failed("gsgpu_get_auth (1)", code))?;
    let primary_node_name = drm::primary_node_name(fd);
    let open = devices
        .iter()
        .filter_map(Weak::upgrade)
        .find(|device| device.primary_node_name == primary_node_name);
    if let Some(device) = open {
        let is_device_authenticated = drm::is_authenticated(device.fd.0)
            .map_err(|code| failed("gsgpu_get_auth (2)", code))?;
        if is_authenticated && !is_device_authenticated {
            *lock(&device.flink_fd) = Some(DeviceFd::duplicate(fd));
        }
        return Ok(device);
    }
    let device = Arc::new(Device::new(fd, primary_node_name)?);
    devices.push(Arc::downgrade(&device));
    Ok(device)
}

/// Opens the device behind a file descriptor, once per device.
///
/// # Safety
///
/// The three pointers must be valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_device_initialize(
    fd: c_int,
    major_version: *mut u32,
    minor_version: *mut u32,
    device_handle: *mut *mut Device,
) -> c_int {
    // SAFETY: the caller passes a valid pointer.
    unsafe { *device_handle = ptr::null_mut() };
    let device = match find_or_open(&mut lock(&DEVICES), fd) {
        Ok(device) => device,
        Err(code) => return code,
    };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *major_version = device.major_version };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *minor_version = device.minor_version };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *device_handle = Arc::into_raw(device).cast_mut() };
    0
}

/// Drops one reference to a device and closes it with the last one.
///
/// # Safety
///
/// `device_handle` must be null or hold a reference from `gsgpu_device_initialize`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_device_deinitialize(device_handle: *mut Device) -> c_int {
    if device_handle.is_null() {
        return 0;
    }
    let mut devices = lock(&DEVICES);
    // SAFETY: the handle came from `Arc::into_raw` and the caller gives up its reference.
    drop(unsafe { Arc::from_raw(device_handle) });
    devices.retain(|device| device.strong_count() > 0);
    0
}

/// Returns the product name of the device, or null.
///
/// # Safety
///
/// `dev` must be a live device handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_get_marketing_name(dev: *mut Device) -> *const c_char {
    // SAFETY: the caller passes a live handle.
    let device = unsafe { &*dev };
    device
        .marketing_name
        .as_ref()
        .map_or(ptr::null(), |name| name.as_ptr())
}

/// Queries a value the library knows without the kernel.
///
/// # Safety
///
/// `dev` must be a live device handle and `value` valid for the write of a `u32`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_sw_info(
    dev: *mut Device,
    info: c_uint,
    value: *mut c_void,
) -> c_int {
    if info != GSGPU_SW_INFO_ADDRESS32_HI {
        return -libc::EINVAL;
    }
    // SAFETY: the caller passes a live handle.
    let managers = unsafe { &(*dev).va_managers };
    let end = match managers.high_32.end.0 {
        0 => managers.low_32.end.0,
        high_end => high_end,
    };
    // INFALLIBLE: the shift leaves 32 bits.
    let address32_hi = u32::try_from(end.wrapping_sub(1) >> 32).unwrap_or(u32::MAX);
    // SAFETY: the caller passes a valid pointer.
    unsafe { *value.cast::<u32>() = address32_hi };
    0
}

/// Returns the bounds of the general GPU address range.
///
/// # Safety
///
/// `dev` must be a live device handle, `start` and `end` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_va_range_query(
    dev: *mut Device,
    r#type: c_uint,
    start: *mut u64,
    end: *mut u64,
) -> c_int {
    if r#type != GSGPU_GPU_VA_RANGE_GENERAL {
        return -libc::EINVAL;
    }
    // SAFETY: the caller passes a live handle.
    let dev_info = unsafe { &(*dev).dev_info };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *start = dev_info.virtual_address_offset };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *end = dev_info.virtual_address_max };
    0
}

#[cfg(test)]
impl Device {
    /// Makes a device that has no file.
    pub(crate) fn without_file(dev_info: &InfoDevice) -> Self {
        Self {
            c_prefix: [0; C_PREFIX_WORDS],
            va_managers: VaManagers::new(dev_info),
            info: GpuInfo::from(dev_info),
            dev_info: *dev_info,
            marketing_name: None,
            fd: DeviceFd(-1),
            flink_fd: Mutex::new(None),
            major_version: 0,
            minor_version: 0,
            primary_node_name: None,
            bo_table: Mutex::default(),
        }
    }
}
