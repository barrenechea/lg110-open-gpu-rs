//! The device object.
//!
//! This module ports the C `struct lg1xx_winsys` device layer
//! (`lg1xx_winsys.c:197`), the winsys object that owns the dup'd file
//! descriptor and the GPU and device info read once at creation. It ports
//! `lg1xx_winsys_create` (`:395`), `lg1xx_winsys_fd` (`:459`),
//! `lg1xx_winsys_get_fd` (`:490`), `lg1xx_winsys_get_device_info` (`:496`) and
//! `lg1xx_query_dev_info` (`:286`).
//!
//! Unit 15b lands the device object and the device info query. The VA manager
//! seeding and the shared-manager registry (`lg1xx_va_share`) land with the
//! winsys object slice, the `last_submit_*` fields with the Submit slice, the
//! `reserve_vmid` and `unreserve_vmid` with a later slice, and the `printf`
//! and `fprintf` diagnostics with the log sink at P7 (`RUST_PORT.md` 6.5).

use core::ffi::c_void;
use core::mem;

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_INFO, GSGPU_HW_IP_GFX, GSGPU_INFO_ACCEL_WORKING, GSGPU_INFO_DEV_INFO,
    GSGPU_INFO_HW_IP_INFO, GSGPU_INFO_VRAM_GTT, Info, InfoDevice, InfoHwIp, InfoQueryHwIp,
    InfoRequest, InfoVramGtt,
};
use rustix::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use rustix::io::fcntl_dupfd_cloexec;

use crate::ioctl::lg1xx_ioctl;

/// The high-segment VA base fallback (`lg1xx_winsys.c:38`), used only when the
/// kernel reports `high_va_offset == 0`. The real base comes from `DEV_INFO`.
const LG1XX_VA_BASE: u64 = 0x1_0000_0000;

/// Mirror of the C `struct lg1xx_device_info` (`lg1xx_winsys.h:50`): the GPU
/// and device info read once at winsys creation. The field order and types
/// follow the C, the `uint32_t` fields as `u32`, the `uint64_t` fields as
/// `u64` and the two `bool` flags as `bool`.
#[repr(C)]
#[derive(Debug, Default)]
pub struct DeviceInfo {
    /// From `LOONGGPU_INFO_DEV_INFO`.
    pub device_id: u32,
    pub family: u32,
    pub num_shader_engines: u32,
    pub num_shader_arrays_per_engine: u32,
    /// kHz.
    pub gpu_counter_freq: u32,
    pub cu_active_number: u32,
    pub enabled_rb_pipes_mask: u32,
    pub num_rb_pipes: u32,
    pub num_hw_gfx_contexts: u32,
    pub virtual_address_offset: u64,
    pub virtual_address_max: u64,
    /// High-segment VA base (the `0x1_` region).
    pub high_va_offset: u64,
    /// High-segment VA ceiling.
    pub high_va_max: u64,
    pub virtual_address_alignment: u32,
    pub gart_page_size: u32,
    pub wave_front_size: u32,
    pub num_shader_visible_vgprs: u32,
    pub num_cu_per_sh: u32,
    pub num_tcc_blocks: u32,
    /// From `LOONGGPU_INFO_HW_IP_INFO` (the gfx ring).
    pub gfx_ib_start_alignment: u32,
    pub gfx_ib_size_alignment: u32,
    pub gfx_available_rings: u32,
    /// From `LOONGGPU_INFO_VRAM_GTT`.
    pub vram_size: u64,
    pub vram_cpu_accessible_size: u64,
    pub gtt_size: u64,
    pub accel_working: bool,
    pub dev_info_valid: bool,
}

/// The device object: owns the dup'd file descriptor and the device info.
///
/// Mirror of the C `struct lg1xx_winsys` (`lg1xx_winsys.c:197`) reduced to the
/// fields this slice ports. The `vamgr` and `va_share` fields land with the
/// winsys object slice and the `last_submit_*` fields with the Submit slice.
#[derive(Debug)]
pub struct Device {
    /// The dup'd descriptor, owned so the screen lifetime is independent of the
    /// loader (`lg1xx_winsys.c:403`). The `OwnedFd` closes it on drop, matching
    /// the C `close(ws->fd)` in `lg1xx_winsys_destroy` (`:486`).
    pub(crate) fd: OwnedFd,
    pub(crate) info: DeviceInfo,
}

impl Device {
    /// Mirror of the C `lg1xx_winsys_create` (`lg1xx_winsys.c:395`): own a
    /// private fd and read the device info once.
    ///
    /// The C dup's the caller fd with `fcntl(fd, F_DUPFD_CLOEXEC, 0)` so the
    /// screen lifetime is independent of the loader. The port dup's it with
    /// `fcntl_dupfd_cloexec`, the same call. The C then queries the device info
    /// and seeds the VA manager. The VA manager seeding lands with the
    /// winsys object slice, so this ports the dup and the query only.
    ///
    /// The C returns `NULL` when the dup fails. The port returns the `io::Error`
    /// from the dup. The device info query never fails the create, it applies
    /// fallbacks when the kernel does not answer, so the query result is not
    /// propagated.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the dup of the caller fd fails, matching the C NULL
    /// return from the dup failure.
    pub fn new(fd: impl AsFd) -> std::io::Result<Device> {
        let owned = fcntl_dupfd_cloexec(fd, 0)?;
        let mut info = DeviceInfo::default();
        query_dev_info(&owned, &mut info);
        Ok(Device { fd: owned, info })
    }

    /// Mirror of the C `lg1xx_winsys_fd` (`lg1xx_winsys.c:459`) and
    /// `lg1xx_winsys_get_fd` (`:490`), which both return the raw fd. The C has
    /// two because `lg1xx_winsys_fd` handles a `NULL` winsys. The Rust device is
    /// owned, so the two collapse to one.
    #[must_use]
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Mirror of the C `lg1xx_winsys_get_device_info` (`lg1xx_winsys.c:496`).
    #[must_use]
    pub fn device_info(&self) -> &DeviceInfo {
        &self.info
    }
}

/// Mirror of the C `lg1xx_query_dev_info` (`lg1xx_winsys.c:286`): read the four
/// INFO queries and fill the device info, applying the C fallbacks when the
/// kernel does not answer. Returns `dev_info_valid`, which the C create ignores.
/// The caller must pass a zeroed info. The C memsets it at `lg1xx_winsys.c:298`.
fn query_dev_info(fd: &OwnedFd, info: &mut DeviceInfo) -> bool {
    let mut accel: u32 = 0;
    let mut accel_arg = info_arg(core::ptr::from_mut(&mut accel), GSGPU_INFO_ACCEL_WORKING);
    if query_ok(fd, &mut accel_arg) {
        info.accel_working = accel != 0;
    }

    let mut dev = InfoDevice::default();
    let mut dev_arg = info_arg(core::ptr::from_mut(&mut dev), GSGPU_INFO_DEV_INFO);
    if query_ok(fd, &mut dev_arg) {
        info.device_id = dev.device_id;
        info.family = dev.family;
        info.num_shader_engines = dev.num_shader_engines;
        info.num_shader_arrays_per_engine = dev.num_shader_arrays_per_engine;
        info.gpu_counter_freq = dev.gpu_counter_freq;
        info.cu_active_number = dev.cu_active_number;
        info.enabled_rb_pipes_mask = dev.enabled_rb_pipes_mask;
        info.num_rb_pipes = dev.num_rb_pipes;
        info.num_hw_gfx_contexts = dev.num_hw_gfx_contexts;
        info.virtual_address_offset = dev.virtual_address_offset;
        info.virtual_address_max = dev.virtual_address_max;
        info.high_va_offset = dev.high_va_offset;
        info.high_va_max = dev.high_va_max;
        info.virtual_address_alignment = dev.virtual_address_alignment;
        info.gart_page_size = dev.gart_page_size;
        info.wave_front_size = dev.wave_front_size;
        info.num_shader_visible_vgprs = dev.num_shader_visible_vgprs;
        info.num_cu_per_sh = dev.num_cu_per_sh;
        info.num_tcc_blocks = dev.num_tcc_blocks;
        info.dev_info_valid = true;
    }

    let mut hwip = InfoHwIp::default();
    let mut hw_arg = hw_ip_arg(core::ptr::from_mut(&mut hwip));
    if query_ok(fd, &mut hw_arg) {
        info.gfx_ib_start_alignment = hwip.ib_start_alignment;
        info.gfx_ib_size_alignment = hwip.ib_size_alignment;
        info.gfx_available_rings = hwip.available_rings;
    }

    let mut vram = InfoVramGtt::default();
    let mut vram_arg = info_arg(core::ptr::from_mut(&mut vram), GSGPU_INFO_VRAM_GTT);
    if query_ok(fd, &mut vram_arg) {
        info.vram_size = vram.vram_size;
        info.vram_cpu_accessible_size = vram.vram_cpu_accessible_size;
        info.gtt_size = vram.gtt_size;
    }

    // Sensible fallbacks if the kernel did not populate the fields, so the
    // screen still loads (`lg1xx_winsys.c:358`).
    if info.virtual_address_offset == 0 {
        info.virtual_address_offset = 0x10_0000;
    }
    if info.virtual_address_alignment == 0 {
        info.virtual_address_alignment = 16384;
    }
    if info.gfx_ib_start_alignment == 0 {
        info.gfx_ib_start_alignment = 32;
    }
    if info.gfx_ib_size_alignment == 0 {
        info.gfx_ib_size_alignment = 8;
    }
    if info.gfx_available_rings == 0 {
        info.gfx_available_rings = 1;
    }
    if info.wave_front_size == 0 {
        info.wave_front_size = 32;
    }
    if info.num_shader_visible_vgprs == 0 {
        info.num_shader_visible_vgprs = 256;
    }
    if info.high_va_offset == 0 {
        info.high_va_offset = LG1XX_VA_BASE;
    }
    if info.high_va_max == 0 {
        // The C `+` wraps on u64 overflow (`lg1xx_winsys.c:382`). The port
        // wraps too. The high segment base is a small VA offset, so the wrap is
        // not reached in practice, but the port matches the C operator.
        info.high_va_max = (info.high_va_offset & !0xffff_ffff_u64).wrapping_add(0x1_0000_0000);
    }

    info.dev_info_valid
}

/// Build the `Info` ioctl argument for a query whose result the kernel writes to
/// `result`, mirroring the C compound-literal form (`lg1xx_winsys.c:301`). The
/// request union is zeroed, matching the C `= {0}`.
#[expect(
    clippy::as_conversions,
    reason = "the kernel uapi Info stores the return pointer as u64"
)]
fn info_arg<T>(result: *mut T, query: u32) -> Info {
    // SAFETY: InfoRequest is a union of zeroable integer fields, so the zeroed
    // value is valid, matching the C `= {0}`.
    let request = unsafe { mem::zeroed::<InfoRequest>() };
    Info {
        return_pointer: result as u64,
        // INFALLIBLE: the largest result struct, InfoDevice, is 352 bytes, far
        // below u32::MAX, so the size fits a u32 and the fallback is unreachable.
        return_size: u32::try_from(size_of::<T>()).unwrap_or(u32::MAX),
        query,
        request,
    }
}

/// Build the `Info` ioctl argument for the `HW_IP` query, the only query whose
/// request carries a ring selection. The C sets `query_hw_ip.type` to the gfx
/// ring and `.ip_instance` to 0 (`lg1xx_winsys.c:340-341`).
fn hw_ip_arg(result: *mut InfoHwIp) -> Info {
    let mut info = info_arg(result, GSGPU_INFO_HW_IP_INFO);
    info.request.query_hw_ip = InfoQueryHwIp {
        r#type: GSGPU_HW_IP_GFX,
        ip_instance: 0,
    };
    info
}

/// Run one INFO query and report whether the kernel accepted it. The C checks
/// `lg1xx_ioctl(...) == 0` (`lg1xx_winsys.c:305`), so only a zero return counts
/// as success.
fn query_ok<F: AsFd>(fd: F, arg: &mut Info) -> bool {
    // SAFETY: the fd is a live descriptor and arg points at a live Info the
    // kernel reads, writing the result through its return_pointer, matching the
    // lg1xx_ioctl contract.
    unsafe {
        lg1xx_ioctl(
            fd,
            DRM_IOCTL_GSGPU_INFO,
            core::ptr::from_mut(arg).cast::<c_void>(),
        )
    }
    .is_ok_and(|value| value == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens `/dev/null` read-only, which has no gsgpu ioctl, so every INFO
    /// query fails and the device info falls back to the C defaults.
    fn null_device() -> Device {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        Device::new(&fd).expect("device new")
    }

    /// The device dup's the caller fd, so the device fd is a different
    /// descriptor that shares the same open file description, and the dup sets
    /// close-on-exec like the C `F_DUPFD_CLOEXEC`.
    /// Negative control: using the caller fd without dup'ing fails the first
    /// assert, and a dup without CLOEXEC fails the second.
    #[test]
    fn device_new_dups_the_fd() {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        let device = Device::new(&fd).expect("device new");
        assert_ne!(device.fd(), fd.as_raw_fd());
        assert!(
            rustix::io::fcntl_getfd(&device.fd)
                .expect("getfd")
                .contains(rustix::io::FdFlags::CLOEXEC)
        );
    }

    /// When the kernel does not answer the INFO queries, the device info takes
    /// the C fallback values, so the screen still loads, and the fields the C
    /// does not fall back stay zero.
    /// Negative control: dropping any fallback arm fails the value asserts, and
    /// an extra fallback on a non-fallback field fails the zero asserts.
    #[test]
    fn device_new_applies_the_device_info_fallbacks() {
        let device = null_device();
        let info = device.device_info();
        assert!(!info.dev_info_valid);
        assert!(!info.accel_working);
        assert_eq!(info.virtual_address_offset, 0x10_0000);
        assert_eq!(info.virtual_address_alignment, 16384);
        assert_eq!(info.gfx_ib_start_alignment, 32);
        assert_eq!(info.gfx_ib_size_alignment, 8);
        assert_eq!(info.gfx_available_rings, 1);
        assert_eq!(info.wave_front_size, 32);
        assert_eq!(info.num_shader_visible_vgprs, 256);
        assert_eq!(info.high_va_offset, LG1XX_VA_BASE);
        assert_eq!(info.high_va_max, 0x2_0000_0000);
        // The C has nine fallbacks and leaves the rest at zero through the
        // memset (lg1xx_winsys.c:298), so every non-fallback field stays 0.
        assert_eq!(info.device_id, 0);
        assert_eq!(info.family, 0);
        assert_eq!(info.num_shader_engines, 0);
        assert_eq!(info.num_shader_arrays_per_engine, 0);
        assert_eq!(info.gpu_counter_freq, 0);
        assert_eq!(info.cu_active_number, 0);
        assert_eq!(info.enabled_rb_pipes_mask, 0);
        assert_eq!(info.num_rb_pipes, 0);
        assert_eq!(info.num_hw_gfx_contexts, 0);
        assert_eq!(info.virtual_address_max, 0);
        assert_eq!(info.gart_page_size, 0);
        assert_eq!(info.num_cu_per_sh, 0);
        assert_eq!(info.num_tcc_blocks, 0);
        assert_eq!(info.vram_size, 0);
        assert_eq!(info.vram_cpu_accessible_size, 0);
        assert_eq!(info.gtt_size, 0);
    }

    /// The Info argument carries the result pointer, the result size and the
    /// query number to the kernel, so each query is told the size of its own
    /// result struct.
    /// Negative control: a fixed size in `info_arg` fails the arms whose struct
    /// is not that size.
    #[expect(
        clippy::as_conversions,
        reason = "the result pointer is stored as u64 and the size is compared as usize"
    )]
    #[test]
    fn info_arg_sets_pointer_size_and_query() {
        let mut accel: u32 = 0;
        let accel_arg = info_arg(core::ptr::from_mut(&mut accel), GSGPU_INFO_ACCEL_WORKING);
        assert_eq!(
            accel_arg.return_pointer,
            core::ptr::from_mut(&mut accel) as u64
        );
        assert_eq!(accel_arg.return_size as usize, size_of::<u32>());
        assert_eq!(accel_arg.query, GSGPU_INFO_ACCEL_WORKING);

        let mut dev = InfoDevice::default();
        let dev_arg = info_arg(core::ptr::from_mut(&mut dev), GSGPU_INFO_DEV_INFO);
        assert_eq!(dev_arg.return_pointer, core::ptr::from_mut(&mut dev) as u64);
        assert_eq!(dev_arg.return_size as usize, size_of::<InfoDevice>());
        assert_eq!(dev_arg.query, GSGPU_INFO_DEV_INFO);

        let mut hwip = InfoHwIp::default();
        let hw_arg = info_arg(core::ptr::from_mut(&mut hwip), GSGPU_INFO_HW_IP_INFO);
        assert_eq!(hw_arg.return_pointer, core::ptr::from_mut(&mut hwip) as u64);
        assert_eq!(hw_arg.return_size as usize, size_of::<InfoHwIp>());
        assert_eq!(hw_arg.query, GSGPU_INFO_HW_IP_INFO);

        let mut vram = InfoVramGtt::default();
        let vram_arg = info_arg(core::ptr::from_mut(&mut vram), GSGPU_INFO_VRAM_GTT);
        assert_eq!(
            vram_arg.return_pointer,
            core::ptr::from_mut(&mut vram) as u64
        );
        assert_eq!(vram_arg.return_size as usize, size_of::<InfoVramGtt>());
        assert_eq!(vram_arg.query, GSGPU_INFO_VRAM_GTT);
    }

    /// The `HW_IP` query selects the gfx ring in the request union, so the
    /// kernel answers for the gfx ring and not another. `GSGPU_HW_IP_GFX` is 0,
    /// so the test cannot distinguish an explicit set from the zeroed default,
    /// though both yield the same bytes.
    /// Negative control: a wrong ring type in `hw_ip_arg` fails the first assert.
    #[test]
    fn hw_ip_arg_selects_the_gfx_ring() {
        let mut hwip = InfoHwIp::default();
        let hw_arg = hw_ip_arg(core::ptr::from_mut(&mut hwip));
        // SAFETY: hw_ip_arg just wrote query_hw_ip, so the union field is
        // initialized and the read is safe.
        let selection = unsafe { hw_arg.request.query_hw_ip };
        assert_eq!(selection.r#type, GSGPU_HW_IP_GFX);
        assert_eq!(selection.ip_instance, 0);
        assert_eq!(hw_arg.query, GSGPU_INFO_HW_IP_INFO);
    }
}
