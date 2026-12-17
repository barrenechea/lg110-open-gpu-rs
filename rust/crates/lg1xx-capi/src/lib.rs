//! The LG110 C API.
//!
//! This crate is the narrow hand-written C surface the C Gallium frontend
//! calls over the Rust crates, NAK style (`RUST_PORT.md` 5.3 and 6.5). The
//! frontend links the Rust static libraries and calls them only through the
//! hand-written header `include/lg1xx_rs.h`, like `nak.h`.
//!
//! Unit 17 opens the crate with the winsys device surface, the `extern "C"`
//! entries the C frontend calls at screen creation: the device handle
//! (`lg1xx_rs_device_new`), the fd accessor (`lg1xx_rs_device_fd`), the device
//! info query (`lg1xx_rs_device_info`) and the destroy
//! (`lg1xx_rs_device_destroy`), mirroring the C `lg1xx_winsys_create`,
//! `lg1xx_winsys_fd`, `lg1xx_winsys_get_device_info` and
//! `lg1xx_winsys_destroy` (`lg1xx_winsys.c`). The Rust winsys device is owned,
//! so the two C fd accessors (`lg1xx_winsys_fd` and `lg1xx_winsys_get_fd`)
//! collapse to one.
//!
//! Unit 18 adds the device VA and VM surface: the VMID reserve and release and
//! the VA alloc and reserve, mirroring the C `lg1xx_winsys_reserve_vmid`,
//! `lg1xx_winsys_unreserve_vmid`, `lg1xx_winsys_va_alloc` and
//! `lg1xx_winsys_va_reserve` (`lg1xx_winsys.c`).
//!
//! No panic crosses an `extern "C"` entry (`RUST_PORT.md` 4.2): each entry is
//! `catch_unwind`-free by construction, with no `unwrap`, `expect` or indexing
//! panic on external input, and returns the C error convention, a NULL handle on
//! a failed create.

use std::ffi::c_int;
use std::os::fd::BorrowedFd;
use std::ptr;

use lg1xx_winsys::device::{Device, DeviceInfo};

/// Create a device over the C ABI, the entry the Gallium frontend calls at
/// screen creation.
///
/// Mirrors the C `lg1xx_winsys_create` (`lg1xx_winsys.c:396`): dups the caller
/// fd, queries the device info and seeds the VA manager. On success returns the
/// device handle the C side holds as an opaque `lg1xx_rs_device *`. On failure
/// returns NULL, matching the C NULL return from the dup failure (`:407`) and
/// the VA manager init failure (`:452`).
///
/// # Safety
///
/// `fd` is the descriptor the C `lg1xx_winsys_create` dups with
/// `F_DUPFD_CLOEXEC` into `ws->fd` (`:404`), and the call is sound for any
/// `fd`. [`BorrowedFd::borrow_raw`] cannot wrap -1, so
/// a negative fd returns NULL before the borrow, matching the C where the dup of
/// a negative fd fails with `EBADF` (`:404`). For a non-negative fd the borrow
/// does not consume the caller fd, matching the C `F_DUPFD_CLOEXEC` dup into
/// `ws->fd` (`:404`). An fd that is not open fails the [`Device::new`] dup, so
/// the create returns NULL like the C. The caller owns the returned handle and
/// releases it with [`lg1xx_rs_device_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_new(fd: c_int) -> *mut Device {
    // BorrowedFd::borrow_raw cannot wrap -1, and the C dup of a negative fd
    // fails with EBADF (lg1xx_winsys.c:404), so a negative fd returns NULL
    // before the borrow, matching the C.
    if fd < 0 {
        return ptr::null_mut();
    }
    // SAFETY: fd is non-negative per the guard above, so borrow_raw wraps it as
    // a borrow without the -1 panic, the Device::new dup does not consume it,
    // and an fd that is not open fails the dup inside Device::new rather than
    // here.
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    match Device::new(borrowed) {
        Ok(device) => Box::into_raw(Box::new(device)),
        Err(_) => ptr::null_mut(),
    }
}

/// Return the device fd over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_fd` (`lg1xx_winsys.c:460`), which returns
/// `ws ? ws->fd : -1`. Returns -1 for a NULL handle. The Rust device is owned,
/// so this collapses the two C fd accessors (`lg1xx_winsys_fd` and
/// `lg1xx_winsys_get_fd`) into one.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle returned by
/// [`lg1xx_rs_device_new`] and not yet destroyed. The NULL arm returns -1
/// without a deref. The non-NULL arm reads the fd through [`Device::fd`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_fd(dev: *const Device) -> c_int {
    if dev.is_null() {
        return -1;
    }
    // SAFETY: dev is non-NULL per the check above, so the deref is valid and
    // the fd() read borrows the device, matching the C ws->fd read.
    unsafe { (*dev).fd() }
}

/// Return the device info over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_get_device_info` (`lg1xx_winsys.c:497`), which
/// returns `&ws->info`. The returned pointer is owned by the device and valid
/// for its lifetime, released with [`lg1xx_rs_device_destroy`].
///
/// # Safety
///
/// `dev` must be a valid device handle returned by [`lg1xx_rs_device_new`] and
/// not yet destroyed. The [`Device::device_info`] read borrows the info, and
/// the pointer cast is sound because the Rust [`DeviceInfo`] and the C
/// `struct lg1xx_device_info` are both `#[repr(C)]` over the same fields,
/// pinned by the layout test below.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_info(dev: *const Device) -> *const DeviceInfo {
    // SAFETY: the caller guarantees dev is a valid device, so the deref is
    // valid. The device_info() read borrows the info, matching the C &ws->info
    // read (lg1xx_winsys.c:499).
    ptr::from_ref(unsafe { (*dev).device_info() })
}

/// Destroy the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_destroy` (`lg1xx_winsys.c:466`). A NULL handle is
/// a no-op, the C `if (!ws) return`. Reclaims the [`Device`] so its `Drop` runs,
/// the wait-trace dump, the VA manager release and the fd close
/// (`device.rs:585`), matching the C destroy body.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle returned by
/// [`lg1xx_rs_device_new`] and not yet destroyed. The NULL arm returns without a
/// reclaim. The non-NULL arm reclaims the Box the create allocated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_destroy(dev: *mut Device) {
    if dev.is_null() {
        return;
    }
    // SAFETY: dev is non-NULL per the check above and points to the Box the
    // create allocated, so from_raw reclaims it and the drop runs the Device
    // Drop, the wait-trace dump, the VA manager release and the fd close.
    unsafe { drop(Box::from_raw(dev)) };
}

/// Reserve a VMID for the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_reserve_vmid` (`lg1xx_winsys.c:503`), which
/// fires the VM `RESERVE_VMID` ioctl over the device fd and returns its return,
/// 0 on success and the `ioctl` failure return on failure (`:511` to `:517`).
/// The port maps the [`Device::reserve_vmid`] `Ok` to 0 and the `Err` to -1,
/// the C failure return, matching the caller's non-zero check
/// (`lg1xx_context.c:7381`).
///
/// # Safety
///
/// `dev` must be a valid device handle returned by [`lg1xx_rs_device_new`] and
/// not yet destroyed, the C assumes a valid `ws` and reads `ws->fd` with no
/// NULL check. The [`Device::reserve_vmid`] call fires the VM ioctl over the
/// device fd.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_reserve_vmid(dev: *const Device) -> c_int {
    // SAFETY: the caller guarantees dev is a valid device, so the deref is
    // valid. reserve_vmid fires the VM ioctl over the device fd, matching the
    // C lg1xx_winsys_reserve_vmid (lg1xx_winsys.c:503).
    match unsafe { (*dev).reserve_vmid() } {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

/// Return a reserved VMID for the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_unreserve_vmid` (`lg1xx_winsys.c:521`), which
/// fires the VM `UNRESERVE_VMID` ioctl over the device fd and returns void, the
/// §55 leak fix that does not depend on fd-close timing (`:528`). The port
/// mirrors the [`Device::unreserve_vmid`] void return.
///
/// # Safety
///
/// `dev` must be a valid device handle returned by [`lg1xx_rs_device_new`] and
/// not yet destroyed, the C assumes a valid `ws` and reads `ws->fd` with no
/// NULL check. The [`Device::unreserve_vmid`] call fires the VM ioctl over the
/// device fd.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_unreserve_vmid(dev: *const Device) {
    // SAFETY: the caller guarantees dev is a valid device, so the deref is
    // valid. unreserve_vmid fires the VM ioctl over the device fd, matching the
    // C lg1xx_winsys_unreserve_vmid (lg1xx_winsys.c:521).
    unsafe { (*dev).unreserve_vmid() };
}

/// Allocate a GPU virtual address for the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_va_alloc` (`lg1xx_winsys.c:1731`), which guards
/// `!ws || !ws->vamgr` and returns 0 (`:1736` to `:1737`), else allocates an
/// aligned range from the interval VA manager. A NULL handle returns 0, the C
/// `!ws` arm. The Rust device is owned and always carries a VA manager, so the
/// `!ws->vamgr` arm collapses.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle returned by [`lg1xx_rs_device_new`]
/// and not yet destroyed. The NULL arm returns 0 without a deref. The non-NULL
/// arm calls [`Device::va_alloc`], which allocates from the VA manager.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_va_alloc(dev: *const Device, size: u64) -> u64 {
    if dev.is_null() {
        return 0;
    }
    // SAFETY: dev is non-NULL per the check above, so the deref is valid. The
    // va_alloc call allocates from the VA manager, matching the C
    // lg1xx_winsys_va_alloc (lg1xx_winsys.c:1731).
    unsafe { (*dev).va_alloc(size) }
}

/// Reserve a fixed GPU virtual address range for the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_va_reserve` (`lg1xx_winsys.c:1743`), which guards
/// `!ws || !ws->vamgr` and returns 0 (`:1745` to `:1746`), else reserves the
/// fixed range through the interval VA manager. A NULL handle returns 0, the C
/// `!ws` arm. The Rust device is owned and always carries a VA manager, so the
/// `!ws->vamgr` arm collapses.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle returned by [`lg1xx_rs_device_new`]
/// and not yet destroyed. The NULL arm returns 0 without a deref. The non-NULL
/// arm calls [`Device::va_reserve`], which reserves the range.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_va_reserve(dev: *const Device, va: u64, size: u64) -> u64 {
    if dev.is_null() {
        return 0;
    }
    // SAFETY: dev is non-NULL per the check above, so the deref is valid. The
    // va_reserve call reserves the range through the VA manager, matching the C
    // lg1xx_winsys_va_reserve (lg1xx_winsys.c:1743).
    unsafe { (*dev).va_reserve(va, size) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};
    use std::os::fd::AsRawFd;

    /// The descriptor numbers are process-global and the cargo tests run in
    /// parallel threads, so every test that opens or writes a file takes this
    /// lock, keeping one test's descriptor from landing on another test's
    /// just-closed descriptor.
    static FD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Lock [`FD_TEST_LOCK`], recovering a poisoned guard so one test's failed
    /// assert cannot cascade into the next test that takes the lock.
    fn lock_fds() -> std::sync::MutexGuard<'static, ()> {
        FD_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Maps a Rust scalar to its C spelling, the single source the type assert
    /// reads, the `uapi_layout` model.
    trait CType {
        const C_TYPE: &'static str;
    }

    impl CType for u32 {
        const C_TYPE: &'static str = "uint32_t";
    }
    impl CType for u64 {
        const C_TYPE: &'static str = "uint64_t";
    }
    impl CType for bool {
        const C_TYPE: &'static str = "bool";
    }

    /// Read the C spelling of a field's actual Rust type, so the type assert ties
    /// the header to the Rust type and a divergent edit fails the bound.
    fn c_type_of<T: CType>(_: &T) -> &'static str {
        T::C_TYPE
    }

    /// Build the C probe source that asserts the `lg1xx_device_info` layout
    /// against the Rust [`DeviceInfo`]: the struct size and alignment, every
    /// field offset and every field type, as `_Static_assert` lines the host C
    /// compiler checks. Each line is one probe, joined with newlines.
    fn device_info_probe_source() -> String {
        let mut probes: Vec<String> = vec![
            String::from("#include \"lg1xx_rs.h\""),
            String::from("#include <stddef.h>"),
            format!(
                "_Static_assert(sizeof(struct lg1xx_device_info) == {}, \
                 \"sizeof lg1xx_device_info\");",
                size_of::<DeviceInfo>()
            ),
            format!(
                "_Static_assert(_Alignof(struct lg1xx_device_info) == {}, \
                 \"alignof lg1xx_device_info\");",
                align_of::<DeviceInfo>()
            ),
        ];
        let info = DeviceInfo::default();
        macro_rules! field {
            ($field:ident) => {{
                let name = stringify!($field);
                probes.push(format!(
                    "_Static_assert(offsetof(struct lg1xx_device_info, {}) == {}, \
                     \"offsetof {}\");",
                    name,
                    offset_of!(DeviceInfo, $field),
                    name
                ));
                probes.push(format!(
                    "_Static_assert(__builtin_types_compatible_p(\
                     __typeof(((struct lg1xx_device_info *)0)->{}), {}), \
                     \"type {}\");",
                    name,
                    c_type_of(&info.$field),
                    name
                ));
            }};
        }
        field!(device_id);
        field!(family);
        field!(num_shader_engines);
        field!(num_shader_arrays_per_engine);
        field!(gpu_counter_freq);
        field!(cu_active_number);
        field!(enabled_rb_pipes_mask);
        field!(num_rb_pipes);
        field!(num_hw_gfx_contexts);
        field!(virtual_address_offset);
        field!(virtual_address_max);
        field!(high_va_offset);
        field!(high_va_max);
        field!(virtual_address_alignment);
        field!(gart_page_size);
        field!(wave_front_size);
        field!(num_shader_visible_vgprs);
        field!(num_cu_per_sh);
        field!(num_tcc_blocks);
        field!(gfx_ib_start_alignment);
        field!(gfx_ib_size_alignment);
        field!(gfx_available_rings);
        field!(vram_size);
        field!(vram_cpu_accessible_size);
        field!(gtt_size);
        field!(accel_working);
        field!(dev_info_valid);
        let mut src = probes.join("\n");
        src.push('\n');
        src
    }

    /// The `lg1xx_device_info` header struct matches the Rust [`DeviceInfo`]
    /// layout: size, alignment, every field offset and every field type, checked
    /// by compiling the header with the host C compiler against `_Static_assert`
    /// probes built from the Rust type.
    ///
    /// Negative control: changing a header field type fails the type assert, and
    /// swapping two [`DeviceInfo`] fields fails the `offsetof` asserts, so a
    /// divergent edit on either side fails this test. A [`DeviceInfo`] field type
    /// change fails the [`CType`] bound for a type with no C spelling, and fails
    /// the type assert for a type that maps to a different spelling than the
    /// header.
    #[test]
    fn the_capi_device_info_layout_matches_the_rust_device_info() {
        let _lock = lock_fds();
        let probe = std::env::temp_dir().join("lg1xx_capi_device_info_layout.c");
        std::fs::write(&probe, device_info_probe_source()).expect("write the layout probe");
        let include_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/include");
        let status = std::process::Command::new("cc")
            .args(["-std=gnu11", "-fsyntax-only", "-Wall", "-Wextra", "-Werror"])
            .arg("-I")
            .arg(include_dir)
            .arg(&probe)
            .status()
            .expect("run the host C compiler on the layout probe");
        assert!(
            status.success(),
            "the lg1xx_device_info layout matches the Rust DeviceInfo"
        );
    }

    /// A device created over `/dev/null` returns a non-NULL handle whose fd is a
    /// distinct dup and whose device info carries the create fallbacks, and the
    /// destroy releases it.
    ///
    /// `/dev/null` has no gsgpu ioctl, so the device info query fails and applies
    /// the fallbacks, leaving `dev_info_valid` false, matching the C create, which
    /// applies the same device-info fallbacks (`lg1xx_winsys.c:358` to `:382`)
    /// through the query call at `:410` and sets `dev_info_valid` true only on a
    /// successful `DEV_INFO` query (`:333`).
    ///
    /// Negative control: returning `null_mut()` on the `Ok` arm of the create
    /// fails the non-NULL assert, and holding the caller fd instead of a dup
    /// makes the distinct-fd assert fail.
    #[test]
    fn device_new_over_dev_null_returns_a_handle_with_the_fallback_info() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle the create returned.
        let ws_fd = unsafe { lg1xx_rs_device_fd(dev) };
        assert!(ws_fd >= 0, "the device fd is non-negative");
        assert_ne!(ws_fd, fd, "the device fd is a dup, not the caller fd");
        // SAFETY: dev is the non-NULL handle the create returned.
        let info = unsafe { lg1xx_rs_device_info(dev) };
        assert!(!info.is_null(), "the info pointer is non-NULL");
        // SAFETY: info is the non-NULL pointer the query returned, owned by dev.
        let dev_info_valid = unsafe { (*info).dev_info_valid };
        assert!(
            !dev_info_valid,
            "the /dev/null device info carries the create fallback"
        );
        // SAFETY: dev is the non-NULL handle the create returned, reclaim it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// An invalid fd makes the create return NULL, the C dup-failure path
    /// (`lg1xx_winsys.c:405` to `:407`). The negative-fd guard returns NULL
    /// before the borrow, matching the C dup of a negative fd failing with
    /// `EBADF`, and `borrow_raw` cannot wrap -1.
    ///
    /// Negative control: removing the negative-fd guard lets `borrow_raw` panic
    /// on the -1 fd and abort the test, so the test fails without the fix.
    #[test]
    fn device_new_over_an_invalid_fd_returns_null() {
        // SAFETY: the caller passes -1, a negative fd. The guard returns NULL
        // before the borrow, matching the C dup of a negative fd failing with
        // EBADF, so the create returns NULL like the C.
        let dev = unsafe { lg1xx_rs_device_new(-1) };
        assert!(dev.is_null(), "an invalid fd makes the create return NULL");
    }

    /// A closed fd makes the create return NULL, the C dup-failure path
    /// (`lg1xx_winsys.c:405` to `:407`). The fd is non-negative so the guard passes
    /// it, and the `Device::new` dup of the closed fd fails with `EBADF`, so the
    /// create returns NULL like the C.
    ///
    /// Negative control: returning a non-NULL handle from the `Err` arm of the
    /// create fails the null assert.
    #[test]
    fn device_new_over_a_closed_fd_returns_null() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        drop(file);
        // SAFETY: fd is non-negative so the guard passes it, the closed fd fails
        // the Device::new dup with EBADF, and the create returns NULL like the C.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(dev.is_null(), "a closed fd makes the create return NULL");
    }

    /// A NULL handle reads fd as -1 and destroys as a no-op, the C
    /// `lg1xx_winsys_fd` NULL arm and the `lg1xx_winsys_destroy` NULL guard.
    ///
    /// Negative control: dropping the `is_null()` guard in the fd accessor
    /// derefs NULL and fails, and dropping it in the destroy reclaims a NULL Box
    /// and fails.
    #[test]
    fn null_handle_reads_fd_as_minus_one_and_destroys_as_a_no_op() {
        // SAFETY: NULL is a valid handle argument, the fd accessor returns -1.
        let fd = unsafe { lg1xx_rs_device_fd(ptr::null()) };
        assert_eq!(fd, -1, "a NULL handle reads fd -1");
        // SAFETY: NULL is a valid handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_device_destroy(ptr::null_mut()) };
    }

    /// A NULL handle makes the VA allocator and reserver return 0, the C `!ws`
    /// arm of `lg1xx_winsys_va_alloc` (`lg1xx_winsys.c:1736`) and
    /// `lg1xx_winsys_va_reserve` (`:1745`).
    ///
    /// Negative control: dropping the `is_null()` guard in either function
    /// derefs NULL and fails, so the test fails without the fix.
    #[test]
    fn null_handle_va_alloc_and_va_reserve_return_zero() {
        // SAFETY: NULL is a valid handle argument, the VA allocator returns 0.
        let alloc = unsafe { lg1xx_rs_device_va_alloc(ptr::null(), 4096) };
        assert_eq!(alloc, 0);
        // SAFETY: NULL is a valid handle argument, the VA reserver returns 0.
        let reserve = unsafe { lg1xx_rs_device_va_reserve(ptr::null(), 0x1_0000_0000, 4096) };
        assert_eq!(reserve, 0);
    }

    /// A device created over `/dev/null` allocates GPU VAs through the VA
    /// manager, the C `lg1xx_winsys_va_alloc` interval allocation
    /// (`lg1xx_winsys.c:1731`). The create seeds the VA manager with the
    /// fallback high window starting at the `0x1_` base, so the first
    /// allocation carves the window base and a second one carves the next
    /// aligned range, showing the manager advances, without the kernel.
    ///
    /// Negative control: returning 0 or any other VA instead of the carved
    /// bases fails the equal asserts.
    #[test]
    fn va_alloc_over_dev_null_returns_a_va() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle the create returned.
        let va = unsafe { lg1xx_rs_device_va_alloc(dev, 4096) };
        assert_eq!(
            va, 0x1_0000_0000,
            "the VA allocation returns the high-window base"
        );
        // SAFETY: dev is the non-NULL handle the create returned.
        let va2 = unsafe { lg1xx_rs_device_va_alloc(dev, 4096) };
        assert_eq!(
            va2, 0x1_0000_4000,
            "the second allocation carves the next aligned range"
        );
        // SAFETY: dev is the non-NULL handle the create returned, reclaim it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A device created over `/dev/null` reserves fixed VA ranges through the
    /// VA manager, the C `lg1xx_winsys_va_reserve` fixed reservation
    /// (`lg1xx_winsys.c:1743`). The create seeds the VA manager with the
    /// fallback high window starting at the `0x1_` base, so a 16 KiB aligned
    /// fixed range at that base reserves and returns the base, and the next
    /// aligned range reserves in turn, showing the manager advances.
    ///
    /// Negative control: returning 0 instead of the reserved va fails the
    /// equal asserts.
    #[test]
    fn va_reserve_over_dev_null_returns_the_fixed_va() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle the create returned.
        let va = unsafe { lg1xx_rs_device_va_reserve(dev, 0x1_0000_0000, 4096) };
        assert_eq!(va, 0x1_0000_0000, "the reserve returns the fixed va");
        // SAFETY: dev is the non-NULL handle the create returned.
        let va2 = unsafe { lg1xx_rs_device_va_reserve(dev, 0x1_0000_4000, 4096) };
        assert_eq!(
            va2, 0x1_0000_4000,
            "the second reserve carves the next aligned range"
        );
        // SAFETY: dev is the non-NULL handle the create returned, reclaim it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A device created over `/dev/null` reserves and releases a VMID through
    /// the VM ioctl, which `/dev/null` does not serve, so the ioctl fails with
    /// `ENOTTY`. The reserve entry returns -1, the C `lg1xx_winsys_reserve_vmid`
    /// ioctl failure return (`lg1xx_winsys.c:503` to `:517`), and the release
    /// entry returns void, the C `lg1xx_winsys_unreserve_vmid` (`:521`).
    ///
    /// Negative control: returning 0 on the `Err` arm of the reserve fails the
    /// -1 assert. The release entry is void, so its check is that it runs
    /// without a panic over the failed ioctl.
    #[test]
    fn reserve_and_unreserve_vmid_over_dev_null() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle the create returned.
        let r = unsafe { lg1xx_rs_device_reserve_vmid(dev) };
        assert_eq!(
            r, -1,
            "the VM ioctl over /dev/null fails and the entry returns -1"
        );
        // SAFETY: dev is the non-NULL handle the create returned.
        unsafe { lg1xx_rs_device_unreserve_vmid(dev) };
        // SAFETY: dev is the non-NULL handle the create returned, reclaim it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }
}
