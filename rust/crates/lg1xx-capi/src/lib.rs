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
//! `lg1xx_winsys_destroy` (`lg1xx_winsys.c`). The two C fd accessors
//! (`lg1xx_winsys_fd` and `lg1xx_winsys_get_fd`) both return `ws->fd` and
//! differ only in the NULL guard, which the one Rust entry keeps.
//!
//! Unit 18 adds the device VA and VM surface: the VMID reserve and release and
//! the VA alloc and reserve, mirroring the C `lg1xx_winsys_reserve_vmid`,
//! `lg1xx_winsys_unreserve_vmid`, `lg1xx_winsys_va_alloc` and
//! `lg1xx_winsys_va_reserve` (`lg1xx_winsys.c`).
//!
//! Unit 19 opens the buffer object surface: the BO create, destroy, reference,
//! from-handle and the handle, size, winsys and VA accessors, mirroring the C
//! `lg1xx_bo_create`, `lg1xx_bo_destroy`, `lg1xx_bo_reference`,
//! `lg1xx_bo_from_handle`, `lg1xx_bo_handle`, `lg1xx_bo_size`,
//! `lg1xx_bo_winsys` and `lg1xx_bo_va` (`lg1xx_winsys.c`). The device becomes an
//! `Arc<Device>` so a BO shares it, the C `bo->ws` pointer, and the BO refcount
//! is the `Arc` strong count.
//!
//! Unit 20 opens the context surface: the context create, destroy, id and
//! winsys accessors and the shared bo-list add and create, mirroring the C
//! `lg1xx_ctx_create`, `lg1xx_ctx_destroy`, `lg1xx_ctx_id`,
//! `lg1xx_ctx_winsys`, `lg1xx_ctx_bo_list_add` and `lg1xx_ctx_bo_list_create`
//! (`lg1xx_winsys.c`). The context handle starts as a `Box<Ctx>`, the C ctx is
//! single-owner, the cs and submit borrow it, and Unit 23 supersedes it to an
//! `Arc<Ctx>` to feed `Cs::create` and `Submit::create`, which take a
//! `&Arc<Ctx>`, as the device did at Unit 19.
//!
//! Unit 21 opens the fence surface: the fence create, destroy, reference,
//! set-ip-type, wait and get-seq, mirroring the C `lg1xx_fence_create`,
//! `lg1xx_fence_destroy`, `lg1xx_fence_reference`, `lg1xx_fence_set_ip_type`,
//! `lg1xx_fence_wait` and `lg1xx_fence_get_seq` (`lg1xx_winsys.c`). The fence
//! carries the C `refcnt` (`lg1xx_winsys.c:1342`), so the fence handle is an
//! `Arc<Fence>` like the BO, the create `Arc::into_raw`s it and the destroy
//! `Arc::from_raw`s it. The sync-object exports and the last-submit fence land
//! with the syncobj and submit units.
//!
//! Unit 22 opens the sync-object surface: the last-submit fence and the
//! signalled sync-file export over the device, the four syncobj bridge calls and
//! the three fence exports, mirroring the C `lg1xx_winsys_last_submit_fence`,
//! `lg1xx_winsys_export_signalled_sync_file`, `lg1xx_syncobj_create`,
//! `lg1xx_syncobj_destroy`, `lg1xx_syncobj_import_sync_file`,
//! `lg1xx_syncobj_export_sync_file`, `lg1xx_fence_export_sync_file`,
//! `lg1xx_fence_export_syncobj` and `lg1xx_fence_export_syncobj_fd`
//! (`lg1xx_winsys.c`). The device functions take a `*const Device` and the fence
//! exports a `*const Fence`, the read-only convention. The last-submit fence
//! shares the device Arc so the returned fence can own it, the C `f->ws = ws`.
//!
//! Unit 23 opens the command-stream surface: the cs create, destroy, add-dword,
//! add-bo, set-ip-type, set-ib-flags, set-fence-offset, flush, used-dw and
//! read-fence, mirroring the C `lg1xx_cs_create`, `lg1xx_cs_destroy`,
//! `lg1xx_cs_add_dword`, `lg1xx_cs_add_bo`, `lg1xx_cs_set_ip_type`,
//! `lg1xx_cs_set_ib_flags`, `lg1xx_cs_set_fence_offset`, `lg1xx_cs_flush`,
//! `lg1xx_cs_used_dw` and `lg1xx_cs_read_fence` (`lg1xx_winsys.c`). The context
//! handle becomes an `Arc<Ctx>`, superseding the Unit 20 `Box<Ctx>` statement,
//! because `Cs::create` and `Submit::create` take a `&Arc<Ctx>` and clone it,
//! the C cs and submit borrow the ctx (`lg1xx_winsys.c:1712`, `:2027`). The cs
//! handle is a `Box<Cs>` single owner, the C cs has no refcnt. The device and
//! ctx handles are `const`, the read-only convention, and the cs accessors are
//! `const` and the mutators `mut`.
//!
//! Unit 24 opens the submit surface: the submit create, destroy, gfx, gfx-sync,
//! xdma, read-fence and last-seq, mirroring the C `lg1xx_submit_create`,
//! `lg1xx_submit_destroy`, `lg1xx_submit_gfx`, `lg1xx_submit_gfx_sync`,
//! `lg1xx_submit_xdma`, `lg1xx_submit_read_fence` and `lg1xx_submit_last_seq`
//! (`lg1xx_winsys.c`). The submit handle is a `Box<Submit>` single owner, the C
//! submit has no refcnt, and the submit destroy mirrors the C `FREE(submit)`
//! (`:2045`). The sync struct mirrors the C `lg1xx_submit_sync`
//! (`lg1xx_winsys.h:392`) as a pointer-plus-count pair over the Rust
//! `SubmitSync` slices.
//!
//! Unit 25 closes the buffer object surface: the CPU and GPU VA mapping, the
//! idle wait, the metadata setters, the prime export and import, the creation
//! info and tiling queries, and the read-wait deadline helper, mirroring the C
//! `lg1xx_bo_map`, `lg1xx_bo_map_fresh`, `lg1xx_bo_unmap`, `lg1xx_bo_va_map`,
//! `lg1xx_bo_va_unmap`, `lg1xx_bo_wait_idle`, `lg1xx_bo_set_metadata_full`,
//! `lg1xx_bo_set_metadata`, `lg1xx_bo_export_fd`, `lg1xx_bo_import_fd`,
//! `lg1xx_bo_query_info`, `lg1xx_bo_get_tiling` and
//! `lg1xx_read_wait_deadline_ns` (`lg1xx_winsys.c`). The `lg1xx_rs_bo_info`
//! struct mirror and its layout check pin the C `lg1xx_bo_info`
//! (`lg1xx_winsys.h:192`) against the Rust `BoInfo`. The fresh CPU mapping
//! entry `lg1xx_rs_bo_map_fresh` hands the owned `CpuMap` pointer to the C
//! caller, which `munmap`s it, the C contract, so the `CpuMap` `Drop` is
//! prevented to avoid a double `munmap`. The bo accessors are `const` and the
//! mutators `mut`, joining the unit 23 convention.
//!
//! A device handle is the owned pointer `lg1xx_rs_device_new` returned, valid
//! until its `lg1xx_rs_device_destroy`, or a borrowed pointer an accessor
//! returns (`lg1xx_rs_bo_winsys`, `lg1xx_rs_ctx_winsys`), valid while the object
//! it came from lives. Every entry that borrows a device handle takes either
//! kind. Call `lg1xx_rs_device_destroy` once per `lg1xx_rs_device_new`.
//!
//! No panic crosses an `extern "C"` entry (`RUST_PORT.md` 4.2): each entry is
//! `catch_unwind`-free by construction, with no `unwrap`, `expect` or indexing
//! panic on external input, and returns the C error convention, a NULL handle on
//! a failed create.

use std::ffi::c_int;
use std::os::fd::BorrowedFd;
use std::ptr;
use std::sync::Arc;

use rustix::io::Errno;

use lg1xx_winsys::bo::{Bo, BoInfo, lg1xx_bo_reference};
use lg1xx_winsys::cs::Cs;
use lg1xx_winsys::ctx::Ctx;
use lg1xx_winsys::device::{Device, DeviceInfo};
use lg1xx_winsys::fence::{Fence, lg1xx_fence_reference, lg1xx_read_wait_deadline_ns};
use lg1xx_winsys::submit::{Submit, SubmitSync};

/// The C-ABI mirror of the C `struct lg1xx_submit_sync` (`lg1xx_winsys.h:392`):
/// a pointer and a count per syncobj array, the layout the C frontend passes to
/// [`lg1xx_rs_submit_gfx_sync`]. The Rust [`SubmitSync`] carries slices, an
/// empty slice the C zero count, so the entry converts this into slices for the
/// call. A layout check in the tests pins it against the header struct, the
/// [`DeviceInfo`] layout-check precedent.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct SubmitSyncC {
    /// Syncobj handles the GPU waits on before executing, the C `syncobj_in`.
    pub syncobj_in: *const u32,
    /// The number of `syncobj_in` handles, the C `num_syncobj_in`.
    pub num_syncobj_in: u32,
    /// Syncobj handles the GPU signals on completion, the C `syncobj_out`.
    pub syncobj_out: *const u32,
    /// The number of `syncobj_out` handles, the C `num_syncobj_out`.
    pub num_syncobj_out: u32,
}

/// Create a device over the C ABI, the entry the Gallium frontend calls at
/// screen creation.
///
/// Mirrors the C `lg1xx_winsys_create` (`lg1xx_winsys.c:396`): dups the caller
/// fd, queries the device info and seeds the VA manager. On success returns the
/// device handle the C side holds as an opaque `lg1xx_rs_device *`. On failure
/// returns NULL, matching the C NULL return from the dup failure (`:407`) and
/// the VA manager init failure (`:452`).
///
/// The device is an [`Arc<Device>`] so a BO can share it, the C `bo->ws` shared
/// pointer (`lg1xx_winsys.c:561`), the [`Bo`] holding an `Arc<Device>`
/// (`bo.rs:120`). The create hands the one reference to the handle with
/// [`Arc::into_raw`], and [`lg1xx_rs_device_destroy`] releases it.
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
        Ok(device) => arc_into_raw_mut(Arc::new(device)),
        Err(_) => ptr::null_mut(),
    }
}

/// Return the device fd over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_fd` (`lg1xx_winsys.c:460`), which returns
/// `ws ? ws->fd : -1`. Returns -1 for a NULL handle. The C `lg1xx_winsys_get_fd`
/// returns the same `ws->fd` without the NULL guard, so this one entry covers
/// both.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns -1 without a deref. The non-NULL arm reads the fd through
/// [`Device::fd`].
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
/// while the device handle it came from is valid (crate doc).
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc). The [`Device::device_info`]
/// read borrows the info, and the pointer cast is sound because the Rust
/// [`DeviceInfo`] and the C `struct lg1xx_rs_device_info` are both `#[repr(C)]`
/// over the same fields, pinned by the layout test below.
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
/// a no-op, the C `if (!ws) return`. Releases the [`Arc<Device>`] reference the
/// create stored, and at a zero strong count the [`Device`] `Drop` runs, the
/// wait-trace dump, the VA manager release and the fd close (`device.rs:585`),
/// matching the C destroy body. A BO still holding an `Arc<Device>` keeps the
/// device alive until it is released, the Rust shared-ownership form of the C
/// `bo->ws` pointer.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle returned by
/// [`lg1xx_rs_device_new`] and not yet destroyed. The NULL arm returns without a
/// reclaim. The non-NULL arm releases the Arc the create stored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_destroy(dev: *mut Device) {
    if dev.is_null() {
        return;
    }
    // SAFETY: dev is non-NULL per the check above and points to the Arc the
    // create stored, so from_raw reclaims it and the drop runs the Device Drop
    // when the strong count reaches zero, the wait-trace dump, the VA manager
    // release and the fd close.
    unsafe { drop(Arc::from_raw(dev)) };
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
/// `dev` must be a valid device handle (crate doc), the C assumes a valid `ws`
/// and reads `ws->fd` with no NULL check. The [`Device::reserve_vmid`] call
/// fires the VM ioctl over the device fd.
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
/// `dev` must be a valid device handle (crate doc), the C assumes a valid `ws`
/// and reads `ws->fd` with no NULL check. The [`Device::unreserve_vmid`] call
/// fires the VM ioctl over the device fd.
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
/// `!ws` arm. The Rust device always carries a VA manager, so the
/// `!ws->vamgr` arm collapses.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns 0 without a deref. The non-NULL arm calls [`Device::va_alloc`],
/// which allocates from the VA manager.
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
/// `!ws` arm. The Rust device always carries a VA manager, so the
/// `!ws->vamgr` arm collapses.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns 0 without a deref. The non-NULL arm calls [`Device::va_reserve`],
/// which reserves the range.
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

/// Wrap the device's last successful submit as a fence over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_last_submit_fence` (`lg1xx_winsys.c:1367`): the
/// lock-free read of the recorded `(ctx_id, ip_type, seq)` triple
/// (`:1378` to `:1380`), NULL when `seq == 0` (`:1382`), and the fence the
/// recorded fields build through [`Device::last_submit_fence`] (`device.rs:266`),
/// the `Arc` strong count carrying the C `refcnt` (`:1393`). A NULL handle
/// returns NULL, the C `if (!ws) return NULL` (`:1373`). The receiver is the
/// shared `Arc` so the fence can own the device, the C `f->ws = ws` shared
/// pointer (`:1389`), so the entry shares the device Arc through `arc_clone`
/// and releases the clone after the call.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns NULL without a deref. The non-NULL arm shares the device Arc and
/// reads the recorded triple. The caller owns the returned fence handle and
/// releases it with [`lg1xx_rs_fence_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_last_submit_fence(dev: *const Device) -> *mut Fence {
    if dev.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: dev is non-NULL per the guard above, arc_clone shares the device
    // Arc, the C f->ws = ws shared pointer (lg1xx_winsys.c:1389), and
    // last_submit_fence reads the recorded triple and builds the fence or None.
    let dev_arc = unsafe { arc_clone(dev.cast_mut()) };
    let fence = dev_arc.last_submit_fence();
    // The C does not hold a device reference across the call, the fence owns
    // its own via the Arc::clone inside last_submit_fence, so release the clone.
    drop(dev_arc);
    match fence {
        Some(arc) => arc_into_raw_mut(arc),
        None => ptr::null_mut(),
    }
}

/// Export an already-signalled `sync_file` for the device over the C ABI.
///
/// Mirrors the C `lg1xx_winsys_export_signalled_sync_file`
/// (`lg1xx_winsys.c:1494`): mint a `DRM_SYNCOBJ_CREATE_SIGNALED` syncobj
/// (`:1501`), return -1 on a negative handle (`:1502` to `:1503`), export it as a
/// true `sync_file` fd (`:1505`), destroy the syncobj (`:1506`) and return the fd
/// (`:1508`), the C not gating the export result. A NULL handle returns -1, the
/// C `if (!ws) return -1` (`:1498`). The fd is importable as a kernel fence.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns -1 without a deref. The non-NULL arm mints, exports and destroys the
/// syncobj through [`Device::export_signalled_sync_file`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_export_signalled_sync_file(dev: *const Device) -> c_int {
    if dev.is_null() {
        return -1;
    }
    // SAFETY: dev is non-NULL per the guard above, so the deref is valid and
    // export_signalled_sync_file mints a signalled syncobj and exports it, the
    // C lg1xx_winsys_export_signalled_sync_file (lg1xx_winsys.c:1494).
    unsafe { (*dev).export_signalled_sync_file() }
}

/// Create a `drm_syncobj` for the device over the C ABI.
///
/// Mirrors the C `lg1xx_syncobj_create` (`lg1xx_winsys.c:1559`): fire the DRM
/// core `SYNCOBJ_CREATE` ioctl over the device fd with `flags`, which may carry
/// `DRM_SYNCOBJ_CREATE_SIGNALED`, and return the handle (`:1574`). A NULL handle
/// returns -1, the C `if (!ws) return -1` (`:1564`). The handle is file-private to
/// this device's drm file and can be fed to the `SYNCOBJ_IN/OUT` CS chunks,
/// released with [`lg1xx_rs_device_syncobj_destroy`].
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns -1 without a deref. The non-NULL arm fires the ioctl through
/// [`Device::syncobj_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_syncobj_create(dev: *const Device, flags: u32) -> c_int {
    if dev.is_null() {
        return -1;
    }
    // SAFETY: dev is non-NULL per the guard above, so the deref is valid and
    // syncobj_create fires the SYNCOBJ_CREATE ioctl, the C lg1xx_syncobj_create
    // (lg1xx_winsys.c:1559).
    unsafe { (*dev).syncobj_create(flags) }
}

/// Destroy a `drm_syncobj` handle for the device over the C ABI.
///
/// Mirrors the C `lg1xx_syncobj_destroy` (`lg1xx_winsys.c:1578`): fire the DRM
/// core `SYNCOBJ_DESTROY` ioctl and drop the result (`:1586`). A NULL handle or a
/// zero handle is a no-op, the C `if (!ws || !handle) return` (`:1582`), the NULL
/// arm the NULL check and the zero check [`Device::syncobj_destroy`].
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns without a deref. The non-NULL arm fires the ioctl through
/// [`Device::syncobj_destroy`], which guards a zero handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_syncobj_destroy(dev: *const Device, handle: u32) {
    if dev.is_null() {
        return;
    }
    // SAFETY: dev is non-NULL per the guard above, so the deref is valid and
    // syncobj_destroy fires the SYNCOBJ_DESTROY ioctl, the C lg1xx_syncobj_destroy
    // (lg1xx_winsys.c:1578).
    unsafe { (*dev).syncobj_destroy(handle) };
}

/// Import a `sync_file` fd into a `drm_syncobj` handle for the device over the C ABI.
///
/// Mirrors the C `lg1xx_syncobj_import_sync_file` (`lg1xx_winsys.c:1590`): fire
/// the DRM core `SYNCOBJ_FD_TO_HANDLE` ioctl with the `IMPORT_SYNC_FILE` flag over
/// the device fd and return the handle (`:1607`). A NULL handle or a negative fd
/// returns -1, the C `if (!ws || sync_file_fd < 0) return -1` (`:1595`), the NULL
/// arm the NULL check and the negative check [`Device::syncobj_import_sync_file`].
/// The handle can be passed to the submit `syncobj_in` to make this GPU wait on an
/// external fence.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns -1 without a deref. The non-NULL arm fires the ioctl through
/// [`Device::syncobj_import_sync_file`], which guards a negative fd.
/// `sync_file_fd` is a descriptor the ioctl reads, not consumed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_syncobj_import_sync_file(
    dev: *const Device,
    sync_file_fd: c_int,
) -> c_int {
    if dev.is_null() {
        return -1;
    }
    // SAFETY: dev is non-NULL per the guard above, so the deref is valid and
    // syncobj_import_sync_file fires the SYNCOBJ_FD_TO_HANDLE ioctl, the C
    // lg1xx_syncobj_import_sync_file (lg1xx_winsys.c:1590).
    unsafe { (*dev).syncobj_import_sync_file(sync_file_fd) }
}

/// Export a `drm_syncobj` handle as a `sync_file` fd for the device over the C ABI.
///
/// Mirrors the C `lg1xx_syncobj_export_sync_file` (`lg1xx_winsys.c:1611`): fire
/// the DRM core `SYNCOBJ_HANDLE_TO_FD` ioctl with the `EXPORT_SYNC_FILE` flag over
/// the device fd and return the fd (`:1628`). A NULL handle or a zero handle
/// returns -1, the C `if (!ws || !handle) return -1` (`:1616`), the NULL arm the
/// NULL check and the zero check [`Device::syncobj_export_sync_file`]. The fd can
/// be passed across processes and re-imported by any DRM driver.
///
/// # Safety
///
/// `dev` must be NULL or a valid device handle (crate doc). The NULL arm
/// returns -1 without a deref. The non-NULL arm fires the ioctl through
/// [`Device::syncobj_export_sync_file`], which guards a zero handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_device_syncobj_export_sync_file(
    dev: *const Device,
    handle: u32,
) -> c_int {
    if dev.is_null() {
        return -1;
    }
    // SAFETY: dev is non-NULL per the guard above, so the deref is valid and
    // syncobj_export_sync_file fires the SYNCOBJ_HANDLE_TO_FD ioctl, the C
    // lg1xx_syncobj_export_sync_file (lg1xx_winsys.c:1611).
    unsafe { (*dev).syncobj_export_sync_file(handle) }
}

/// Clone the [`Arc`] behind a raw pointer the caller keeps, returning a new
/// owned reference and leaving the pointer valid.
///
/// The C refcounts a BO with `refcnt` (`lg1xx_winsys.c:547`) and shares the
/// device through the `bo->ws` pointer (`:561`). The Rust [`Bo`] carries the
/// refcount as an [`Arc`] (`bo.rs:114`) and holds an `Arc<Device>` (`:120`), so
/// cloning the Arc is the refcount increment and the device share.
///
/// # Safety
///
/// `ptr` must come from [`Arc::into_raw`] and its allocation must still hold a
/// strong reference.
unsafe fn arc_clone<T>(ptr: *mut T) -> Arc<T> {
    // SAFETY: ptr came from Arc::into_raw and its allocation holds a strong
    // reference per the contract, so from_raw rebuilds an Arc, clone adds a
    // reference, and into_raw gives the borrowed reference back so the caller's
    // handle stays valid.
    unsafe {
        let held = Arc::from_raw(ptr);
        let cloned = Arc::clone(&held);
        let _ = Arc::into_raw(held);
        cloned
    }
}

/// Hand an [`Arc`] to the C side as a `*mut` handle.
///
/// [`Arc::into_raw`] hands back a `*const T`, the C API uses `*mut` handles and
/// slots, so cast the pointer. The allocation it owns is mutable, and the
/// destroy entry releases the handle with the matching [`Arc::from_raw`].
fn arc_into_raw_mut<T>(arc: Arc<T>) -> *mut T {
    Arc::into_raw(arc).cast_mut()
}

/// Hand a shared device to the C side as a borrowed device handle (crate doc).
fn borrowed_device_handle(device: &Arc<Device>) -> *const Device {
    let handle = Arc::into_raw(Arc::clone(device));
    // SAFETY: handle came from Arc::into_raw, and the clone above leaves the
    // strong count at 2 or more, so this drops only the clone's reference.
    unsafe { Arc::decrement_strong_count(handle) };
    handle
}

/// The C `MAP_FAILED` sentinel, `(void *)-1`.
///
/// The C `lg1xx_bo_map` (`lg1xx_winsys.c:695`) and `lg1xx_bo_map_fresh`
/// (`:706`, `:712`, `:720`) return `MAP_FAILED` on failure. The C callers
/// compare the return against `MAP_FAILED` and never dereference it, so the
/// exposed-provenance pointer carries the `-1` bit pattern without a cast.
fn map_failed() -> *mut u8 {
    ptr::with_exposed_provenance_mut::<u8>(usize::MAX)
}

/// Create a buffer object over the C ABI.
///
/// Mirrors the C `lg1xx_bo_create` (`lg1xx_winsys.c:551`): fire the GEM create
/// ioctl over the device fd and wrap the handle. The C defaults a zero alignment
/// to 16 KiB (`:567`), which [`Bo::create`] carries. On failure returns NULL,
/// matching the C NULL return from the create failure (`:579`), and the C
/// `fprintf` diagnostic (`:577`) is printed by [`Bo::create`] through the log
/// sink.
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc), the C assumes a valid `ws`
/// and reads `ws->fd` with no NULL check (`:575`). The caller owns the returned
/// handle and releases it with [`lg1xx_rs_bo_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_create(
    dev: *const Device,
    size: u64,
    alignment: u64,
    domains: u64,
    flags: u64,
) -> *mut Bo {
    // SAFETY: dev is a valid device handle per the contract, arc_clone shares
    // the device Arc, and Bo::create fires the GEM create ioctl.
    match unsafe { Bo::create(arc_clone(dev.cast_mut()), size, alignment, domains, flags) } {
        Ok(bo) => arc_into_raw_mut(bo),
        Err(_) => ptr::null_mut(),
    }
}

/// Destroy a buffer object over the C ABI.
///
/// Mirrors the C `lg1xx_bo_destroy` (`lg1xx_winsys.c:587`). A NULL handle is a
/// no-op, the C `if (!bo) return` (`:591`). Releases the [`Arc`] reference the
/// create stored, so at a zero strong count the [`Bo`] `Drop` runs, the GPU VA
/// unmap, the CPU munmap and the GEM close (`bo.rs:985`), matching the C destroy
/// body. The C `assert(bo->refcnt > 0)` (`:594`) is carried by the Arc.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle returned by [`lg1xx_rs_bo_create`] or
/// [`lg1xx_rs_bo_from_handle`] and not yet destroyed. The NULL arm returns
/// without a reclaim. The non-NULL arm releases the Arc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_destroy(bo: *mut Bo) {
    if bo.is_null() {
        return;
    }
    // SAFETY: bo is non-NULL per the check above and points to the Arc the
    // create stored, so from_raw reclaims it and the drop runs the Bo Drop at a
    // zero strong count, the GPU VA unmap, the CPU munmap and the GEM close.
    unsafe { drop(Arc::from_raw(bo)) };
}

/// Move a BO reference into a slot over the C ABI.
///
/// Mirrors the C `lg1xx_bo_reference` (`lg1xx_winsys.c:613`): the C returns
/// early when the slot already holds `src` (`:617`), increments `src`'s refcnt
/// (`:621`), stores `src` (`:623`) and destroys the old (`:626`). The port
/// returns early on the same pointer equality, clones `src`'s Arc for the slot,
/// the refcount increment, and moves it in through [`lg1xx_bo_reference`], which
/// drops the old, the destroy.
///
/// # Safety
///
/// `dst` must be a valid pointer to a slot holding NULL or a valid BO handle,
/// and `src` must be NULL or a valid BO handle. The C assumes a valid `dst` and
/// reads `*dst` with no NULL check (`:615`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_reference(dst: *mut *mut Bo, src: *mut Bo) {
    // SAFETY: dst is a valid slot pointer per the contract, so the read is sound.
    let old_ptr = unsafe { *dst };
    // The C early-returns when the slot already holds src
    // (lg1xx_winsys.c:617), no refcount change.
    if old_ptr == src {
        return;
    }
    let old: Option<Arc<Bo>> = if old_ptr.is_null() {
        None
    } else {
        // SAFETY: old_ptr is a valid BO handle, from_raw reclaims it.
        let held = unsafe { Arc::from_raw(old_ptr) };
        Some(held)
    };
    // The caller keeps src, so clone its Arc for the slot, the C refcnt
    // increment at lg1xx_winsys.c:621.
    let src_ref: Option<Arc<Bo>> = if src.is_null() {
        None
    } else {
        // SAFETY: src is a valid BO handle, arc_clone shares it.
        let shared = unsafe { arc_clone(src) };
        Some(shared)
    };
    let mut slot = old;
    lg1xx_bo_reference(&mut slot, src_ref);
    // SAFETY: dst is a valid slot pointer, the write is sound.
    unsafe {
        *dst = match slot {
            Some(arc) => arc_into_raw_mut(arc),
            None => ptr::null_mut(),
        };
    }
}

/// Wrap an already-valid GEM handle as a buffer object over the C ABI.
///
/// Mirrors the C `lg1xx_bo_from_handle` (`lg1xx_winsys.c:970`): wrap a DRI2
/// flink or shared handle as a BO without a GEM create, the C zeroing the size
/// and the VA and setting the map to `MAP_FAILED` (`:978` to `:980`), which
/// [`Bo::from_handle`] carries.
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc). The C stores `ws` at `:976`
/// with no dereference, but the Rust [`Bo`] holds a non-null [`Arc<Device>`]
/// (`bo.rs:120`) and `arc_clone` derefs the handle, so `dev` must be valid.
/// `handle` must be an already-valid GEM handle. The caller owns the returned
/// handle and releases it with [`lg1xx_rs_bo_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_from_handle(dev: *const Device, handle: u32) -> *mut Bo {
    // SAFETY: dev is a valid device handle per the contract, arc_clone shares
    // the device Arc, and Bo::from_handle wraps the handle without an ioctl.
    arc_into_raw_mut(unsafe { Bo::from_handle(arc_clone(dev.cast_mut()), handle) })
}

/// Return a buffer object's GEM handle over the C ABI.
///
/// Mirrors the C `lg1xx_bo_handle` (`lg1xx_winsys.c:630`), which returns
/// `bo->handle` with no NULL check.
///
/// # Safety
///
/// `bo` must be a valid BO handle returned by [`lg1xx_rs_bo_create`] or
/// [`lg1xx_rs_bo_from_handle`] and not yet destroyed. The C reads `bo->handle`
/// with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_handle(bo: *const Bo) -> u32 {
    // SAFETY: bo is a valid BO handle per the contract, so the deref is valid.
    unsafe { (*bo).handle() }
}

/// Return a buffer object's size over the C ABI.
///
/// Mirrors the C `lg1xx_bo_size` (`lg1xx_winsys.c:636`), which returns
/// `bo->size` with no NULL check.
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads `bo->size`
/// with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_size(bo: *const Bo) -> u64 {
    // SAFETY: bo is a valid BO handle per the contract, so the deref is valid.
    unsafe { (*bo).size() }
}

/// Return the device a buffer object lives on over the C ABI.
///
/// Mirrors the C `lg1xx_bo_winsys` (`lg1xx_winsys.c:642`), which returns
/// `bo->ws` with no NULL check. The returned pointer is a borrowed device
/// handle (crate doc). The C returns a mutable `struct lg1xx_winsys *`, the
/// port returns a `const` handle consistent with the device accessor
/// convention.
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads `bo->ws`
/// with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_winsys(bo: *const Bo) -> *const Device {
    // SAFETY: bo is a valid BO handle per the contract, so the deref is valid.
    borrowed_device_handle(unsafe { (*bo).winsys() })
}

/// Return a buffer object's GPU VA over the C ABI.
///
/// Mirrors the C `lg1xx_bo_va` (`lg1xx_winsys.c:809`), which returns
/// `bo ? bo->va : 0`. A NULL handle returns 0, the C NULL arm.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The NULL arm
/// returns 0 without a deref. The non-NULL arm reads the VA through [`Bo::va`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_va(bo: *const Bo) -> u64 {
    if bo.is_null() {
        return 0;
    }
    // SAFETY: bo is non-NULL per the check above, so the deref is valid.
    unsafe { (*bo).va() }
}

/// Map a buffer object into the CPU address space over the C ABI.
///
/// Mirrors the C `lg1xx_bo_map` (`lg1xx_winsys.c:648`): the C returns the
/// cached `bo->map` when set (`:657`), else fires the `GEM_MMAP` ioctl and
/// `mmap`s the region over the device fd, caching it (`:674` to `:687`), and
/// returns `MAP_FAILED` after the bounded S4 retries (`:695`). The port
/// returns the [`Bo::map`] cached byte view, the `Err` the C `MAP_FAILED`. The
/// C carries no in-function NULL-handle guard, so the port relies on the
/// contract and a NULL handle is UB on the port side. The C `fprintf` S4
/// self-check diagnostic (`:689`) is printed by [`Bo::map`] through the log
/// sink. The `const` handle is the read-only convention, [`Bo::map`] being
/// `&self` over the `Mutex` cache (`bo.rs:130`).
///
/// # Safety
///
/// `bo` must be a valid BO handle returned by [`lg1xx_rs_bo_create`] or
/// [`lg1xx_rs_bo_from_handle`] and not yet destroyed. The C reads `bo->map`
/// with no NULL check. The caller owns the returned mapping, the BO caching
/// it, released with [`lg1xx_rs_bo_unmap`] or [`lg1xx_rs_bo_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_map(bo: *const Bo) -> *mut u8 {
    // SAFETY: bo is a valid BO handle per the contract, the deref is valid and
    // map returns the cached byte view, the C lg1xx_bo_map (lg1xx_winsys.c:648).
    match unsafe { (*bo).map() } {
        Ok(ptr) => ptr,
        Err(_) => map_failed(),
    }
}

/// Map a buffer object into the CPU address space without caching over the C
/// ABI.
///
/// Mirrors the C `lg1xx_bo_map_fresh` (`lg1xx_winsys.c:699`): the C guards
/// `!bo` and returns `MAP_FAILED` (`:705` to `:706`), fires the `GEM_MMAP`
/// ioctl (`:709`) and `mmap`s a fresh region the caller `munmap`s (`:715`),
/// returning `MAP_FAILED` on either failure (`:712`, `:720`). The port guards
/// the NULL handle like the C. The [`Bo::map_fresh`] owned `CpuMap` replaces
/// the caller `munmap`, so the entry prevents the `CpuMap` `Drop` from
/// releasing the region and hands the pointer to the C caller, which releases
/// it, the C contract, avoiding a double `munmap`. The C `fprintf` diagnostics
/// (`:711`, `:718`) are printed by [`Bo::map_fresh`] through the log sink.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The C guards
/// at `:705`. The caller owns the returned mapping and releases it with
/// `munmap`, the C contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_map_fresh(bo: *const Bo) -> *mut u8 {
    if bo.is_null() {
        return map_failed();
    }
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // map_fresh maps a fresh region, the C lg1xx_bo_map_fresh
    // (lg1xx_winsys.c:699).
    match unsafe { (*bo).map_fresh() } {
        Ok(map) => {
            let ptr = map.as_ptr();
            // The C returns a fresh void * the caller munmaps
            // (lg1xx_winsys.c:960), so the entry prevents the CpuMap Drop from
            // munmap-ing the region and hands the pointer to the C caller, the
            // C contract, avoiding a double munmap.
            #[expect(
                clippy::mem_forget,
                reason = "the C caller munmaps the fresh mapping, the Drop would double munmap"
            )]
            {
                std::mem::forget(map);
            }
            ptr
        }
        Err(_) => map_failed(),
    }
}

/// Release a buffer object's cached CPU mapping over the C ABI.
///
/// Mirrors the C `lg1xx_bo_unmap` (`lg1xx_winsys.c:724`): the C `munmap`s the
/// cached region and resets `bo->map` to `MAP_FAILED` (`:726` to `:729`), an
/// unmapped BO a no-op. The port drops the owned `CpuMap`, whose `Drop`
/// `munmap`s, through [`Bo::unmap`]. The C carries no in-function
/// NULL-handle guard, so the port relies on the contract and a NULL handle is
/// UB on the port side. The `const` handle is the read-only convention,
/// [`Bo::unmap`] being `&self` over the `Mutex` cache (`bo.rs:130`).
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads `bo->map`
/// with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_unmap(bo: *const Bo) {
    // SAFETY: bo is a valid BO handle per the contract, the deref is valid and
    // unmap releases the cached CPU mapping, the C lg1xx_bo_unmap
    // (lg1xx_winsys.c:724).
    unsafe { (*bo).unmap() }
}

/// Map a buffer object into the GPU virtual address space over the C ABI.
///
/// Mirrors the C `lg1xx_bo_va_map` (`lg1xx_winsys.c:733`): the C fires the
/// `GEM_VA` map ioctl over the device fd (`:746`), records `bo->va` on success
/// (`:757`) and returns the VA, or 0 on failure after an `fprintf` (`:748` to
/// `:754`). The port returns the [`Bo::va_map`] mapped VA, the `Err` the C 0
/// return, and the C failure `fprintf` is printed by [`Bo::va_map`] through
/// the log sink. The C carries no in-function NULL-handle guard, so the port
/// relies on the contract and a NULL handle is UB on the port side. The `mut`
/// handle is the mutator convention, [`Bo::va_map`] being `&mut self`.
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads `bo->handle`
/// with no NULL check. The caller owns the returned VA.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_va_map(
    bo: *mut Bo,
    va_address: u64,
    offset_in_bo: u64,
    map_size: u64,
    flags: u32,
) -> u64 {
    // SAFETY: bo is a valid BO handle per the contract, the deref is valid and
    // va_map borrows the BO mutably, the C lg1xx_bo_va_map
    // (lg1xx_winsys.c:733). The Err arm is the C 0 failure return, the u64
    // default.
    unsafe { (*bo).va_map(va_address, offset_in_bo, map_size, flags) }.unwrap_or_default()
}

/// Unmap a buffer object from the GPU virtual address space over the C ABI.
///
/// Mirrors the C `lg1xx_bo_va_unmap` (`lg1xx_winsys.c:762`): the C guards a
/// zero `va_address` as a no-op (`:766` to `:767`), fires the `GEM_VA` unmap
/// ioctl (`:782`), returns the interval to the VA manager under the knob
/// (`:801`) and clears `bo->va` when it matches (`:804`). The port carries all
/// of that through [`Bo::va_unmap`]. The C carries no in-function
/// NULL-handle guard on the BO, so the port relies on the contract and a NULL
/// handle is UB on the port side. The `mut` handle is the mutator convention,
/// [`Bo::va_unmap`] being `&mut self`.
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads
/// `bo->handle` with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_va_unmap(bo: *mut Bo, va_address: u64) {
    // SAFETY: bo is a valid BO handle per the contract, the deref is valid and
    // va_unmap borrows the BO mutably, the C lg1xx_bo_va_unmap
    // (lg1xx_winsys.c:762).
    unsafe { (*bo).va_unmap(va_address) }
}

/// Wait for the GPU to finish writing a buffer object over the C ABI.
///
/// Mirrors the C `lg1xx_bo_wait_idle` (`lg1xx_winsys.c:815`): the C builds the
/// `GEM_WAIT_IDLE` union (`:817`), defaults a zero timeout to three seconds
/// from now (`:823`), fires the ioctl (`:825`) and returns `-errno` on failure
/// (`:830`) or `out.status` (`:837`). The port carries that through
/// [`Bo::wait_idle`]. The C carries no in-function NULL-handle guard, so the
/// port relies on the contract and a NULL handle is UB on the port side. The
/// `const` handle is the read-only convention, [`Bo::wait_idle`] being
/// `&self`.
///
/// # Safety
///
/// `bo` must be a valid BO handle and not yet destroyed. The C reads `bo->handle`
/// with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_wait_idle(bo: *const Bo, timeout_ns: u64) -> c_int {
    // SAFETY: bo is a valid BO handle per the contract, the deref is valid and
    // wait_idle fires the GEM_WAIT_IDLE ioctl, the C lg1xx_bo_wait_idle
    // (lg1xx_winsys.c:815).
    unsafe { (*bo).wait_idle(timeout_ns) }
}

/// The GEM metadata data byte bound, the capi owner of the metadata size
/// bound, pinned to the uapi array by a test.
///
/// The uapi `GemMetadataData.data` is a `[u32; 64]` array
/// (`lg1xx-uapi/src/types.rs:244`), 256 bytes, the C rejects a
/// `size_metadata` past `sizeof(md.data.data)` before the memcpy
/// (`lg1xx_winsys.c:864`), and the Rust method enforces the same bound from
/// the same array (`bo.rs:713`). The guard in `set_metadata_full` checks
/// against this const.
const METADATA_DATA_MAX_BYTES: u32 = 256;

/// Set a buffer object's full metadata over the C ABI.
///
/// Mirrors the C `lg1xx_bo_set_metadata_full` (`lg1xx_winsys.c:849`): the C
/// guards `!bo || !bo->ws` and returns `-EINVAL` (`:856` to `:857`), returns
/// `-EINVAL` when `size_metadata` exceeds the 256-byte data array before the
/// ioctl (`:864` to `:865`), memcpy's `size_metadata` bytes from
/// `umd_metadata` when non-zero (`:872` to `:873`), fires the `GEM_METADATA`
/// ioctl (`:875`) and returns `-errno` on failure (`:877`) or 0. The port
/// guards the NULL bo and the oversized size like the C, the owned
/// `Arc<Device>` carrying the `!bo->ws` arm, and carries the metadata through
/// [`Bo::set_metadata_full`], which applies the same bounds and copy. The C
/// `umd_metadata` array plus a byte count becomes a `&[u32]` slice of
/// `ceil(size_metadata / 4)` words, the byte range the C memcpy reads. A zero
/// size yields an empty slice, the C `lg1xx_bo_set_metadata` passing a NULL
/// array with a zero size (`:887`).
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The C guards
/// at `:856`. `umd_metadata` must be NULL or point to `ceil(size_metadata / 4)`
/// `u32` words, non-null when `size_metadata` is greater than zero, the C
/// caller supplying the 64-word array (`lg1xx_screen.c:1091`), alive for the
/// call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_set_metadata_full(
    bo: *const Bo,
    flags: u64,
    tiling_info: u64,
    size_metadata: u32,
    umd_metadata: *const u32,
) -> c_int {
    if bo.is_null() {
        // The C returns -EINVAL for a NULL bo or winsys
        // (lg1xx_winsys.c:856-857).
        return -Errno::INVAL.raw_os_error();
    }
    // The C rejects a size past the data array before the memcpy
    // (lg1xx_winsys.c:864), so the port rejects before building the slice, and
    // the slice length stays within the array the C caller supplies
    // (lg1xx_screen.c:1091). The bound is METADATA_DATA_MAX_BYTES, the single
    // owner pinned to the uapi array by a test.
    if size_metadata > METADATA_DATA_MAX_BYTES {
        return -Errno::INVAL.raw_os_error();
    }
    // INFALLIBLE: size_metadata is a u32 and usize is 64-bit on the targets,
    // so the conversion never fails.
    let len = usize::try_from(size_metadata)
        .unwrap_or(usize::MAX)
        .div_ceil(4);
    // A zero size yields an empty slice over a dangling non-null pointer, since
    // from_raw_parts rejects a null pointer even at length zero, and the C
    // lg1xx_bo_set_metadata passes a NULL array with a zero size
    // (lg1xx_winsys.c:887).
    let base = if size_metadata == 0 {
        ptr::dangling::<u32>()
    } else {
        umd_metadata
    };
    // SAFETY: base is non-null and aligned, and valid for len u32 words per the
    // # Safety contract above, len at most 64 under the bound above and the C
    // caller supplying the 64-word umd_metadata array (lg1xx_screen.c:1091), so
    // from_raw_parts is in range.
    let meta: &[u32] = unsafe { std::slice::from_raw_parts(base, len) };
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // set_metadata_full fires the GEM_METADATA ioctl, the C
    // lg1xx_bo_set_metadata_full (lg1xx_winsys.c:849).
    unsafe { (*bo).set_metadata_full(flags, tiling_info, size_metadata, meta) }
}

/// Set a buffer object's tiling metadata over the C ABI.
///
/// Mirrors the C `lg1xx_bo_set_metadata` (`lg1xx_winsys.c:883`): the C
/// delegates to `lg1xx_bo_set_metadata_full` with zero flags, a zero size and a
/// NULL metadata (`:887`), the comment (`:885` to `:886`) recording that this
/// sends the same bytes as the old implementation. The C function itself
/// carries no in-function NULL-handle guard but reaches `-EINVAL` for a NULL
/// bo through the delegated full setter's guard (`:856`), so the C is NULL
/// safe, and the port guards the NULL handle to match, returning `-EINVAL`.
/// The port delegates through [`Bo::set_metadata`], which calls
/// `set_metadata_full` with the empty slice.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The port
/// guards the NULL handle like the C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_set_metadata(bo: *const Bo, tiling_info: u64) -> c_int {
    if bo.is_null() {
        // The C reaches -EINVAL for a NULL bo through the delegated full
        // setter's guard (lg1xx_winsys.c:856), so the port guards to match.
        return -Errno::INVAL.raw_os_error();
    }
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // set_metadata delegates to set_metadata_full with zero flags, zero size
    // and a null metadata, the C lg1xx_bo_set_metadata (lg1xx_winsys.c:883).
    unsafe { (*bo).set_metadata(tiling_info) }
}

/// Export a buffer object as a dmabuf fd over the C ABI.
///
/// Mirrors the C `lg1xx_bo_export_fd` (`lg1xx_winsys.c:891`): the C guards
/// `!bo || !bo->ws || !bo->handle` and returns -1 (`:896` to `:897`), fires the
/// core `PRIME_HANDLE_TO_FD` ioctl with `DRM_CLOEXEC` (`:902` to `:905`) and
/// returns -1 on failure after an `fprintf` (`:907` to `:908`) or the fd
/// (`:911`). The port guards the NULL bo like the C, the owned `Arc<Device>`
/// carrying the `!bo->ws` arm and [`Bo::export_fd`] checking the zero handle,
/// and carries the export through [`Bo::export_fd`]. The C failure `fprintf`
/// is printed by [`Bo::export_fd`] through the log sink.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The C guards
/// at `:896`. The caller owns the returned fd and closes it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_export_fd(bo: *const Bo) -> c_int {
    if bo.is_null() {
        // The C returns -1 for a NULL bo, winsys or zero handle
        // (lg1xx_winsys.c:896-897).
        return -1;
    }
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // export_fd fires the PRIME_HANDLE_TO_FD ioctl, the C lg1xx_bo_export_fd
    // (lg1xx_winsys.c:891).
    unsafe { (*bo).export_fd() }
}

/// Import a dmabuf fd as a buffer object over the C ABI.
///
/// Mirrors the C `lg1xx_bo_import_fd` (`lg1xx_winsys.c:915`): the C fires the
/// core `PRIME_FD_TO_HANDLE` ioctl over `ws->fd` (`:920` to `:922`), returns
/// NULL on failure, calloc's the BO and sets the device, handle, size 0, map
/// `MAP_FAILED`, va 0 and refcnt 1 (`:924` to `:932`), backfills the size from
/// the creation info under G5 (`:938` to `:943`) and runs the S4 opt-in map
/// probe (`:950` to `:963`). The port carries that through [`Bo::import_fd`],
/// the owned `Arc<Bo>` the refcnt. The C carries no in-function NULL-handle
/// guard on the winsys, dereferencing `ws->fd`, so the port relies on the
/// contract and a NULL device is UB on the port side, the `arc_clone`
/// deref. The device handle is `const`, the read-only convention, the C
/// reading `ws->fd` without mutation.
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc). `fd` must be a valid dmabuf
/// fd. The caller owns the returned handle and releases it with
/// [`lg1xx_rs_bo_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_import_fd(dev: *const Device, fd: c_int) -> *mut Bo {
    // SAFETY: dev is a valid device handle per the contract, arc_clone shares
    // the device Arc, the C derefs ws->fd with no NULL check
    // (lg1xx_winsys.c:921), and Bo::import_fd fires the PRIME_FD_TO_HANDLE
    // ioctl.
    match Bo::import_fd(unsafe { arc_clone(dev.cast_mut()) }, fd) {
        Ok(bo) => arc_into_raw_mut(bo),
        Err(_) => ptr::null_mut(),
    }
}

/// Query a buffer object's creation info over the C ABI.
///
/// Mirrors the C `lg1xx_bo_query_info` (`lg1xx_winsys.c:990`): the C guards
/// `!bo || !bo->ws || !bo->handle || !info` and returns `-EINVAL` (`:996` to
/// `:997`), fires the `GEM_OP` `GET_GEM_CREATE_INFO` ioctl (`:999` to `:1003`)
/// and returns `-errno` on failure (`:1005`) or fills the info and returns 0
/// (`:1007` to `:1011`). The port guards the NULL bo like the C, the owned
/// `Arc<Device>` carrying the `!bo->ws` arm, [`Bo::query_info`] checking the
/// zero handle and the `&mut` carrying the `!info` arm, and carries the query
/// through [`Bo::query_info`], mapping the `Err` to the C negative errno.
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The C guards
/// at `:996`. `info` must point to a valid [`BoInfo`] the call fills.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_query_info(bo: *const Bo, info: *mut BoInfo) -> c_int {
    if bo.is_null() {
        // The C returns -EINVAL for a NULL bo, winsys, zero handle or info
        // (lg1xx_winsys.c:996-997).
        return -Errno::INVAL.raw_os_error();
    }
    // SAFETY: info is a valid out pointer per the contract, the C guards
    // !info (lg1xx_winsys.c:996), the port relies on the contract.
    let info_ref = unsafe { &mut *info };
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // query_info fires the GEM_OP ioctl, the C lg1xx_bo_query_info
    // (lg1xx_winsys.c:990).
    match unsafe { (*bo).query_info(info_ref) } {
        Ok(()) => 0,
        // INFALLIBLE: query_info returns Err only from an Errno, the zero
        // handle (bo.rs:273) or the ioctl errno, so raw_os_error is always Some.
        Err(err) => -err.raw_os_error().unwrap_or(-1),
    }
}

/// Read a buffer object's tiling flags over the C ABI.
///
/// Mirrors the C `lg1xx_bo_get_tiling` (`lg1xx_winsys.c:1016`): the C guards
/// `!bo || !bo->ws || !bo->handle || !tiling_info` and returns `-EINVAL`
/// (`:1021` to `:1022`), fires the `GEM_METADATA` `GET_METADATA` ioctl (`:1024`
/// to `:1027`) and returns `-errno` on failure (`:1029`) or writes the tiling
/// and returns 0 (`:1031` to `:1032`). The port guards the NULL bo like the C,
/// the owned `Arc<Device>` carrying the `!bo->ws` arm, [`Bo::get_tiling`]
/// checking the zero handle and the `&mut` carrying the `!tiling_info` arm,
/// and carries the read through [`Bo::get_tiling`].
///
/// # Safety
///
/// `bo` must be NULL or a valid BO handle and not yet destroyed. The C guards
/// at `:1021`. `tiling_info` must point to a valid `u64` the call fills.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_bo_get_tiling(bo: *const Bo, tiling_info: *mut u64) -> c_int {
    if bo.is_null() {
        // The C returns -EINVAL for a NULL bo, winsys, zero handle or
        // tiling_info (lg1xx_winsys.c:1021-1022).
        return -Errno::INVAL.raw_os_error();
    }
    // SAFETY: tiling_info is a valid out pointer per the contract, the C
    // guards !tiling_info (lg1xx_winsys.c:1021), the port relies on the
    // contract.
    let tiling_ref = unsafe { &mut *tiling_info };
    // SAFETY: bo is non-NULL per the check above, the deref is valid and
    // get_tiling fires the GEM_METADATA ioctl, the C lg1xx_bo_get_tiling
    // (lg1xx_winsys.c:1016).
    unsafe { (*bo).get_tiling(tiling_ref) }
}

/// Create a context over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_create` (`lg1xx_winsys.c:1082`): allocate the
/// kernel context with `CTX(ALLOC_CTX)` at normal priority, then build the
/// shared fence BO and the two ring BOs through [`Ctx::create`]. On failure
/// returns NULL, matching the C NULL return from the alloc failure (`:1100`),
/// and the C `fprintf` diagnostic (`:1098`) is printed by [`Ctx::create`]
/// through the log sink. The context handle is an [`Arc<Ctx>`], superseding the
/// Unit 20 [`Box<Ctx>`] statement, because `Cs::create` (`cs.rs:105`) and
/// `Submit::create` (`submit.rs:104`) take a `&Arc<Ctx>` and clone it, the C cs
/// and submit borrow the ctx (`lg1xx_winsys.c:1712`, `:2027`), and the create
/// hands the one reference to the handle with [`Arc::into_raw`].
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc). The C assumes a valid `ws`
/// and reads `ws->fd` with no NULL check (`:1096`). The caller owns the
/// returned handle and releases it with [`lg1xx_rs_ctx_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_create(dev: *const Device, skip_fixed_va: bool) -> *mut Ctx {
    // SAFETY: dev is a valid device handle per the contract, arc_clone shares
    // the device Arc, and Ctx::create fires the CTX alloc ioctl.
    match unsafe { Ctx::create(&arc_clone(dev.cast_mut()), skip_fixed_va) } {
        Ok(ctx) => arc_into_raw_mut(Arc::new(ctx)),
        Err(_) => ptr::null_mut(),
    }
}

/// Destroy a context over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_destroy` (`lg1xx_winsys.c:1160`). A NULL handle is
/// a no-op, the C `if (!ctx) return` (`:1166`). Releases the [`Arc`] reference
/// the create stored, and at a zero strong count its [`Drop`] runs: the
/// `CTX(FREE_CTX)` free, the shared bo-list destroy, the global BO releases and
/// the ring VA reservations returned to the manager, and the fence and ring BOs
/// release as the `Ctx` fields drop after the method, the set the C destroy body
/// runs (`:1169` to `:1203`). A `Cs` or `Submit` still holding a clone keeps the
/// `Ctx` alive past this release, the shared-ownership strengthening the C
/// borrowed ctx pointer does not have.
///
/// # Safety
///
/// `ctx` must be NULL or a valid context handle returned by
/// [`lg1xx_rs_ctx_create`] and not yet destroyed. The NULL arm returns without
/// a release. The non-NULL arm releases the Arc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_destroy(ctx: *mut Ctx) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: ctx is non-NULL per the check above and points to the Arc the
    // create stored, so from_raw releases it and the drop runs the Ctx Drop at
    // a zero strong count.
    unsafe { drop(Arc::from_raw(ctx)) };
}

/// Return a context's kernel id over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_id` (`lg1xx_winsys.c:1207`), which returns
/// `ctx->ctx_id` with no NULL check.
///
/// # Safety
///
/// `ctx` must be a valid context handle returned by [`lg1xx_rs_ctx_create`] and
/// not yet destroyed. The C reads `ctx->ctx_id` with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_id(ctx: *const Ctx) -> u32 {
    // SAFETY: ctx is a valid context handle per the contract, so the deref is
    // valid.
    unsafe { (*ctx).ctx_id() }
}

/// Return the device a context lives on over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_winsys` (`lg1xx_winsys.c:1213`), which returns
/// `ctx->ws` with no NULL check. The returned pointer is a borrowed device
/// handle (crate doc). The C returns a mutable `struct lg1xx_winsys *`, the
/// port returns a `const` handle consistent with the device accessor
/// convention.
///
/// # Safety
///
/// `ctx` must be a valid context handle and not yet destroyed. The C reads
/// `ctx->ws` with no NULL check.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_winsys(ctx: *const Ctx) -> *const Device {
    // SAFETY: ctx is a valid context handle per the contract, so the deref is
    // valid.
    borrowed_device_handle(unsafe { (*ctx).winsys() })
}

/// Register a buffer object into a context's shared bo-list set over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_bo_list_add` (`lg1xx_winsys.c:1220`): the C guards
/// a NULL ctx or bo (`:1224`), dedups by BO identity, caps at
/// `LG1XX_CTX_MAX_BOS` (`:1229`) and increments the BO refcnt (`:1232`). The
/// port guards both NULL handles, then [`Ctx::bo_list_add`] dedups, caps and
/// clones the BO Arc, the refcnt increment.
///
/// # Safety
///
/// `ctx` must be NULL or a valid context handle, and `bo` must be NULL or a
/// valid BO handle. The C guards both at `:1224`. The non-NULL arm shares the
/// BO through `arc_clone`, the C refcnt increment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_bo_list_add(ctx: *mut Ctx, bo: *mut Bo) {
    if ctx.is_null() || bo.is_null() {
        return;
    }
    // SAFETY: bo is a valid BO handle per the check above, arc_clone shares it,
    // the C refcnt increment at lg1xx_winsys.c:1232.
    let bo_arc = unsafe { arc_clone(bo) };
    // SAFETY: ctx is a valid context handle per the check above, so the deref
    // is valid and bo_list_add dedups, caps and clones the BO Arc.
    unsafe { (*ctx).bo_list_add(&bo_arc) };
}

/// Create a context's shared bo-list over the C ABI.
///
/// Mirrors the C `lg1xx_ctx_bo_list_create` (`lg1xx_winsys.c:1316`): the C
/// guards a NULL ctx (`:1321`), returns the existing handle when one is set
/// (`:1323`), and otherwise builds the shared bo-list from the ring and fence
/// BOs and the registered global BOs and CREATEs it once, returning 0 on an
/// empty list (`:1328`). The port guards the NULL handle, then
/// [`Ctx::bo_list_create`] returns the existing handle or CREATEs once.
///
/// # Safety
///
/// `ctx` must be NULL or a valid context handle. The C guards at `:1321`. The
/// non-NULL arm derefs and creates the bo-list.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_ctx_bo_list_create(ctx: *mut Ctx) -> u32 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: ctx is a valid context handle per the check above, so the deref
    // is valid and bo_list_create returns the existing handle or CREATEs once.
    unsafe { (*ctx).bo_list_create() }
}

/// Create a fence over the C ABI.
///
/// Mirrors the C `lg1xx_fence_create` (`lg1xx_winsys.c:1346`): wrap the
/// submission `seq` in a fence over the context. The C sets `ws` from
/// `lg1xx_ctx_winsys` (`:1353`) and `ctx_id` from `lg1xx_ctx_id` (`:1354`), each
/// guarded on a NULL ctx, the reference type carries that guard, and sets
/// `ip_type` to GFX (`:1355`), `seq` (`:1356`) and `refcnt` to 1 (`:1357`), the
/// `Arc` strong count. The C `!f` calloc guard (`:1350`) is the `Arc`
/// allocation, which the global allocator aborts on rather than returning a
/// null.
///
/// # Safety
///
/// `ctx` must be a valid context handle returned by [`lg1xx_rs_ctx_create`] and
/// not yet destroyed. The C guards a NULL ctx at `:1353` and `:1354`, but the
/// Rust [`Fence::create`] takes a `&Ctx`, the reference type carries that
/// guard, so the caller passes a non-NULL ctx. The caller owns the returned
/// handle and releases it with [`lg1xx_rs_fence_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_create(ctx: *const Ctx, seq: u64) -> *mut Fence {
    // SAFETY: ctx is a valid context handle per the contract, so the deref is
    // valid and Fence::create derives the device and ctx id from it.
    arc_into_raw_mut(unsafe { Fence::create(&*ctx, seq) })
}

/// Destroy a fence over the C ABI.
///
/// Mirrors the C `lg1xx_fence_destroy` (`lg1xx_winsys.c:1406`). A NULL handle is
/// a no-op, the C `if (!fence) return` (`:1408`). Releases the [`Arc`] reference
/// the create stored, so at a zero strong count the [`Fence`] allocation frees,
/// matching the C `--refcnt` and `FREE` (`:1412`, `:1415`). The C
/// `assert(fence->refcnt > 0)` (`:1411`) is carried by the `Arc`. The fence
/// holds no resource to release, the C `FREE` is the struct drop.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle returned by [`lg1xx_rs_fence_create`]
/// and not yet destroyed. The NULL arm returns without a reclaim. The non-NULL
/// arm releases the Arc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_destroy(fence: *mut Fence) {
    if fence.is_null() {
        return;
    }
    // SAFETY: fence is non-NULL per the check above and points to the Arc the
    // create stored, so from_raw reclaims it and the drop frees the allocation
    // at a zero strong count.
    unsafe { drop(Arc::from_raw(fence)) };
}

/// Move a fence reference into a slot over the C ABI.
///
/// Mirrors the C `lg1xx_fence_reference` (`lg1xx_winsys.c:1419`): the C reads
/// the old (`:1421`), returns early when the slot already holds `src` (`:1423`),
/// increments `src`'s refcnt (`:1427`), stores `src` (`:1429`) and destroys the
/// old (`:1432`). The port returns early on the same pointer equality, clones
/// `src`'s Arc for the slot, the refcount increment, and moves it in through
/// [`lg1xx_fence_reference`], which drops the old, the destroy.
///
/// # Safety
///
/// `dst` must be a valid pointer to a slot holding NULL or a valid fence handle,
/// and `src` must be NULL or a valid fence handle. The C assumes a valid `dst`
/// and reads `*dst` with no NULL check (`:1421`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_reference(dst: *mut *mut Fence, src: *mut Fence) {
    // SAFETY: dst is a valid slot pointer per the contract, so the read is sound.
    let old_ptr = unsafe { *dst };
    // The C early-returns when the slot already holds src
    // (lg1xx_winsys.c:1423), no refcount change.
    if old_ptr == src {
        return;
    }
    let old: Option<Arc<Fence>> = if old_ptr.is_null() {
        None
    } else {
        // SAFETY: old_ptr is a valid fence handle, from_raw reclaims it.
        let held = unsafe { Arc::from_raw(old_ptr) };
        Some(held)
    };
    // The caller keeps src, so clone its Arc for the slot, the C refcnt
    // increment at lg1xx_winsys.c:1427.
    let src_ref: Option<Arc<Fence>> = if src.is_null() {
        None
    } else {
        // SAFETY: src is a valid fence handle, arc_clone shares it.
        let shared = unsafe { arc_clone(src) };
        Some(shared)
    };
    let mut slot = old;
    lg1xx_fence_reference(&mut slot, src_ref);
    // SAFETY: dst is a valid slot pointer, the write is sound.
    unsafe {
        *dst = match slot {
            Some(arc) => arc_into_raw_mut(arc),
            None => ptr::null_mut(),
        };
    }
}

/// Set the target ring for a fence over the C ABI.
///
/// Mirrors the C `lg1xx_fence_set_ip_type` (`lg1xx_winsys.c:1399`): set the
/// target ring (GFX or DMA) for this fence's `WAIT_CS`. The C guards `!fence`
/// at `:1401`, the NULL check carries it. The C mutates `fence->ip_type`
/// through the pointer with no refcnt check (`:1402`). The `Arc` `get_mut`
/// yields the sole owner, and the C caller mutates a freshly created fence, the
/// sole owner (`lg1xx_context.c:989` to `:990`), so this is the Rust form of
/// that mutation. A shared fence is a no-op, the `get_mut` returns None and the
/// port skips the write, while the C mutates regardless, a divergence. Fences
/// reach a shared owner through `lg1xx_fence_reference` (`lg1xx_screen.c:1513`),
/// so a caller that references a fence and then sets its ip type would diverge,
/// the C writing and the port skipping, though no current caller does both.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle returned by [`lg1xx_rs_fence_create`]
/// and not yet destroyed. The NULL arm returns without a reclaim. The non-NULL
/// arm reclaims the Arc, sets the ip type through the sole owner and hands the
/// handle back.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_set_ip_type(fence: *mut Fence, ip_type: u32) {
    if fence.is_null() {
        return;
    }
    // SAFETY: fence is non-NULL per the check above and points to the Arc the
    // create stored, so from_raw reclaims it.
    let mut arc = unsafe { Arc::from_raw(fence) };
    // The C mutates fence->ip_type through the pointer (lg1xx_winsys.c:1402).
    // The Arc get_mut yields the sole owner. The C caller mutates a freshly
    // created fence, the sole owner (lg1xx_context.c:989 to :990).
    if let Some(f) = Arc::get_mut(&mut arc) {
        f.set_ip_type(ip_type);
    }
    // into_raw hands the handle back so the caller keeps using the original
    // pointer, the C set-ip-type leaves the handle unchanged.
    let _ = Arc::into_raw(arc);
}

/// Wait for a fence over the C ABI.
///
/// Mirrors the C `lg1xx_fence_wait` (`lg1xx_winsys.c:1436`): wait for the
/// submission to signal. A NULL handle or a `seq` of zero is "already signalled"
/// and returns true without the ioctl, the C `!fence || fence->seq == 0` guard
/// (`:1443`), the NULL arm the NULL check and the `seq` arm [`Fence::wait`]. The
/// C builds the `WAIT_CS` union (`:1449` to `:1454`), defaults a zero timeout to
/// three seconds from now (`:1450`), fires the ioctl on the device fd (`:1456`)
/// and returns `out.status == 0` (`:1469`). The C gates the failure on `if (r)`
/// (`:1457`), the port carries the C failure.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle and not yet destroyed. The NULL
/// arm returns true without a deref. The non-NULL arm reads the seq and fires
/// the ioctl through [`Fence::wait`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_wait(fence: *const Fence, timeout_ns: u64) -> bool {
    if fence.is_null() {
        return true;
    }
    // SAFETY: fence is non-NULL per the check above, so the deref is valid and
    // wait reads the seq and fires the WAIT_CS ioctl.
    unsafe { (*fence).wait(timeout_ns) }
}

/// Return the submission sequence a fence wraps over the C ABI.
///
/// Mirrors the C `lg1xx_fence_get_seq` (`lg1xx_winsys.c:1476`): the submission
/// sequence this fence wraps, zero for "already signalled". The C returns
/// `fence ? fence->seq : 0` (`:1478`), the NULL arm the NULL check.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle and not yet destroyed. The NULL
/// arm returns 0 without a deref. The non-NULL arm reads the seq through
/// [`Fence::get_seq`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_get_seq(fence: *const Fence) -> u64 {
    if fence.is_null() {
        return 0;
    }
    // SAFETY: fence is non-NULL per the check above, so the deref is valid.
    unsafe { (*fence).get_seq() }
}

/// Export a fence as a `sync_file` fd over the C ABI.
///
/// Mirrors the C `lg1xx_fence_export_sync_file` (`lg1xx_winsys.c:1519`): a
/// `seq` of zero is "never submitted", already signalled, and exports through
/// [`lg1xx_rs_device_export_signalled_sync_file`] (`:1527` to `:1528`), a `seq` of
/// one or more goes through the gsgpu `FENCE_TO_HANDLE` ioctl with
/// `GET_SYNC_FILE_FD` and the kernel returns the fd in `out.handle` (`:1547`). The
/// fence is identified by the full `(ctx_id, ip_type, ip_instance, ring, seq_no)`
/// tuple, not just seq, the C comment (`:1530` to `:1532`). A NULL handle returns
/// -1, the C `!fence` arm of `if (!fence || !fence->ws) return -1` (`:1524`), the
/// `!fence->ws` arm carried by the owned `Arc<Device>` the fence holds. The C
/// takes a mutable pointer but only reads, so this tightens to `*const` like the
/// `wait` entry, the Rust `export_sync_file` being immutable.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle and not yet destroyed. The NULL
/// arm returns -1 without a deref. The non-NULL arm reads the tuple and fires the
/// ioctl through [`Fence::export_sync_file`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_export_sync_file(fence: *const Fence) -> c_int {
    if fence.is_null() {
        return -1;
    }
    // SAFETY: fence is non-NULL per the guard above, so the deref is valid and
    // export_sync_file reads the tuple and fires the FENCE_TO_HANDLE ioctl, the C
    // lg1xx_fence_export_sync_file (lg1xx_winsys.c:1519).
    unsafe { (*fence).export_sync_file() }
}

/// Export a fence as a `drm_syncobj` handle over the C ABI.
///
/// Mirrors the C `lg1xx_fence_export_syncobj` (`lg1xx_winsys.c:1633`): a `seq` of
/// zero is "already signalled" and mints a `SIGNALED` syncobj so a `SYNCOBJ_IN`
/// wait on it is a no-op (`:1641` to `:1644`), a `seq` of one or more goes through
/// the gsgpu `FENCE_TO_HANDLE` ioctl with `GET_SYNCOBJ` and returns the handle
/// (`:1660`). A NULL handle returns -1, the C `!fence` arm of
/// `if (!fence || !fence->ws) return -1` (`:1638`), the `!fence->ws` arm carried by
/// the owned `Arc<Device>`. The C takes a mutable pointer but only reads, so this
/// tightens to `*const` like the `wait` entry, the Rust `export_syncobj` being
/// immutable.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle and not yet destroyed. The NULL
/// arm returns -1 without a deref. The non-NULL arm reads the tuple and fires the
/// ioctl through [`Fence::export_syncobj`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_export_syncobj(fence: *const Fence) -> c_int {
    if fence.is_null() {
        return -1;
    }
    // SAFETY: fence is non-NULL per the guard above, so the deref is valid and
    // export_syncobj reads the tuple and fires the FENCE_TO_HANDLE ioctl, the C
    // lg1xx_fence_export_syncobj (lg1xx_winsys.c:1633).
    unsafe { (*fence).export_syncobj() }
}

/// Export a fence as a syncobj fd over the C ABI.
///
/// Mirrors the C `lg1xx_fence_export_syncobj_fd` (`lg1xx_winsys.c:1665`): a
/// `seq` of zero mints a `SIGNALED` syncobj, exports it as a `sync_file` fd and
/// destroys it (`:1673` to `:1682`), the C inlining this rather than calling
/// `lg1xx_winsys_export_signalled_sync_file`, and the port inlines it too through
/// [`Fence::export_syncobj_fd`]. A `seq` of one or more goes through the gsgpu
/// `FENCE_TO_HANDLE` ioctl with `GET_SYNCOBJ_FD` and returns the fd (`:1698`). A
/// NULL handle returns -1, the C `!fence` arm of `if (!fence || !fence->ws)
/// return -1` (`:1670`), the `!fence->ws` arm carried by the owned `Arc<Device>`.
/// The C takes a mutable pointer but only reads, so this tightens to `*const` like
/// the `wait` entry, the Rust `export_syncobj_fd` being immutable.
///
/// # Safety
///
/// `fence` must be NULL or a valid fence handle and not yet destroyed. The NULL
/// arm returns -1 without a deref. The non-NULL arm reads the tuple and fires the
/// ioctl through [`Fence::export_syncobj_fd`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_fence_export_syncobj_fd(fence: *const Fence) -> c_int {
    if fence.is_null() {
        return -1;
    }
    // SAFETY: fence is non-NULL per the guard above, so the deref is valid and
    // export_syncobj_fd reads the tuple and fires the FENCE_TO_HANDLE ioctl, the C
    // lg1xx_fence_export_syncobj_fd (lg1xx_winsys.c:1665).
    unsafe { (*fence).export_syncobj_fd() }
}

/// Create a command stream over the C ABI.
///
/// Mirrors the C `lg1xx_cs_create` (`lg1xx_winsys.c:1751`): CALLOC the cs, set
/// the fields, point `ib_bo` and `ib_va` at the context GFX ring BO (`:1767`,
/// `:1768`), map it (`:1769`) and fail on `MAP_FAILED` (`:1770`), then memset
/// `LG1XX_RING_SIZE` over the ring map (`:1772`). The port shares the device and
/// ctx Arcs through `arc_clone`, [`Cs::create`] maps the ring BO and clones
/// them, and the `Err` is the C `MAP_FAILED` NULL return. The C CALLOC failure
/// (`:1755`) is the `Box::new` abort, the documented allocation divergence. The
/// C derefs the ctx (`:1767`) with no NULL check and the port clones both Arcs,
/// so both handles must be valid.
///
/// # Safety
///
/// `dev` must be a valid device handle (crate doc) and `ctx` a valid handle
/// returned by [`lg1xx_rs_ctx_create`] and not yet destroyed. The caller owns
/// the returned handle and releases it with [`lg1xx_rs_cs_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_create(dev: *const Device, ctx: *const Ctx) -> *mut Cs {
    // SAFETY: dev is a valid device handle per the contract, arc_clone shares
    // the device Arc, the C stores it at lg1xx_winsys.c:1758.
    let dev_arc = unsafe { arc_clone(dev.cast_mut()) };
    // SAFETY: ctx is a valid context handle per the contract, arc_clone shares
    // the ctx Arc, the C derefs it at lg1xx_winsys.c:1767.
    let ctx_arc = unsafe { arc_clone(ctx.cast_mut()) };
    match Cs::create(&dev_arc, &ctx_arc) {
        Ok(cs) => Box::into_raw(Box::new(cs)),
        Err(_) => ptr::null_mut(),
    }
}

/// Destroy a command stream over the C ABI.
///
/// Mirrors the C `lg1xx_cs_destroy` (`lg1xx_winsys.c:1782`). A NULL handle is a
/// no-op, the C `if (!cs) return` (`:1786`). Reclaims the [`Box`] the create
/// stored, so its [`Drop`] runs: the `bos` `Vec` drop releases each `Arc<Bo>`,
/// the C `lg1xx_bo_destroy` loop (`:1789`), and the `ib_bo` and the context
/// fence BO are not destroyed here, ctx-owned, the C `:1792`. The C `FREE(cs)`
/// (`:1794`) is the struct drop.
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle returned by
/// [`lg1xx_rs_cs_create`] and not yet destroyed. The NULL arm returns without a
/// reclaim. The non-NULL arm reclaims the Box and runs the Drop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_destroy(cs: *mut Cs) {
    if cs.is_null() {
        return;
    }
    // SAFETY: cs is non-NULL per the check above and points to the Box the
    // create stored, so from_raw reclaims it and the drop runs the Cs Drop.
    unsafe { drop(Box::from_raw(cs)) };
}

/// Append a dword to the command stream's index buffer over the C ABI.
///
/// Mirrors the C `lg1xx_cs_add_dword` (`lg1xx_winsys.c:1798`). A NULL handle or
/// a full buffer returns false, the C `!cs || ib_dw >= LG1XX_IB_SIZE / 4` guard
/// (`:1800`). Otherwise [`Cs::add_dword`] writes through the cached ring map and
/// advances `ib_dw`, the C `ib_map[ib_dw++]` (`:1803`).
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards both at
/// `:1800`. The non-NULL arm derefs and appends.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_add_dword(cs: *mut Cs, dword: u32) -> bool {
    if cs.is_null() {
        return false;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // add_dword appends the dword bounded by LG1XX_IB_SIZE / 4, the C
    // lg1xx_cs_add_dword (lg1xx_winsys.c:1798).
    unsafe { (*cs).add_dword(dword) }
}

/// Register a buffer object into a command stream's residency list over the C
/// ABI.
///
/// Mirrors the C `lg1xx_cs_add_bo` (`lg1xx_winsys.c:1808`): capped at
/// `LG1XX_MAX_BOS` (`:1810`), it pushes the BO and increments its refcnt
/// (`:1813`, `:1814`). The C has no NULL guard on either handle, unlike the
/// other CS functions, the port carries cs as a reference and shares the BO
/// through `arc_clone`, the C `bo->refcnt++`.
///
/// # Safety
///
/// `cs` and `bo` must be valid handles returned by [`lg1xx_rs_cs_create`] and
/// [`lg1xx_rs_bo_create`] or [`lg1xx_rs_bo_from_handle`] and not yet destroyed.
/// The C derefs both with no NULL check (`:1810`, `:1814`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_add_bo(cs: *mut Cs, bo: *mut Bo) {
    // SAFETY: bo is a valid BO handle per the contract, arc_clone shares it, the
    // C refcnt increment at lg1xx_winsys.c:1814.
    let bo_arc = unsafe { arc_clone(bo) };
    // SAFETY: cs is a valid command-stream handle per the contract, so the deref
    // is valid and add_bo pushes the BO Arc capped at LG1XX_MAX_BOS, the C
    // lg1xx_cs_add_bo (lg1xx_winsys.c:1808).
    unsafe { (*cs).add_bo(&bo_arc) };
}

/// Select the target ring for a command stream over the C ABI.
///
/// Mirrors the C `lg1xx_cs_set_ip_type` (`lg1xx_winsys.c:1818`). A NULL handle
/// is a no-op, the C `if (!cs) return` (`:1820`). Otherwise [`Cs::set_ip_type`]
/// resets `ib_dw` (`:1825`), reselects the context ring BO by ip type
/// (`:1826` to `:1831`), re-maps and memsets `LG1XX_RING_SIZE` only on the map
/// success arm (`:1833` to `:1835`).
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards at `:1820`.
/// The non-NULL arm derefs and reselects.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_set_ip_type(cs: *mut Cs, ip_type: u32) {
    if cs.is_null() {
        return;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // set_ip_type reselects the ring BO and resets the IB, the C
    // lg1xx_cs_set_ip_type (lg1xx_winsys.c:1818).
    unsafe { (*cs).set_ip_type(ip_type) }
}

/// Set a command stream's FENCE chunk offset over the C ABI.
///
/// Mirrors the C `lg1xx_cs_set_fence_offset` (`lg1xx_winsys.c:1839`). A NULL
/// handle is a no-op, the C `if (cs)` guard (`:1841`). Otherwise
/// [`Cs::set_fence_offset`] stores the offset (`:1842`).
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards at `:1841`.
/// The non-NULL arm derefs and stores.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_set_fence_offset(cs: *mut Cs, offset: u32) {
    if cs.is_null() {
        return;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // set_fence_offset stores the offset, the C lg1xx_cs_set_fence_offset
    // (lg1xx_winsys.c:1839).
    unsafe { (*cs).set_fence_offset(offset) }
}

/// Set a command stream's IB chunk flags over the C ABI.
///
/// Mirrors the C `lg1xx_cs_set_ib_flags` (`lg1xx_winsys.c:1846`). A NULL handle
/// is a no-op, the C `if (cs)` guard (`:1848`). Otherwise [`Cs::set_ib_flags`]
/// stores the flags (`:1849`).
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards at `:1848`.
/// The non-NULL arm derefs and stores.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_set_ib_flags(cs: *mut Cs, flags: u32) {
    if cs.is_null() {
        return;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // set_ib_flags stores the flags, the C lg1xx_cs_set_ib_flags
    // (lg1xx_winsys.c:1846).
    unsafe { (*cs).set_ib_flags(flags) }
}

/// Flush a command stream over the C ABI.
///
/// Mirrors the C `lg1xx_cs_flush` (`lg1xx_winsys.c:2003`). A NULL handle returns
/// 0, the C `if (!cs) return 0` (`:2007`). Otherwise [`Cs::flush`] runs the
/// submit core on the command stream passing the ring BO CPU mapping as `ib`,
/// the C `cs->ib_map` (`:2011`), then resets `ib_dw` to 0 on both arms (`:2015`)
/// and returns the seq.
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards at `:2007`.
/// The non-NULL arm derefs, submits and resets.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_flush(cs: *mut Cs) -> u64 {
    if cs.is_null() {
        return 0;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // flush runs the submit core and resets the IB, the C lg1xx_cs_flush
    // (lg1xx_winsys.c:2003).
    unsafe { (*cs).flush() }
}

/// Return the dwords a command stream has used over the C ABI.
///
/// Mirrors the C `lg1xx_cs_used_dw` (`lg1xx_winsys.c:1853`), which returns
/// `cs ? cs->ib_dw : 0`. A NULL handle returns 0. The port returns a `const`
/// handle, the read-only accessor convention, sound because [`Cs::used_dw`] is
/// immutable.
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C reads it with the
/// ternary at `:1855`, no separate NULL arm beyond it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_used_dw(cs: *const Cs) -> u32 {
    if cs.is_null() {
        return 0;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // used_dw reads ib_dw, the C lg1xx_cs_used_dw (lg1xx_winsys.c:1853).
    unsafe { (*cs).used_dw() }
}

/// Read a command stream's fence value over the C ABI.
///
/// Mirrors the C `lg1xx_cs_read_fence` (`lg1xx_winsys.c:1859`). A NULL handle,
/// ctx or fence BO returns 0, the C `!cs || !cs->ctx || !cs->ctx->fence_bo`
/// guard (`:1863`), the latter two collapsing on the owned `Arc` fields.
/// Otherwise [`Cs::read_fence`] maps the context fence BO and reads a u64 after
/// a full barrier, the C `__sync_synchronize` (`:1870`) and `*p` (`:1871`),
/// returning 0 on the map failure (`:1867`). The port returns a `const` handle,
/// the read-only accessor convention.
///
/// # Safety
///
/// `cs` must be NULL or a valid command-stream handle. The C guards at `:1863`.
/// The non-NULL arm derefs and reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_cs_read_fence(cs: *const Cs) -> u64 {
    if cs.is_null() {
        return 0;
    }
    // SAFETY: cs is non-NULL per the guard above, so the deref is valid and
    // read_fence maps the fence BO and reads the value, the C
    // lg1xx_cs_read_fence (lg1xx_winsys.c:1859).
    unsafe { (*cs).read_fence() }
}

/// Clone a C array of BO handles into temporary [`Arc`] handles.
///
/// The C `bos` array holds `struct lg1xx_bo *const` pointers and the C
/// `lg1xx_ctx_build_bo_list` reads the handles without refcounting
/// (`lg1xx_winsys.c:1276`). The C skips a NULL entry (`if (bos[i])` at `:1277`),
/// while the port `arc_clone`s every entry, so a NULL entry is UB on the port
/// side, the contract requiring valid handles.
/// The Rust submit methods take `&[Arc<Bo>]`, so the port clones each handle's
/// Arc into a temporary vector, the refcount bump and release around the submit,
/// the cost of the Rust interface. A zero `num_bos` yields an empty vector and
/// the array is not read.
///
/// # Safety
///
/// `bos` must be NULL or point to `num_bos` valid BO handles created by the
/// matching [`Arc::into_raw`] and not yet released, all alive for the call.
unsafe fn clone_bo_array(bos: *const *mut Bo, num_bos: u32) -> Vec<Arc<Bo>> {
    let mut out: Vec<Arc<Bo>> = Vec::new();
    let mut p = bos;
    for _ in 0..num_bos {
        // SAFETY: p is in bounds for num_bos iterations and *p is a valid BO
        // handle.
        let handle = unsafe { *p };
        // SAFETY: handle is a valid BO handle per the deref above, arc_clone
        // clones its Arc.
        out.push(unsafe { arc_clone(handle) });
        // SAFETY: p advances within the array for the num_bos iterations.
        unsafe { p = p.add(1) };
    }
    out
}

/// Borrow the C syncobj array as a slice for the duration of the submit call.
///
/// The C array is alive for the call, the ioctl copies it synchronously
/// (`lg1xx_winsys.h:390`). The C `submit_core` passes the array pointer to the
/// ioctl only when the count is non-zero (`lg1xx_winsys.c:1957`, `:1964`), so a
/// zero count yields an empty slice and the null array pointer is never passed.
/// A non-zero count means the pointer is valid for that many u32 values, the C
/// contract.
///
/// # Safety
///
/// `ptr` must be NULL or point to `count` initialized `u32` values, non-null when
/// `count` is greater than zero, all alive for the duration of the submit call.
unsafe fn borrow_sync<'a>(ptr: *const u32, count: u32) -> &'a [u32] {
    // INFALLIBLE: the u32 count fits usize on every supported target, so the
    // try_from never fails and the fallback is unreachable.
    let len = usize::try_from(count).unwrap_or(usize::MAX);
    // A zero count yields an empty slice over a dangling non-null pointer, since
    // from_raw_parts rejects a null pointer even at length zero, and the C
    // submit_core passes the array pointer to the ioctl only when the count is
    // non-zero (lg1xx_winsys.c:1957, :1964), so the pointer is never passed at
    // zero count.
    let base = if count == 0 {
        ptr::dangling::<u32>()
    } else {
        ptr
    };
    // SAFETY: base is non-null and aligned, and valid for len values per the
    // contract above, so from_raw_parts is in range.
    unsafe { std::slice::from_raw_parts(base, len) }
}

/// Create a submit handle over the C ABI.
///
/// Mirrors the C `lg1xx_submit_create` (`lg1xx_winsys.c:2032`): the C
/// CALLOCs the submit (`:2034`), returns NULL on the calloc failure (`:2036` to
/// `:2037`), sets `submit->ctx = ctx` (`:2038`) and returns it. The port feeds
/// the capi ctx handle to [`Submit::create`] (`submit.rs:104`), which clones the
/// `Arc<Ctx>`, zeroes `last_seq` and stores the ctx, and `Box::into_raw`s the
/// result. The C CALLOC failure is the `Box::new` abort, the documented
/// allocation divergence, the [`lg1xx_rs_cs_create`] precedent. The C stores the
/// ctx with no NULL check (`:2038`), a store that does not deref it, so a NULL
/// ctx is defined in the C and the C `submit_ring` guards `!submit->ctx`
/// (`:2056`), while the port `arc_clone` derefs the ctx and a NULL ctx is UB on
/// the port side, the contract requiring a valid handle.
///
/// # Safety
///
/// `ctx` must be a valid context handle returned by [`lg1xx_rs_ctx_create`] and
/// not yet destroyed. The caller owns the returned handle and releases it with
/// [`lg1xx_rs_submit_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_create(ctx: *const Ctx) -> *mut Submit {
    // SAFETY: ctx is a valid context handle per the contract, arc_clone shares
    // the ctx Arc, the C stores it at lg1xx_winsys.c:2038 with no NULL check.
    let ctx_arc = unsafe { arc_clone(ctx.cast_mut()) };
    Box::into_raw(Box::new(Submit::create(&ctx_arc)))
}

/// Destroy a submit handle over the C ABI.
///
/// Mirrors the C `lg1xx_submit_destroy` (`lg1xx_winsys.c:2043`). The C
/// `FREE(submit)` (`:2045`) is `os_free` (`util/u_memory.h:50`), the stdc
/// `os_free` being `free` (`util/os_memory_stdc.h:43`), and `free(NULL)` is a
/// no-op, so the C tolerates a NULL handle with no explicit guard. The port
/// guards NULL to keep the null arm a no-op too, because the Rust [`Submit`]
/// holds an `Arc<Ctx>` (`submit.rs:90`) and `Box::from_raw(NULL)` followed by the
/// drop would null-dereference the Arc to release it, which `free(NULL)` does
/// not do. The non-NULL arm reclaims the [`Box`] the create stored, so its drop
/// runs: the `Arc<Ctx>` clone is released, one context reference, the
/// shared-ownership strengthening the C borrowed `submit->ctx` pointer does not
/// have, the [`lg1xx_rs_cs_destroy`] precedent.
///
/// # Safety
///
/// `submit` must be NULL or a valid submit handle returned by
/// [`lg1xx_rs_submit_create`] and not yet destroyed. The NULL arm returns
/// without a reclaim. The non-NULL arm reclaims the Box and runs the drop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_destroy(submit: *mut Submit) {
    if submit.is_null() {
        return;
    }
    // SAFETY: submit is non-NULL per the check above and points to the Box the
    // create stored, so from_raw reclaims it and the drop releases the ctx Arc.
    unsafe { drop(Box::from_raw(submit)) };
}

/// Submit a pre-built index buffer on the GFX ring over the C ABI.
///
/// Mirrors the C `lg1xx_submit_gfx` (`lg1xx_winsys.c:2066`): the C calls the
/// static `submit_ring` (`:2049`) with `LOONGGPU_HW_IP_GFX` and fence offset 0
/// (`:2070` to `:2071`), and `submit_ring` guards `!submit || !submit->ctx`
/// (`:2056`) return 0. The Rust [`Submit::gfx`] (`submit.rs:134`) collapses that
/// guard on the owned container and the `Arc<Ctx>`, and the C `lg1xx_submit_gfx`
/// function itself carries no in-function NULL-handle guard, so the port relies
/// on the contract and a NULL submit is UB on the port side, the C `submit_ring`
/// tolerating it. The port returns a `mut` handle, the
/// mutator convention, [`Submit::gfx`] being `&mut self`.
///
/// # Safety
///
/// `submit` must be a valid submit handle returned by [`lg1xx_rs_submit_create`]
/// and not yet destroyed. `ib` must point to `num_dw` dwords and `bos` to
/// `num_bos` BO handles, all valid for the call. The caller owns the returned
/// seq.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_gfx(
    submit: *mut Submit,
    ib: *const u32,
    num_dw: u32,
    bos: *const *mut Bo,
    num_bos: u32,
) -> u64 {
    // SAFETY: submit is a valid handle per the contract, the deref is valid and
    // gfx submits the IB on the GFX ring, the C lg1xx_submit_gfx
    // (lg1xx_winsys.c:2066). The bos array is cloned into temporary Arc<Bo>
    // handles, the C reads the handles without refcounting
    // (lg1xx_winsys.c:1276), the temporary clone is the cost of the Rust
    // &[Arc<Bo>] interface.
    let bos_vec = unsafe { clone_bo_array(bos, num_bos) };
    // SAFETY: submit is non-NULL per the contract, the deref is valid.
    unsafe { (*submit).gfx(ib, num_dw, &bos_vec) }
}

/// Submit a pre-built index buffer on the GFX ring with sync chunks over the C
/// ABI.
///
/// Mirrors the C `lg1xx_submit_gfx_sync` (`lg1xx_winsys.c:2075`): the C calls
/// the static `submit_ring` (`:2049`) with `LOONGGPU_HW_IP_GFX`, fence offset 0
/// and the caller `sync` (`:2080` to `:2081`). The `sync` may be NULL, the
/// `Option` carries it. The sync struct is the C-ABI [`SubmitSyncC`] mirror,
/// converted into the Rust [`SubmitSync`] slices for the call. The C function
/// carries no in-function NULL-handle guard, so the port relies on the contract
/// and a NULL submit is UB on the port side, the C `submit_ring` tolerating it.
///
/// # Safety
///
/// `submit` must be a valid submit handle. `ib` must point to `num_dw` dwords and
/// `bos` to `num_bos` BO handles. `sync` must be NULL or point to a valid
/// [`SubmitSyncC`] whose arrays are alive for the call, the C ioctl copies them
/// synchronously (`lg1xx_winsys.h:390`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_gfx_sync(
    submit: *mut Submit,
    ib: *const u32,
    num_dw: u32,
    bos: *const *mut Bo,
    num_bos: u32,
    sync: *const SubmitSyncC,
) -> u64 {
    // SAFETY: bos is NULL or points to num_bos valid BO handles per the contract,
    // clone_bo_array clones each Arc into a temporary vector.
    let bos_vec = unsafe { clone_bo_array(bos, num_bos) };
    let sync_ref = if sync.is_null() {
        None
    } else {
        // SAFETY: sync is non-NULL per the check above, the deref copies the C
        // struct, the fields are Copy, and the arrays are alive for the call.
        let c = unsafe { *sync };
        // SAFETY: the arrays are alive for the call, a zero count yields an empty
        // slice over a dangling non-null pointer, and the C submit_core passes the
        // array pointer to the ioctl only when the count is non-zero
        // (lg1xx_winsys.c:1957, :1964).
        let syncobj_in = unsafe { borrow_sync(c.syncobj_in, c.num_syncobj_in) };
        // SAFETY: the syncobj_out array carries the same reasoning as the
        // syncobj_in above, alive for the call and a zero count yields an empty
        // slice.
        let syncobj_out = unsafe { borrow_sync(c.syncobj_out, c.num_syncobj_out) };
        Some(SubmitSync {
            syncobj_in,
            syncobj_out,
        })
    };
    // SAFETY: submit is a valid handle per the contract, the deref is valid and
    // gfx_sync submits the IB on the GFX ring with the sync chunks, the C
    // lg1xx_submit_gfx_sync (lg1xx_winsys.c:2075).
    unsafe { (*submit).gfx_sync(ib, num_dw, &bos_vec, sync_ref.as_ref()) }
}

/// Submit a pre-built index buffer on the XDMA ring over the C ABI.
///
/// Mirrors the C `lg1xx_submit_xdma` (`lg1xx_winsys.c:2085`): the C calls the
/// static `submit_ring` (`:2049`) with `LOONGGPU_HW_IP_DMA` and fence offset 16
/// (`:2089` to `:2090`). The Rust [`Submit::xdma`] (`submit.rs:156`) does the
/// same. The C function carries no in-function NULL-handle guard, so the port
/// relies on the contract and a NULL submit is UB on the port side, the C
/// `submit_ring` tolerating it.
///
/// # Safety
///
/// `submit` must be a valid submit handle returned by [`lg1xx_rs_submit_create`]
/// and not yet destroyed. `ib` must point to `num_dw` dwords and `bos` to
/// `num_bos` BO handles, all valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_xdma(
    submit: *mut Submit,
    ib: *const u32,
    num_dw: u32,
    bos: *const *mut Bo,
    num_bos: u32,
) -> u64 {
    // SAFETY: bos is NULL or points to num_bos valid BO handles per the contract,
    // clone_bo_array clones each Arc into a temporary vector.
    let bos_vec = unsafe { clone_bo_array(bos, num_bos) };
    // SAFETY: submit is a valid handle per the contract, the deref is valid and
    // xdma submits the IB on the XDMA ring, the C lg1xx_submit_xdma
    // (lg1xx_winsys.c:2085).
    unsafe { (*submit).xdma(ib, num_dw, &bos_vec) }
}

/// Read a submit's fence value over the C ABI.
///
/// Mirrors the C `lg1xx_submit_read_fence` (`lg1xx_winsys.c:2094`). A NULL
/// handle, ctx or fence BO returns 0, the C `!submit || !submit->ctx ||
/// !submit->ctx->fence_bo` guard (`:2098`), the latter two collapsing on the
/// owned `Arc` fields. Otherwise [`Submit::read_fence`] (`submit.rs:175`) maps
/// the context fence BO and reads a u32 at the ring offset after a full barrier,
/// the C `__sync_synchronize` (`:2105`) and `p[...]` (`:2106`), returning 0 on
/// the map failure (`:2102`). The port returns a `const` handle, the read-only
/// accessor convention, [`Submit::read_fence`] being `&self`.
///
/// # Safety
///
/// `submit` must be NULL or a valid submit handle. The C guards at `:2098`. The
/// non-NULL arm derefs and reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_read_fence(submit: *const Submit, ip_type: u32) -> u64 {
    if submit.is_null() {
        return 0;
    }
    // SAFETY: submit is non-NULL per the guard above, so the deref is valid and
    // read_fence maps the fence BO and reads the value, the C
    // lg1xx_submit_read_fence (lg1xx_winsys.c:2094).
    unsafe { (*submit).read_fence(ip_type) }
}

/// Return the submission seq a submit last recorded over the C ABI.
///
/// Mirrors the C `lg1xx_submit_last_seq` (`lg1xx_winsys.c:2110`), which returns
/// `submit ? submit->last_seq : 0` (`:2112`). A NULL handle returns 0. The port
/// returns a `const` handle, the read-only accessor convention, [`Submit::last_seq`]
/// being `&self`.
///
/// # Safety
///
/// `submit` must be NULL or a valid submit handle. The C reads it with the
/// ternary at `:2112`, no separate NULL arm beyond it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_submit_last_seq(submit: *const Submit) -> u64 {
    if submit.is_null() {
        return 0;
    }
    // SAFETY: submit is non-NULL per the guard above, so the deref is valid and
    // last_seq reads the recorded seq, the C lg1xx_submit_last_seq
    // (lg1xx_winsys.c:2110).
    unsafe { (*submit).last_seq() }
}

/// Return the read-wait deadline over the C ABI.
///
/// Mirrors the C `lg1xx_read_wait_deadline_ns` (`lg1xx_winsys.c:103`): read
/// `LG1XX_READ_WAIT_MS` per call and return the deadline `now_ns() + ms`
/// milliseconds, the C defaulting 3000 ms for an unset or empty value (`:106`)
/// and the `+` wrapping (`:108`). The readback path (`lg1xx_context.c:5252`,
/// `:5969`) feeds this to `lg1xx_fence_wait`, and the read path (`:5956`) to
/// `lg1xx_bo_wait_idle`. The entry delegates to the [`lg1xx_read_wait_deadline_ns`]
/// winsys function, which carries the knob parse and the wrapping add.
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_read_wait_deadline_ns() -> u64 {
    lg1xx_read_wait_deadline_ns()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of, size_of_val};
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
    impl CType for *const u32 {
        const C_TYPE: &'static str = "const uint32_t *";
    }

    /// Read the C spelling of a field's actual Rust type, so the type assert ties
    /// the header to the Rust type and a divergent edit fails the bound.
    fn c_type_of<T: CType>(_: &T) -> &'static str {
        T::C_TYPE
    }

    /// Build the offset and type probe lines for one field of a struct mirror,
    /// the two `_Static_assert` lines every layout check pushes per field.
    fn field_probe_lines(
        struct_name: &str,
        field: &str,
        offset: usize,
        c_type: &str,
    ) -> [String; 2] {
        [
            format!(
                "_Static_assert(offsetof({struct_name}, {field}) == {offset}, \
                 \"offsetof {field}\");"
            ),
            format!(
                "_Static_assert(__builtin_types_compatible_p(\
                 __typeof((({struct_name} *)0)->{field}), {c_type}), \
                 \"type {field}\");"
            ),
        ]
    }

    /// Build the C probe source that asserts the `lg1xx_rs_device_info` layout
    /// against the Rust [`DeviceInfo`]: the struct size and alignment, every
    /// field offset and every field type, as `_Static_assert` lines the host C
    /// compiler checks. Each line is one probe, joined with newlines.
    fn device_info_probe_source() -> String {
        let mut probes: Vec<String> = vec![
            String::from("#include \"lg1xx_rs.h\""),
            String::from("#include <stddef.h>"),
            format!(
                "_Static_assert(sizeof(struct lg1xx_rs_device_info) == {}, \
                 \"sizeof lg1xx_rs_device_info\");",
                size_of::<DeviceInfo>()
            ),
            format!(
                "_Static_assert(_Alignof(struct lg1xx_rs_device_info) == {}, \
                 \"alignof lg1xx_rs_device_info\");",
                align_of::<DeviceInfo>()
            ),
        ];
        let info = DeviceInfo::default();
        macro_rules! field {
            ($field:ident) => {{
                let name = stringify!($field);
                probes.extend(field_probe_lines(
                    "struct lg1xx_rs_device_info",
                    name,
                    offset_of!(DeviceInfo, $field),
                    c_type_of(&info.$field),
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

    /// Build the C probe source that asserts the `lg1xx_rs_submit_sync` layout
    /// against the Rust [`SubmitSyncC`]: the struct size and alignment, every
    /// field offset and every field type, as `_Static_assert` lines the host C
    /// compiler checks. Each line is one probe, joined with newlines.
    fn submit_sync_probe_source() -> String {
        let mut probes: Vec<String> = vec![
            String::from("#include \"lg1xx_rs.h\""),
            String::from("#include <stddef.h>"),
            format!(
                "_Static_assert(sizeof(struct lg1xx_rs_submit_sync) == {}, \
                 \"sizeof lg1xx_rs_submit_sync\");",
                size_of::<SubmitSyncC>()
            ),
            format!(
                "_Static_assert(_Alignof(struct lg1xx_rs_submit_sync) == {}, \
                 \"alignof lg1xx_rs_submit_sync\");",
                align_of::<SubmitSyncC>()
            ),
        ];
        let sync = SubmitSyncC {
            syncobj_in: ptr::null(),
            num_syncobj_in: 0,
            syncobj_out: ptr::null(),
            num_syncobj_out: 0,
        };
        macro_rules! field {
            ($field:ident) => {{
                let name = stringify!($field);
                probes.extend(field_probe_lines(
                    "struct lg1xx_rs_submit_sync",
                    name,
                    offset_of!(SubmitSyncC, $field),
                    c_type_of(&sync.$field),
                ));
            }};
        }
        field!(syncobj_in);
        field!(num_syncobj_in);
        field!(syncobj_out);
        field!(num_syncobj_out);
        let mut src = probes.join("\n");
        src.push('\n');
        src
    }

    /// Build the C probe source that asserts the `lg1xx_rs_bo_info` layout
    /// against the Rust [`BoInfo`]: the struct size and alignment, every field
    /// offset and every field type, as `_Static_assert` lines the host C
    /// compiler checks. Each line is one probe, joined with newlines.
    fn bo_info_probe_source() -> String {
        let mut probes: Vec<String> = vec![
            String::from("#include \"lg1xx_rs.h\""),
            String::from("#include <stddef.h>"),
            format!(
                "_Static_assert(sizeof(struct lg1xx_rs_bo_info) == {}, \
                 \"sizeof lg1xx_rs_bo_info\");",
                size_of::<BoInfo>()
            ),
            format!(
                "_Static_assert(_Alignof(struct lg1xx_rs_bo_info) == {}, \
                 \"alignof lg1xx_rs_bo_info\");",
                align_of::<BoInfo>()
            ),
        ];
        let info = BoInfo::default();
        macro_rules! field {
            ($field:ident) => {{
                let name = stringify!($field);
                probes.extend(field_probe_lines(
                    "struct lg1xx_rs_bo_info",
                    name,
                    offset_of!(BoInfo, $field),
                    c_type_of(&info.$field),
                ));
            }};
        }
        field!(size);
        field!(alignment);
        field!(domains);
        field!(flags);
        let mut src = probes.join("\n");
        src.push('\n');
        src
    }

    /// The `lg1xx_rs_device_info` header struct matches the Rust [`DeviceInfo`]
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
            "the lg1xx_rs_device_info layout matches the Rust DeviceInfo"
        );
    }

    /// The `lg1xx_rs_submit_sync` header struct matches the Rust [`SubmitSyncC`]
    /// layout: size, alignment, every field offset and every field type, checked
    /// by compiling the header with the host C compiler against `_Static_assert`
    /// probes built from the Rust type.
    ///
    /// Negative control: changing a header field type fails the type assert, and
    /// swapping two [`SubmitSyncC`] fields fails the `offsetof` asserts, so a
    /// divergent edit on either side fails this test. A [`SubmitSyncC`] field type
    /// change fails the [`CType`] bound for a type with no C spelling, and fails
    /// the type assert for a type that maps to a different spelling than the
    /// header.
    #[test]
    fn the_capi_submit_sync_layout_matches_the_rust_submit_sync_c() {
        let _lock = lock_fds();
        let probe = std::env::temp_dir().join("lg1xx_capi_submit_sync_layout.c");
        std::fs::write(&probe, submit_sync_probe_source()).expect("write the layout probe");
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
            "the lg1xx_rs_submit_sync layout matches the Rust SubmitSyncC"
        );
    }

    /// The `lg1xx_rs_bo_info` header struct matches the Rust [`BoInfo`] layout:
    /// size, alignment, every field offset and every field type, checked by
    /// compiling the header with the host C compiler against `_Static_assert`
    /// probes built from the Rust type.
    ///
    /// Negative control: changing a header field type fails the type assert, and
    /// adding or dropping a header field fails the size assert, so a divergent
    /// edit on either side fails this test. Every [`BoInfo`] field is a `u64`,
    /// so swapping two fields does not move the offsets. A type change or a
    /// field count change is what fails. A [`BoInfo`] field type change fails
    /// the [`CType`] bound for a type with no C spelling, and fails the type
    /// assert for a type that maps to a different spelling than the header.
    #[test]
    fn the_capi_bo_info_layout_matches_the_rust_bo_info() {
        let _lock = lock_fds();
        let probe = std::env::temp_dir().join("lg1xx_capi_bo_info_layout.c");
        std::fs::write(&probe, bo_info_probe_source()).expect("write the layout probe");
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
            "the lg1xx_rs_bo_info layout matches the Rust BoInfo"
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
    /// derefs NULL and fails, and dropping it in the destroy reclaims a null Arc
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

    /// A BO wrapped from a GEM handle over `/dev/null` returns a non-NULL
    /// handle whose accessors read it back, the C `lg1xx_bo_from_handle` wrap
    /// (`lg1xx_winsys.c:970`): the C stores the handle (`:977`) and zeroes the
    /// size and the VA (`:978`, `:980`), which [`Bo::from_handle`] carries. The
    /// accessors mirror the C `lg1xx_bo_handle` (`:630`), `lg1xx_bo_size`
    /// (`:636`), `lg1xx_bo_winsys` (`:642`) and `lg1xx_bo_va` (`:809`). The
    /// winsys accessor returns the device the BO lives on, the C `bo->ws` read,
    /// and it equals the device handle the BO was wrapped over, with the device
    /// count unchanged.
    ///
    /// Negative control: returning `null_mut()` from the from-handle entry fails
    /// the non-NULL assert, `Bo::from_handle` storing a wrong handle fails the
    /// handle assert, and dropping the decrement in `borrowed_device_handle`
    /// fails the count assert. The last-submit-fence call hands the borrowed
    /// handle to `arc_clone`, the use Miri would check.
    #[test]
    fn bo_from_handle_returns_a_handle_and_the_accessors_read_the_bo() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the from-handle wrap stores the
        // GEM handle without an ioctl, returning a BO handle.
        let bo = unsafe { lg1xx_rs_bo_from_handle(dev, 0x1234) };
        assert!(!bo.is_null(), "the from-handle wrap succeeds");
        // SAFETY: bo is the non-NULL handle the wrap returned.
        let handle = unsafe { lg1xx_rs_bo_handle(bo) };
        assert_eq!(handle, 0x1234, "the handle accessor reads the GEM handle");
        // SAFETY: bo is the non-NULL handle the wrap returned.
        let size = unsafe { lg1xx_rs_bo_size(bo) };
        assert_eq!(size, 0, "the from-handle BO carries a zero size");
        // SAFETY: bo is the non-NULL handle the wrap returned.
        let va = unsafe { lg1xx_rs_bo_va(bo) };
        assert_eq!(va, 0, "the from-handle BO carries a zero VA");
        // SAFETY: bo is the non-NULL handle the wrap returned, so the deref is
        // valid.
        let strong_count_before = Arc::strong_count(unsafe { (*bo).winsys() });
        // SAFETY: bo is the non-NULL handle the wrap returned, the winsys
        // accessor borrows the device the BO lives on.
        let winsys = unsafe { lg1xx_rs_bo_winsys(bo) };
        assert_eq!(
            winsys.cast_mut(),
            dev,
            "the winsys accessor reads the device handle"
        );
        // SAFETY: winsys is a borrowed device handle and the BO it came from
        // is alive, the driver's lg1xx_winsys_last_submit_fence(
        // lg1xx_bo_winsys(bo)) pairing.
        let fence = unsafe { lg1xx_rs_device_last_submit_fence(winsys) };
        assert!(fence.is_null(), "no submit ran on the device");
        // SAFETY: bo is the non-NULL handle the wrap returned, so the deref is
        // valid.
        let strong_count_after = Arc::strong_count(unsafe { (*bo).winsys() });
        assert_eq!(
            strong_count_after, strong_count_before,
            "the borrowed handle leaves the device count unchanged"
        );
        // SAFETY: bo is the non-NULL handle the wrap returned, release it.
        unsafe { lg1xx_rs_bo_destroy(bo) };
        // SAFETY: dev is the non-NULL handle the create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A BO created over `/dev/null` returns NULL, the C `lg1xx_bo_create`
    /// `GEM_CREATE` ioctl failure path (`lg1xx_winsys.c:575` to `:579`): the C
    /// fires the GEM create ioctl over `ws->fd` (`:575`), prints the diagnostic
    /// on failure (`:577`) and returns NULL (`:579`). `/dev/null` serves no
    /// gsgpu ioctl, so the create fails and the entry returns NULL. The C
    /// `fprintf` diagnostic is printed by [`Bo::create`] through the log sink.
    ///
    /// Negative control: returning a non-NULL handle from the `Err` arm of the
    /// create fails the null assert.
    #[test]
    fn bo_create_over_dev_null_returns_null() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the GEM create ioctl over
        // /dev/null fails, so the entry returns NULL like the C.
        let bo = unsafe { lg1xx_rs_bo_create(dev, 4096, 0, 0, 0) };
        assert!(
            bo.is_null(),
            "the GEM create over /dev/null fails and returns NULL"
        );
        // SAFETY: dev is the non-NULL handle, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A BO reference move stores the src into the slot and releases the old,
    /// the C `lg1xx_bo_reference` (`lg1xx_winsys.c:613`): the C increments the
    /// src refcnt (`:621`), stores it into the slot (`:623`) and destroys the
    /// old (`:626`). The port clones the src Arc for the slot, the refcount
    /// increment, and moves it in through [`lg1xx_bo_reference`], which drops
    /// the old. After the move the slot holds the src, so the slot pointer
    /// equals the src handle.
    ///
    /// Negative control: storing the old instead of the src in the slot fails
    /// the equal assert.
    #[test]
    fn bo_reference_stores_the_src_into_the_slot() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the wrap returns a BO handle.
        let a = unsafe { lg1xx_rs_bo_from_handle(dev, 0x1111) };
        // SAFETY: dev is the non-NULL handle, the wrap returns a BO handle.
        let b = unsafe { lg1xx_rs_bo_from_handle(dev, 0x2222) };
        assert!(
            !a.is_null() && !b.is_null(),
            "the from-handle wraps succeed"
        );
        let mut slot: *mut Bo = a;
        // SAFETY: a and b are the non-NULL handles, the slot starts at a, the
        // reference move stores b into the slot and releases a.
        unsafe { lg1xx_rs_bo_reference(&raw mut slot, b) };
        assert_eq!(slot, b, "the reference move stores the src into the slot");
        // SAFETY: slot is the non-NULL handle over the BO, release it.
        unsafe { lg1xx_rs_bo_destroy(slot) };
        // SAFETY: b is the non-NULL handle over the same BO, release it.
        unsafe { lg1xx_rs_bo_destroy(b) };
        // SAFETY: dev is the non-NULL handle the create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A NULL src moves NULL into the slot and drops the old, and a NULL slot
    /// takes a non-NULL src, the C `lg1xx_bo_reference` NULL arms
    /// (`lg1xx_winsys.c:613`): the C skips the refcnt increment on a NULL src
    /// (`:620`), stores NULL into the slot (`:623`) and destroys the old
    /// (`:625` to `:626`), and stores a non-NULL src into a NULL slot with no
    /// old destroy. The port mirrors both arms through the `Option` guards of
    /// the reference entry.
    ///
    /// Negative control: dropping the `src.is_null()` guard clones a null Arc,
    /// which derefs NULL and fails, and dropping the `old_ptr.is_null()` guard
    /// reclaims a null old Arc and fails the second.
    #[test]
    fn bo_reference_null_arms_match_the_c() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the wrap returns a BO handle.
        let a = unsafe { lg1xx_rs_bo_from_handle(dev, 0x1111) };
        // SAFETY: dev is the non-NULL handle, the wrap returns a BO handle.
        let b = unsafe { lg1xx_rs_bo_from_handle(dev, 0x2222) };
        assert!(
            !a.is_null() && !b.is_null(),
            "the from-handle wraps succeed"
        );
        let mut slot: *mut Bo = a;
        // SAFETY: a is the non-NULL handle over the BO, src is NULL, the move
        // stores NULL into the slot and drops the old.
        unsafe { lg1xx_rs_bo_reference(&raw mut slot, ptr::null_mut()) };
        assert!(slot.is_null(), "a NULL src moves NULL into the slot");
        let mut empty: *mut Bo = ptr::null_mut();
        // SAFETY: the slot is NULL, src is the non-NULL handle over the BO, the
        // move stores the src into the slot with no old destroy.
        unsafe { lg1xx_rs_bo_reference(&raw mut empty, b) };
        assert_eq!(empty, b, "a NULL slot takes the non-NULL src");
        // SAFETY: empty is the non-NULL handle over the BO clone, release it.
        unsafe { lg1xx_rs_bo_destroy(empty) };
        // SAFETY: b is the non-NULL handle over the same BO, release it.
        unsafe { lg1xx_rs_bo_destroy(b) };
        // SAFETY: dev is the non-NULL handle the create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A NULL BO handle reads the VA as 0 and destroys as a no-op, the C
    /// `lg1xx_bo_va` NULL arm (`return bo ? bo->va : 0`, `lg1xx_winsys.c:811`)
    /// and the `lg1xx_bo_destroy` NULL guard (`if (!bo) return`, `:591`).
    ///
    /// Negative control: dropping the `is_null()` guard in the VA accessor
    /// derefs NULL and fails, and dropping it in the destroy reclaims a null Arc
    /// and fails.
    #[test]
    fn null_bo_reads_va_as_zero_and_destroys_as_a_no_op() {
        // SAFETY: NULL is a valid handle argument, the VA accessor returns 0.
        let va = unsafe { lg1xx_rs_bo_va(ptr::null()) };
        assert_eq!(va, 0, "a NULL handle reads the VA as 0");
        // SAFETY: NULL is a valid handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_bo_destroy(ptr::null_mut()) };
    }

    /// A NULL BO handle returns the C error value from each entry:
    /// `lg1xx_bo_map_fresh` `MAP_FAILED` (`lg1xx_winsys.c:705` to `:706`),
    /// `lg1xx_bo_set_metadata_full` `-EINVAL` (`:856` to `:857`),
    /// `lg1xx_bo_set_metadata` `-EINVAL` (the C delegates to the full setter at
    /// `:887`, NULL safe through its guard at `:856`), `lg1xx_bo_export_fd` -1
    /// (`:896` to `:897`), `lg1xx_bo_query_info` `-EINVAL` (`:996` to `:997`) and
    /// `lg1xx_bo_get_tiling` `-EINVAL` (`:1021` to `:1022`). The port mirrors
    /// each guard, the owned `Arc<Device>` carrying the `!bo->ws` arm and the
    /// Rust methods checking the zero handle.
    ///
    /// Negative control: dropping an `is_null()` guard derefs NULL and the
    /// entry faults, so the test fails with the guard reverted.
    #[test]
    fn null_bo_guarded_entries_return_the_c_error_values() {
        // SAFETY: NULL is a valid handle argument, the fresh map returns
        // MAP_FAILED.
        let map = unsafe { lg1xx_rs_bo_map_fresh(ptr::null()) };
        assert_eq!(map, map_failed(), "a NULL handle maps fresh as MAP_FAILED");
        // SAFETY: NULL is a valid handle argument, the full metadata set
        // returns -EINVAL.
        let meta = unsafe { lg1xx_rs_bo_set_metadata_full(ptr::null(), 0, 0, 0, ptr::null()) };
        assert_eq!(
            meta,
            -Errno::INVAL.raw_os_error(),
            "a NULL handle sets the full metadata as -EINVAL"
        );
        // SAFETY: NULL is a valid handle argument, the tiling metadata set
        // returns -EINVAL.
        let meta_alias = unsafe { lg1xx_rs_bo_set_metadata(ptr::null(), 0) };
        assert_eq!(
            meta_alias,
            -Errno::INVAL.raw_os_error(),
            "a NULL handle sets the tiling metadata as -EINVAL"
        );
        let mut info = BoInfo::default();
        // SAFETY: NULL is a valid handle argument, the creation info query
        // returns -EINVAL.
        let info_rc = unsafe { lg1xx_rs_bo_query_info(ptr::null(), &raw mut info) };
        assert_eq!(
            info_rc,
            -Errno::INVAL.raw_os_error(),
            "a NULL handle queries the creation info as -EINVAL"
        );
        let mut tiling = 0u64;
        // SAFETY: NULL is a valid handle argument, the tiling read returns
        // -EINVAL.
        let tiling_rc = unsafe { lg1xx_rs_bo_get_tiling(ptr::null(), &raw mut tiling) };
        assert_eq!(
            tiling_rc,
            -Errno::INVAL.raw_os_error(),
            "a NULL handle reads the tiling as -EINVAL"
        );
        // SAFETY: NULL is a valid handle argument, the prime export returns -1.
        let fd = unsafe { lg1xx_rs_bo_export_fd(ptr::null()) };
        assert_eq!(fd, -1, "a NULL handle exports as -1");
    }

    /// Over `/dev/null` the gsgpu ioctls are rejected, so the BO entries return
    /// the C error values: `lg1xx_bo_map` `MAP_FAILED` (`lg1xx_winsys.c:695`),
    /// `lg1xx_bo_va_map` 0 (`:754`), `lg1xx_bo_wait_idle` `-errno` (`:830`),
    /// `lg1xx_bo_export_fd` -1 (`:908`) and `lg1xx_bo_query_info` `-errno`
    /// (`:1005`). The from-handle BO carries a non-zero handle, so the entries
    /// fire the ioctls and the null device rejects them with `ENOTTY`. The C
    /// `fprintf` diagnostics are printed through the log sink.
    ///
    /// Negative control: returning a different value from any entry, such as a
    /// null handle from the map or the mapped VA from the va map, fails the
    /// assert.
    #[test]
    fn bo_ioctls_over_dev_null_return_the_c_error_values() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the from-handle wrap stores the
        // GEM handle without an ioctl, returning a BO handle.
        let bo = unsafe { lg1xx_rs_bo_from_handle(dev, 0x1234) };
        assert!(!bo.is_null(), "the from-handle wrap succeeds");
        // SAFETY: bo is the non-NULL handle, the GEM_MMAP ioctl over /dev/null
        // fails, so the map returns MAP_FAILED like the C.
        let map = unsafe { lg1xx_rs_bo_map(bo) };
        assert_eq!(
            map,
            map_failed(),
            "the map over /dev/null returns MAP_FAILED"
        );
        // SAFETY: bo is the non-NULL handle, the GEM_VA ioctl over /dev/null
        // fails, so the va map returns 0 like the C.
        let va = unsafe { lg1xx_rs_bo_va_map(bo, 0x1000_0000, 0, 4096, 0) };
        assert_eq!(va, 0, "the va map over /dev/null returns 0");
        // SAFETY: bo is the non-NULL handle, the GEM_WAIT_IDLE ioctl over
        // /dev/null fails, so the wait returns -errno like the C.
        let idle = unsafe { lg1xx_rs_bo_wait_idle(bo, 0) };
        assert_eq!(
            idle,
            -Errno::NOTTY.raw_os_error(),
            "the wait idle over /dev/null returns -errno"
        );
        // SAFETY: bo is the non-NULL handle, the PRIME_HANDLE_TO_FD ioctl over
        // /dev/null fails, so the export returns -1 like the C.
        let exported = unsafe { lg1xx_rs_bo_export_fd(bo) };
        assert_eq!(exported, -1, "the export over /dev/null returns -1");
        let mut info = BoInfo::default();
        // SAFETY: bo is the non-NULL handle, the GEM_OP ioctl over /dev/null
        // fails, so the query returns -errno like the C.
        let info_rc = unsafe { lg1xx_rs_bo_query_info(bo, &raw mut info) };
        assert_eq!(
            info_rc,
            -Errno::NOTTY.raw_os_error(),
            "the query over /dev/null returns -errno"
        );
        // SAFETY: bo is the non-NULL handle over the BO, release it.
        unsafe { lg1xx_rs_bo_destroy(bo) };
        // SAFETY: dev is the non-NULL handle the create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// The metadata size bound pins the uapi `GemMetadataData.data` array size:
    /// the capi guard rejects a `size_metadata` past `METADATA_DATA_MAX_BYTES`,
    /// and the bound is the uapi `[u32; 64]` data array, 256 bytes.
    ///
    /// Negative control: changing `METADATA_DATA_MAX_BYTES` to a value other
    /// than the uapi array byte size fails this test, and a change to the uapi
    /// array length fails it too, so a divergent edit on either side fails the
    /// test.
    #[test]
    fn the_metadata_bound_pins_the_uapi_data_array() {
        let data_bytes = size_of_val(&lg1xx_uapi::GemMetadataData::default().data);
        assert_eq!(
            data_bytes,
            usize::try_from(METADATA_DATA_MAX_BYTES).expect("the bound fits a usize"),
            "the metadata bound pins the uapi GemMetadataData.data array size"
        );
    }

    /// A context over `/dev/null` returns NULL, the C `lg1xx_ctx_create` CTX
    /// alloc failure path (`lg1xx_winsys.c:1096` to `:1100`): the C fires the
    /// `CTX(ALLOC_CTX)` ioctl over `ws->fd` (`:1096`), prints the diagnostic on
    /// failure (`:1098`) and returns NULL (`:1100`). `/dev/null` serves no
    /// gsgpu ioctl, so the alloc fails and the entry returns NULL. The C
    /// `fprintf` diagnostic is printed by [`Ctx::create`] through the log sink.
    ///
    /// Negative control: returning a non-NULL handle from the `Err` arm of the
    /// create fails the null assert.
    #[test]
    fn ctx_create_over_dev_null_returns_null() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the device create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the CTX alloc ioctl over
        // /dev/null fails, so the entry returns NULL like the C.
        let ctx = unsafe { lg1xx_rs_ctx_create(dev, false) };
        assert!(ctx.is_null(), "the ctx create over /dev/null returns NULL");
        // SAFETY: dev is the non-NULL handle the device create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A NULL context handle destroys as a no-op, registers as a no-op and
    /// creates as 0, the C `lg1xx_ctx_destroy` NULL guard (`if (!ctx) return`,
    /// `lg1xx_winsys.c:1166`), the `lg1xx_ctx_bo_list_add` NULL guard (`if
    /// (!ctx || !bo) return`, `:1224`) and the `lg1xx_ctx_bo_list_create` NULL
    /// guard (`if (!ctx) return 0`, `:1321`). The bo-list add exercises both
    /// arms, a NULL ctx with a non-NULL BO through the ctx arm and a non-NULL
    /// Ctx placeholder with a NULL BO through the bo arm, the guard returning
    /// before any ctx deref so the placeholder is a valid argument.
    ///
    /// Negative control: dropping the `is_null()` guard in the destroy reclaims
    /// a null Arc and fails, dropping the ctx half of the bo-list add guard
    /// derefs NULL and fails, dropping the bo half derefs the NULL BO in the
    /// `arc_clone` and fails, and dropping the guard in the bo-list create
    /// derefs NULL and fails.
    #[test]
    fn null_ctx_guards_match_the_c() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the device create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, the from-handle wrap returns a
        // BO handle without an ioctl.
        let bo = unsafe { lg1xx_rs_bo_from_handle(dev, 0x1234) };
        assert!(!bo.is_null(), "the from-handle wrap succeeds");
        // SAFETY: NULL is a valid context handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_ctx_destroy(ptr::null_mut()) };
        // SAFETY: NULL is a valid ctx handle and bo is the non-NULL BO handle,
        // the add is a no-op through the ctx arm.
        unsafe { lg1xx_rs_ctx_bo_list_add(ptr::null_mut(), bo) };
        let mut ctx_slot = std::mem::MaybeUninit::<Ctx>::uninit();
        // SAFETY: ctx_slot is a non-NULL Ctx placeholder and bo is NULL, the
        // guard returns through the bo arm before any ctx deref, so the add is
        // a no-op.
        unsafe { lg1xx_rs_ctx_bo_list_add(ctx_slot.as_mut_ptr(), ptr::null_mut()) };
        // SAFETY: NULL is a valid ctx handle, the create returns 0.
        let handle = unsafe { lg1xx_rs_ctx_bo_list_create(ptr::null_mut()) };
        assert_eq!(handle, 0, "the NULL ctx creates as 0");
        // SAFETY: bo is the non-NULL handle over the BO, release it.
        unsafe { lg1xx_rs_bo_destroy(bo) };
        // SAFETY: dev is the non-NULL handle the device create returned, release it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A NULL fence handle destroys as a no-op, sets as a no-op, waits as true
    /// and reads the seq as 0, and a reference with a NULL slot and a NULL src
    /// fires the `old == src` early return, the C `lg1xx_fence_destroy` NULL
    /// guard (`if (!fence) return`, `lg1xx_winsys.c:1408`), the
    /// `lg1xx_fence_set_ip_type` NULL guard (`if (fence)`, `:1401`), the
    /// `lg1xx_fence_wait` NULL guard (`!fence || fence->seq == 0`, `:1443`), the
    /// `lg1xx_fence_get_seq` NULL arm (`fence ? fence->seq : 0`, `:1478`) and
    /// the C `lg1xx_fence_reference` `old == src` early return (`:1423`). The
    /// early return is unobservable through the capi surface, a NULL slot and a
    /// NULL src leave the slot NULL whether it fires or the fall-through runs,
    /// so the arm is weak and pins only that the path does not corrupt the slot,
    /// the same weak note the winsys self-assign test carries (`fence.rs:648`),
    /// and the `src.is_null()` arm needs a non-NULL old, a `Ctx`, so the capi
    /// cannot reach it here and the winsys test covers it (`fence.rs:640`). The
    /// fence create, the reference move and the three operations on a live fence
    /// need a `Ctx`, which no `/dev/null` device can build through the capi, so
    /// they join the section 6.4 parity harness as a watch item.
    ///
    /// Negative control: dropping the `is_null()` guard in the destroy reclaims
    /// a null Arc and fails, dropping it in the set-ip-type reclaims a null Arc
    /// and fails, dropping it in the wait derefs NULL and fails, and dropping it
    /// in the get-seq derefs NULL and fails.
    #[test]
    fn null_fence_guards_match_the_c() {
        // SAFETY: NULL is a valid fence handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_fence_destroy(ptr::null_mut()) };
        // SAFETY: NULL is a valid fence handle argument, the set is a no-op.
        unsafe { lg1xx_rs_fence_set_ip_type(ptr::null_mut(), 2) };
        // SAFETY: NULL is a valid fence handle argument, the wait returns true.
        assert!(unsafe { lg1xx_rs_fence_wait(ptr::null(), 0) });
        // SAFETY: NULL is a valid fence handle argument, the get-seq returns 0.
        assert_eq!(unsafe { lg1xx_rs_fence_get_seq(ptr::null()) }, 0);
        let mut slot: *mut Fence = ptr::null_mut();
        // SAFETY: the slot is NULL and src is NULL, the pointer equality early
        // return fires and the slot stays NULL.
        unsafe { lg1xx_rs_fence_reference(&raw mut slot, ptr::null_mut()) };
        assert!(slot.is_null(), "the NULL src leaves the slot NULL");
    }

    /// A NULL device handle makes the sync-object device surface return its C
    /// NULL-arm value: the last-submit fence as NULL, the signalled sync-file and
    /// the three syncobj calls as -1 and the syncobj destroy as a no-op. The
    /// `!ws` guard fires the NULL arm in each, `if (!ws)` at
    /// `lg1xx_winsys_last_submit_fence` (`lg1xx_winsys.c:1373`),
    /// `lg1xx_winsys_export_signalled_sync_file` (`:1498`) and
    /// `lg1xx_syncobj_create` (`:1564`), and `!ws` as the first disjunct of the
    /// `if (!ws || !handle)`, `if (!ws || sync_file_fd < 0)` and
    /// `if (!ws || !handle)` guards at `lg1xx_syncobj_destroy` (`:1582`),
    /// `lg1xx_syncobj_import_sync_file` (`:1595`) and
    /// `lg1xx_syncobj_export_sync_file` (`:1616`).
    ///
    /// Negative control: dropping the `is_null()` guard in any of the six derefs
    /// NULL and fails, the last-submit fence reclaiming a null Arc and the rest
    /// derefing the null device.
    #[test]
    fn null_device_syncobj_guards_match_the_c() {
        // SAFETY: NULL is a valid device handle argument, the last-submit fence
        // returns NULL.
        let fence = unsafe { lg1xx_rs_device_last_submit_fence(ptr::null()) };
        assert!(
            fence.is_null(),
            "a NULL device returns a NULL last-submit fence"
        );
        // SAFETY: NULL is a valid device handle argument, the signalled sync-file
        // export returns -1.
        let sync_file = unsafe { lg1xx_rs_device_export_signalled_sync_file(ptr::null()) };
        assert_eq!(
            sync_file, -1,
            "a NULL device exports the signalled sync-file as -1"
        );
        // SAFETY: NULL is a valid device handle argument, the syncobj create
        // returns -1.
        let handle = unsafe { lg1xx_rs_device_syncobj_create(ptr::null(), 0) };
        assert_eq!(handle, -1, "a NULL device creates a syncobj as -1");
        // SAFETY: NULL is a valid device handle argument, the syncobj destroy is
        // a no-op.
        unsafe { lg1xx_rs_device_syncobj_destroy(ptr::null(), 5) };
        // SAFETY: NULL is a valid device handle argument, the import returns -1.
        let imported = unsafe { lg1xx_rs_device_syncobj_import_sync_file(ptr::null(), 0) };
        assert_eq!(imported, -1, "a NULL device imports a sync-file as -1");
        // SAFETY: NULL is a valid device handle argument, the export returns -1.
        let exported = unsafe { lg1xx_rs_device_syncobj_export_sync_file(ptr::null(), 5) };
        assert_eq!(exported, -1, "a NULL device exports a syncobj as -1");
    }

    /// A device over `/dev/null` runs the sync-object device surface: the
    /// last-submit fence returns NULL with no submit recorded, the `seq == 0` arm
    /// of `lg1xx_winsys_last_submit_fence` (`lg1xx_winsys.c:1382`), and the
    /// signalled sync-file and the three syncobj calls return -1 because
    /// `/dev/null` serves no DRM ioctl, so `SYNCOBJ_CREATE` fails. The syncobj
    /// destroy is a no-op over the failed ioctl, the C dropping the result
    /// (`:1586`).
    ///
    /// Negative control: dropping the `seq == 0` guard in
    /// `Device::last_submit_fence` (`device.rs:270`) builds a fence over seq 0 and
    /// returns non-NULL, failing the null assert. The -1 returns pin the ioctl
    /// failure path, a success return failing the equal asserts.
    #[test]
    fn device_syncobj_surface_over_dev_null() {
        let _lock = lock_fds();
        let file = std::fs::File::open("/dev/null").expect("open /dev/null");
        let fd = file.as_raw_fd();
        // SAFETY: fd is a valid open descriptor, the create dups it and seeds
        // the VA manager, returning a handle or NULL.
        let dev = unsafe { lg1xx_rs_device_new(fd) };
        assert!(!dev.is_null(), "the create over /dev/null succeeds");
        // SAFETY: dev is the non-NULL handle, no submit recorded so the seq == 0
        // arm returns NULL.
        let fence = unsafe { lg1xx_rs_device_last_submit_fence(dev) };
        assert!(
            fence.is_null(),
            "the last-submit fence is NULL with no submit recorded"
        );
        // SAFETY: dev is the non-NULL handle, SYNCOBJ_CREATE over /dev/null
        // fails, so the signalled sync-file export returns -1.
        let sync_file = unsafe { lg1xx_rs_device_export_signalled_sync_file(dev) };
        assert_eq!(
            sync_file, -1,
            "the signalled sync-file export fails over /dev/null"
        );
        // SAFETY: dev is the non-NULL handle, the SYNCOBJ_CREATE ioctl fails.
        let handle = unsafe { lg1xx_rs_device_syncobj_create(dev, 0) };
        assert_eq!(handle, -1, "the syncobj create fails over /dev/null");
        // SAFETY: dev is the non-NULL handle, the SYNCOBJ_DESTROY ioctl fails and
        // the result is dropped, so this is a no-op.
        unsafe { lg1xx_rs_device_syncobj_destroy(dev, 5) };
        // SAFETY: dev is the non-NULL handle, the SYNCOBJ_FD_TO_HANDLE ioctl
        // fails, and fd is a valid descriptor the ioctl reads without consuming.
        let imported = unsafe { lg1xx_rs_device_syncobj_import_sync_file(dev, fd) };
        assert_eq!(imported, -1, "the sync-file import fails over /dev/null");
        // SAFETY: dev is the non-NULL handle, the SYNCOBJ_HANDLE_TO_FD ioctl fails.
        let exported = unsafe { lg1xx_rs_device_syncobj_export_sync_file(dev, 5) };
        assert_eq!(exported, -1, "the sync-file export fails over /dev/null");
        // SAFETY: dev is the non-NULL handle the create returned, reclaim it.
        unsafe { lg1xx_rs_device_destroy(dev) };
    }

    /// A NULL fence handle makes the three fence exports return -1, the C `!fence`
    /// arms of `lg1xx_fence_export_sync_file` (`lg1xx_winsys.c:1524`),
    /// `lg1xx_fence_export_syncobj` (`:1638`) and `lg1xx_fence_export_syncobj_fd`
    /// (`:1670`). The C also guards `!fence->ws`, carried by the owned
    /// `Arc<Device>` the fence holds. The live exports need a `Ctx` to build a
    /// fence, which no `/dev/null` device can build through the capi, so they join
    /// the section 6.4 parity harness as a watch item.
    ///
    /// Negative control: dropping the `is_null()` guard in any of the three
    /// derefs NULL and fails.
    #[test]
    fn null_fence_export_guards_match_the_c() {
        // SAFETY: NULL is a valid fence handle argument, the sync-file export
        // returns -1.
        let sync_file = unsafe { lg1xx_rs_fence_export_sync_file(ptr::null()) };
        assert_eq!(sync_file, -1, "a NULL fence exports the sync-file as -1");
        // SAFETY: NULL is a valid fence handle argument, the syncobj export
        // returns -1.
        let syncobj = unsafe { lg1xx_rs_fence_export_syncobj(ptr::null()) };
        assert_eq!(syncobj, -1, "a NULL fence exports the syncobj as -1");
        // SAFETY: NULL is a valid fence handle argument, the syncobj-fd export
        // returns -1.
        let syncobj_fd = unsafe { lg1xx_rs_fence_export_syncobj_fd(ptr::null()) };
        assert_eq!(syncobj_fd, -1, "a NULL fence exports the syncobj fd as -1");
    }

    /// A NULL command-stream handle makes the eight CS functions return their C
    /// NULL-arm value: the destroy and the three setters are no-ops, the
    /// add-dword returns false, the flush returns 0 and the used-dw and
    /// read-fence return 0. The `!cs` guard fires the NULL arm in each,
    /// `if (!cs)` at `lg1xx_cs_destroy` (`lg1xx_winsys.c:1786`) and
    /// `lg1xx_cs_set_ip_type` (`:1820`), `!cs` as the first disjunct of the
    /// `!cs || ib_dw >= LG1XX_IB_SIZE / 4` guard at `lg1xx_cs_add_dword`
    /// (`:1800`), `if (cs)` at `lg1xx_cs_set_fence_offset` (`:1841`) and
    /// `lg1xx_cs_set_ib_flags` (`:1848`), `cs ? cs->ib_dw : 0` at
    /// `lg1xx_cs_used_dw` (`:1855`), `!cs` as the first disjunct of the
    /// `!cs || !cs->ctx || !cs->ctx->fence_bo` guard at `lg1xx_cs_read_fence`
    /// (`:1863`) and `if (!cs)` at `lg1xx_cs_flush` (`:2007`). The create and
    /// the add-bo carry no C NULL guard and the port derefs both handles, the
    /// create needs a live device and ctx and the add-bo a live cs and bo, and
    /// the live CS operations need a `Ctx`, which no `/dev/null` device can
    /// build through the capi, so they join the section 6.4 parity harness as a
    /// watch item.
    ///
    /// Negative control: dropping the `is_null()` guard in the destroy reclaims
    /// a null Box and fails, dropping it in the add-dword, the flush, the
    /// used-dw or the read-fence derefs NULL and fails, and dropping it in the
    /// three setters derefs NULL and fails.
    #[test]
    fn null_cs_guards_match_the_c() {
        // SAFETY: NULL is a valid cs handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_cs_destroy(ptr::null_mut()) };
        // SAFETY: NULL is a valid cs handle argument, the add-dword returns
        // false.
        assert!(!unsafe { lg1xx_rs_cs_add_dword(ptr::null_mut(), 0x1) });
        // SAFETY: NULL is a valid cs handle argument, the set-ip-type is a
        // no-op.
        unsafe { lg1xx_rs_cs_set_ip_type(ptr::null_mut(), 2) };
        // SAFETY: NULL is a valid cs handle argument, the set-fence-offset is
        // a no-op.
        unsafe { lg1xx_rs_cs_set_fence_offset(ptr::null_mut(), 16) };
        // SAFETY: NULL is a valid cs handle argument, the set-ib-flags is a
        // no-op.
        unsafe { lg1xx_rs_cs_set_ib_flags(ptr::null_mut(), 0x55) };
        // SAFETY: NULL is a valid cs handle argument, the flush returns 0.
        assert_eq!(unsafe { lg1xx_rs_cs_flush(ptr::null_mut()) }, 0);
        // SAFETY: NULL is a valid cs handle argument, the used-dw returns 0.
        assert_eq!(unsafe { lg1xx_rs_cs_used_dw(ptr::null()) }, 0);
        // SAFETY: NULL is a valid cs handle argument, the read-fence returns 0.
        assert_eq!(unsafe { lg1xx_rs_cs_read_fence(ptr::null()) }, 0);
    }

    /// A NULL submit handle makes the three submit functions with a C in-function
    /// NULL guard return their C NULL-arm value: the destroy is a no-op and the
    /// read-fence and last-seq return 0. The `!submit` guard fires the NULL arm
    /// in the read-fence and last-seq, `!submit || !submit->ctx ||
    /// !submit->ctx->fence_bo` at `lg1xx_submit_read_fence` (`lg1xx_winsys.c:2098`)
    /// and `submit ? submit->last_seq : 0` at `lg1xx_submit_last_seq` (`:2112`).
    /// The destroy has no C in-function guard, the C `FREE(submit)` (`:2045`)
    /// is `os_free` (`util/u_memory.h:50`), the stdc `os_free` being `free`
    /// (`util/os_memory_stdc.h:43`), and `free(NULL)` is a no-op, so the port
    /// guards NULL to keep the null arm a no-op too, because the Rust `Submit`
    /// holds an `Arc<Ctx>` and `Box::from_raw(NULL)` drop would null-dereference
    /// the Arc. The create, the gfx, the gfx-sync and the xdma carry no C NULL
    /// guard, the port derefs the ctx for the create and the submit for the three
    /// ring submits, the create needs a live ctx and the live submit operations
    /// need a `Ctx`, which no `/dev/null` device can build
    /// through the capi, so they join the section 6.4 parity harness as a watch
    /// item.
    ///
    /// Negative control: dropping the `is_null()` guard in the destroy reclaims a
    /// null Box and null-dereferences the Arc and fails, dropping it in the
    /// read-fence or the last-seq derefs NULL and fails.
    #[test]
    fn null_submit_guards_match_the_c() {
        // SAFETY: NULL is a valid submit handle argument, the destroy is a no-op.
        unsafe { lg1xx_rs_submit_destroy(ptr::null_mut()) };
        // SAFETY: NULL is a valid submit handle argument, the read-fence returns
        // 0.
        assert_eq!(unsafe { lg1xx_rs_submit_read_fence(ptr::null(), 0) }, 0);
        // SAFETY: NULL is a valid submit handle argument, the last-seq returns 0.
        assert_eq!(unsafe { lg1xx_rs_submit_last_seq(ptr::null()) }, 0);
    }

    /// The two submit helpers return empty at a zero count without reading their
    /// array, the documented edge no entry test reaches because the entries need
    /// a Ctx that no `/dev/null` device can build.
    ///
    /// Negative control: dropping the `borrow_sync` dangling special-case passes
    /// the null pointer to `from_raw_parts` at a zero count, violating its
    /// non-null precondition, and the test fails.
    #[test]
    fn the_submit_helpers_return_empty_at_a_zero_count() {
        // SAFETY: a zero count reads no array, so the null bos pointer is never
        // dereferenced.
        let bos = unsafe { clone_bo_array(ptr::null(), 0) };
        assert_eq!(bos.len(), 0);
        // SAFETY: a zero count yields an empty slice over a dangling non-null
        // pointer, the null input pointer is never passed to from_raw_parts.
        let sync = unsafe { borrow_sync(ptr::null(), 0) };
        assert_eq!(sync.len(), 0);
    }
}
