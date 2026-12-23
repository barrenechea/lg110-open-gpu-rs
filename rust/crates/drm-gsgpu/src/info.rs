use std::ffi::{c_int, c_uint, c_void};

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_INFO, GSGPU_GEM_CREATE_CPU_ACCESS_REQUIRED, GSGPU_GEM_DOMAIN_GTT,
    GSGPU_GEM_DOMAIN_VRAM, GSGPU_INFO_CRTC_FROM_ID, GSGPU_INFO_DEV_INFO, GSGPU_INFO_FW_VERSION,
    GSGPU_INFO_GDS_CONFIG, GSGPU_INFO_GTT_USAGE, GSGPU_INFO_HW_IP_COUNT, GSGPU_INFO_HW_IP_INFO,
    GSGPU_INFO_READ_MMR_REG, GSGPU_INFO_SENSOR, GSGPU_INFO_VIS_VRAM_USAGE, GSGPU_INFO_VRAM_GTT,
    GSGPU_INFO_VRAM_USAGE, Info, InfoDevice, InfoFirmware, InfoGds, InfoHwIp, InfoModeCrtc,
    InfoQueryHwIp, InfoReadMmrReg, InfoRequest, InfoSensor, InfoVramGtt, QueryFw,
};

use crate::device::{Device, DeviceFd};
use crate::drm;
use crate::types::{GdsResourceInfo, GpuInfo, HeapInfo};

/// Issues one INFO query and returns 0 or a negated errno.
///
/// # Safety
///
/// `value` must be valid for writes of `size` bytes.
unsafe fn query(
    fd: &DeviceFd,
    query: u32,
    request: InfoRequest,
    size: u32,
    value: *mut c_void,
) -> c_int {
    let mut info = Info {
        return_pointer: address(value),
        return_size: size,
        query,
        request,
    };
    // SAFETY: INFO takes an `Info`, and the caller vouches for the return buffer.
    unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_INFO, &mut info) }
}

#[expect(
    clippy::as_conversions,
    reason = "the kernel takes the pointer as a u64 and writes through it"
)]
fn address(value: *mut c_void) -> u64 {
    value as u64
}

pub(crate) fn no_request() -> InfoRequest {
    InfoRequest {
        query_fw: QueryFw::default(),
    }
}

/// Queries a value of a uAPI type.
pub(crate) fn query_value<T: UapiValue>(
    fd: &DeviceFd,
    id: u32,
    request: InfoRequest,
    value: &mut T,
) -> c_int {
    // INFALLIBLE: the largest uAPI value is a few hundred bytes.
    let size = u32::try_from(size_of::<T>()).unwrap_or(u32::MAX);
    // SAFETY: `value` has `size` bytes, and any bytes are a valid `T`.
    unsafe { query(fd, id, request, size, (&raw mut *value).cast()) }
}

/// A type the kernel can write any bytes to.
///
/// # Safety
///
/// Every bit pattern must be a valid value of the type.
pub(crate) unsafe trait UapiValue {}

// SAFETY: an integer.
unsafe impl UapiValue for u32 {}
// SAFETY: an integer.
unsafe impl UapiValue for u64 {}
// SAFETY: a struct of integers.
unsafe impl UapiValue for InfoDevice {}
// SAFETY: a struct of integers.
unsafe impl UapiValue for InfoFirmware {}
// SAFETY: a struct of integers.
unsafe impl UapiValue for InfoGds {}
// SAFETY: a struct of integers.
unsafe impl UapiValue for InfoVramGtt {}

pub(crate) fn query_device(fd: &DeviceFd) -> Result<InfoDevice, c_int> {
    let mut device = InfoDevice::default();
    match query_value(fd, GSGPU_INFO_DEV_INFO, no_request(), &mut device) {
        0 => Ok(device),
        code => Err(code),
    }
}

impl From<&InfoDevice> for GpuInfo {
    fn from(device: &InfoDevice) -> Self {
        Self {
            asic_id: device.device_id,
            chip_rev: device.chip_rev,
            chip_external_rev: device.external_rev,
            family_id: device.family,
            ids_flags: device.ids_flags,
            max_engine_clk: device.max_engine_clock,
            max_memory_clk: device.max_memory_clock,
            num_shader_engines: device.num_shader_engines,
            num_shader_arrays_per_engine: device.num_shader_arrays_per_engine,
            num_hw_gfx_contexts: device.num_hw_gfx_contexts,
            rb_pipes: device.num_rb_pipes,
            enabled_rb_pipes_mask: device.enabled_rb_pipes_mask,
            gpu_counter_freq: device.gpu_counter_freq,
            cu_active_number: device.cu_active_number,
            cu_ao_mask: device.cu_ao_mask,
            cu_bitmap: device.cu_bitmap,
            vram_type: device.vram_type,
            vram_bit_width: device.vram_bit_width,
            ce_ram_size: device.ce_ram_size,
            vce_harvest_config: device.vce_harvest_config,
            pci_rev_id: device.pci_rev,
            ..Self::default()
        }
    }
}

/// Queries one kernel value by its `GSGPU_INFO` id.
///
/// # Safety
///
/// `dev` must be a live device handle and `value` valid for writes of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_info(
    dev: *mut Device,
    info_id: c_uint,
    size: c_uint,
    value: *mut c_void,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller vouches for `value`.
    unsafe { query(fd, info_id, no_request(), size, value) }
}

/// Finds the index of a display controller from its KMS id.
///
/// # Safety
///
/// `dev` must be a live device handle and `result` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_crtc_from_id(
    dev: *mut Device,
    id: c_uint,
    result: *mut i32,
) -> c_int {
    let mut request = no_request();
    request.mode_crtc = InfoModeCrtc { id, pad: 0 };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller passes room for one i32.
    unsafe { query(fd, GSGPU_INFO_CRTC_FROM_ID, request, 4, result.cast()) }
}

/// Reads a run of memory mapped registers.
///
/// # Safety
///
/// `dev` must be a live device handle and `values` valid for writes of `count` words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_read_mm_registers(
    dev: *mut Device,
    dword_offset: c_uint,
    count: c_uint,
    instance: u32,
    flags: u32,
    values: *mut u32,
) -> c_int {
    let mut request = no_request();
    request.read_mmr_reg = InfoReadMmrReg {
        dword_offset,
        count,
        instance,
        flags,
    };
    let size = count.wrapping_mul(4);
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller passes room for `count` words.
    unsafe { query(fd, GSGPU_INFO_READ_MMR_REG, request, size, values.cast()) }
}

/// Counts the instances of a hardware block.
///
/// # Safety
///
/// `dev` must be a live device handle and `count` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_hw_ip_count(
    dev: *mut Device,
    r#type: c_uint,
    count: *mut u32,
) -> c_int {
    let mut request = no_request();
    request.query_hw_ip = InfoQueryHwIp {
        r#type,
        ip_instance: 0,
    };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller passes room for one u32.
    unsafe { query(fd, GSGPU_INFO_HW_IP_COUNT, request, 4, count.cast()) }
}

/// Describes one instance of a hardware block.
///
/// # Safety
///
/// `dev` must be a live device handle and `info` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_hw_ip_info(
    dev: *mut Device,
    r#type: c_uint,
    ip_instance: c_uint,
    info: *mut InfoHwIp,
) -> c_int {
    let mut request = no_request();
    request.query_hw_ip = InfoQueryHwIp {
        r#type,
        ip_instance,
    };
    // INFALLIBLE: the struct is 32 bytes.
    let size = u32::try_from(size_of::<InfoHwIp>()).unwrap_or(u32::MAX);
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller passes room for one `InfoHwIp`.
    unsafe { query(fd, GSGPU_INFO_HW_IP_INFO, request, size, info.cast()) }
}

/// Queries the version of one firmware image.
///
/// # Safety
///
/// `dev` must be a live device handle, `version` and `feature` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_firmware_version(
    dev: *mut Device,
    fw_type: c_uint,
    ip_instance: c_uint,
    index: c_uint,
    version: *mut u32,
    feature: *mut u32,
) -> c_int {
    let mut request = no_request();
    request.query_fw = QueryFw {
        fw_type,
        ip_instance,
        index,
        pad: 0,
    };
    let mut firmware = InfoFirmware::default();
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    let code = query_value(fd, GSGPU_INFO_FW_VERSION, request, &mut firmware);
    if code != 0 {
        return code;
    }
    // SAFETY: the caller passes a valid pointer.
    unsafe { *version = firmware.ver };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *feature = firmware.feature };
    0
}

/// Copies the device description read when the device was opened.
///
/// # Safety
///
/// `dev` must be null or a live device handle, `info` null or valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_gpu_info(dev: *mut Device, info: *mut GpuInfo) -> c_int {
    if dev.is_null() || info.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the handle is live, since it is not null.
    let device_info = unsafe { (*dev).info };
    // SAFETY: the pointer is valid, since it is not null.
    unsafe { *info = device_info };
    0
}

/// Queries the size and use of a memory heap.
///
/// # Safety
///
/// `dev` must be a live device handle and `info` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_heap_info(
    dev: *mut Device,
    heap: u32,
    flags: u32,
    info: *mut HeapInfo,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    let mut sizes = InfoVramGtt::default();
    let code = query_value(fd, GSGPU_INFO_VRAM_GTT, no_request(), &mut sizes);
    if code != 0 {
        return code;
    }
    let is_cpu_visible = u64::from(flags) & GSGPU_GEM_CREATE_CPU_ACCESS_REQUIRED != 0;
    let (heap_size, usage_id) = match u64::from(heap) {
        GSGPU_GEM_DOMAIN_VRAM if is_cpu_visible => {
            (sizes.vram_cpu_accessible_size, GSGPU_INFO_VIS_VRAM_USAGE)
        }
        GSGPU_GEM_DOMAIN_VRAM => (sizes.vram_size, GSGPU_INFO_VRAM_USAGE),
        GSGPU_GEM_DOMAIN_GTT => (sizes.gtt_size, GSGPU_INFO_GTT_USAGE),
        _ => return -libc::EINVAL,
    };
    // SAFETY: the caller passes a valid pointer.
    unsafe { (*info).heap_size = heap_size };
    // SAFETY: the caller passes a valid pointer.
    unsafe { (*info).max_allocation = sizes.vram_cpu_accessible_size };
    let mut heap_usage = 0_u64;
    let code = query_value(fd, usage_id, no_request(), &mut heap_usage);
    if code == 0 {
        // SAFETY: the caller passes a valid pointer.
        unsafe { (*info).heap_usage = heap_usage };
    }
    code
}

/// Queries how the on-chip shared memory is split.
///
/// # Safety
///
/// `dev` must be a live device handle and `gds_info` null or valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_gds_info(
    dev: *mut Device,
    gds_info: *mut GdsResourceInfo,
) -> c_int {
    if gds_info.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    let mut config = InfoGds::default();
    let code = query_value(fd, GSGPU_INFO_GDS_CONFIG, no_request(), &mut config);
    if code != 0 {
        return code;
    }
    let resources = GdsResourceInfo {
        gds_gfx_partition_size: config.gds_gfx_partition_size,
        compute_partition_size: config.compute_partition_size,
        gds_total_size: config.gds_total_size,
        gws_per_gfx_partition: config.gws_per_gfx_partition,
        gws_per_compute_partition: config.gws_per_compute_partition,
        oa_per_gfx_partition: config.oa_per_gfx_partition,
        oa_per_compute_partition: config.oa_per_compute_partition,
    };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *gds_info = resources };
    0
}

/// Reads one sensor.
///
/// # Safety
///
/// `dev` must be a live device handle and `value` valid for writes of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_sensor_info(
    dev: *mut Device,
    sensor_type: c_uint,
    size: c_uint,
    value: *mut c_void,
) -> c_int {
    let mut request = no_request();
    request.sensor_info = InfoSensor {
        r#type: sensor_type,
    };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: the caller vouches for `value`.
    unsafe { query(fd, GSGPU_INFO_SENSOR, request, size, value) }
}
