//! The buffer object.
//!
//! This module ports the C `struct lg1xx_bo` buffer layer
//! (`lg1xx_winsys.c:541`), the GEM buffer object that owns a GEM handle and
//! the device it was created on. It ports `lg1xx_bo_create` (`:551`),
//! `lg1xx_bo_from_handle` (`:970`), `lg1xx_bo_handle` (`:630`),
//! `lg1xx_bo_size` (`:636`), `lg1xx_bo_winsys` (`:642`), `lg1xx_bo_va`
//! (`:809`), `lg1xx_bo_query_info` (`:990`), `lg1xx_bo_map` (`:648`),
//! `lg1xx_bo_map_fresh` (`:699`), `lg1xx_bo_unmap` (`:724`),
//! `lg1xx_bo_va_map` (`:733`), `lg1xx_bo_va_unmap` (`:762`),
//! `lg1xx_bo_wait_idle` (`:815`), `lg1xx_bo_set_metadata_full` (`:849`),
//! `lg1xx_bo_set_metadata` (`:883`), `lg1xx_bo_export_fd` (`:891`),
//! `lg1xx_bo_import_fd` (`:915`), `lg1xx_bo_get_tiling` (`:1016`),
//! `lg1xx_bo_reference` (`:613`) and `lg1xx_bo_destroy` (`:587`).
//!
//! Unit 15c lands the buffer object core: the GEM create and the handle wrap,
//! the accessors and the creation-info query. Unit 15d lands the CPU mapping:
//! the `map` field as an owned `CpuMap` RAII mapping and `map`, `map_fresh`
//! and `unmap` over `GEM_MMAP` and `mmap`. Unit 15e lands the GPU VA mapping:
//! `va_map` and `va_unmap` over `GEM_VA`. Unit 15g lands the T-VA-FREE path in
//! `va_unmap`, returning the VA interval to the manager under `LG1XX_VA_FREE`.
//! Unit 15i lands the destroy: the `Drop` runs the C `bo_destroy` release path,
//! the va unmap, the munmap and the `GEM_CLOSE`, with the `Arc` replacing the
//! C `refcnt`. Unit 15p lands the wait-idle, the metadata, the prime
//! export/import and the reference listed above, the reference the `Arc` clone
//! and move, shared with the C `lg1xx_fence_reference` (`:1419`) in `fence.rs`.
//! The create-failure `fprintf` (`:577`),
//! the map diagnostics (`:689`, `:711`, `:718`), the va-map diagnostics (`:748`)
//! and the unmap-failure trace (`:786`) print through the log sink (unit 16f,
//! `RUST_PORT.md` 6.5).

use core::mem;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use lg1xx_uapi::{
    DRM_CLOEXEC, DRM_IOCTL_GEM_CLOSE, DRM_IOCTL_GSGPU_GEM_CREATE, DRM_IOCTL_GSGPU_GEM_METADATA,
    DRM_IOCTL_GSGPU_GEM_MMAP, DRM_IOCTL_GSGPU_GEM_OP, DRM_IOCTL_GSGPU_GEM_VA,
    DRM_IOCTL_GSGPU_GEM_WAIT_IDLE, DRM_IOCTL_PRIME_FD_TO_HANDLE, DRM_IOCTL_PRIME_HANDLE_TO_FD,
    GSGPU_GEM_METADATA_OP_GET_METADATA, GSGPU_GEM_METADATA_OP_SET_METADATA,
    GSGPU_GEM_OP_GET_GEM_CREATE_INFO, GSGPU_VA_OP_MAP, GSGPU_VA_OP_UNMAP, GSGPU_VM_PAGE_READABLE,
    GSGPU_VM_PAGE_WRITEABLE, GemClose, GemCreate, GemCreateIn, GemMetadata, GemMmap, GemOp, GemVa,
    GemWaitIdle, PrimeHandle,
};
use rustix::io::Errno;
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

use crate::device::{Device, env_knob_on};
use crate::fence::{now_ns, wait_deadline};
use crate::ioctl::lg1xx_ioctl;
use crate::wait_trace::{WAIT_IDLE_STAT, wait_trace, wait_trace_add};

/// Mirror of the C `struct lg1xx_bo_info` (`lg1xx_winsys.h:192`): the creation
/// info of a BO. `size` is the authoritative allocation size, the value
/// `lg1xx_bo_import_fd` backfills into `bo->size`.
#[repr(C)]
#[derive(Debug, Default, PartialEq)]
pub struct BoInfo {
    pub size: u64,
    pub alignment: u64,
    pub domains: u64,
    pub flags: u64,
}

/// An owned CPU mapping of a BO, `mmap`'d over the GEM and `munmap`'d on drop.
///
/// The RAII form of the C `void *map` field (`lg1xx_winsys.c:545`), which the C
/// releases with `munmap` in `lg1xx_bo_unmap` (`:727`) and `lg1xx_bo_destroy`
/// (`:602`). The `Drop` releases the mapping once, so a BO cannot leak it. The
/// `len` is captured at map time. The C `munmap`s with the live `bo->size`, which
/// the create and import fix (`:562`, `:942`), so the captured length equals the
/// C re-read and a size mutation after mapping would diverge.
#[derive(Debug)]
pub struct CpuMap {
    ptr: *mut u8,
    len: usize,
}

impl CpuMap {
    /// The mapped byte pointer, the C `void *` (`lg1xx_winsys.c:545`).
    #[must_use]
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr
    }
}

impl Drop for CpuMap {
    fn drop(&mut self) {
        // SAFETY: the kernel rounds the mmap length up to the page size, so
        // `ptr` is a live region of at least `len` bytes, and `munmap` releases
        // it once. The C ignores the `munmap` return at `lg1xx_winsys.c:727` and
        // `:602`, so the port ignores it too.
        unsafe {
            let _ = munmap(self.ptr.cast::<core::ffi::c_void>(), self.len);
        }
    }
}

// SAFETY: the C `bo->map` is a plain `void *` the driver shares across its
// threads, the `refcnt` the driver updates atomically at `lg1xx_winsys.c:595`
// and `:621` and the `__sync_synchronize` at `:1870` and `:2105` showing the
// cross-thread use, and the mmap region is a process-wide stable address. The C
// mutates the pointer through a shared pointer. The port mutates it through the
// `Mutex` under `&self`, which serialises every access and is at least as
// exclusive, so moving the pointer across threads is safe.
unsafe impl Send for CpuMap {}

/// The buffer object: owns a GEM handle and the device it was created on.
///
/// Subset mirror of the C `struct lg1xx_bo` (`lg1xx_winsys.c:541`) reduced to
/// the fields the ported slices cover. The `map` field, the CPU mapping, is an
/// owned `CpuMap` RAII mapping, the C `void *map` (`:545`) with its
/// `MAP_FAILED` sentinel. The `refcnt` (`:547`) is replaced by `Arc`.
#[derive(Debug)]
pub struct Bo {
    /// The device the BO lives on, shared so the BO reaches the fd. The C
    /// holds a `struct lg1xx_winsys *` (`lg1xx_winsys.c:542`), the `Arc` is the
    /// shared-ownership idiom for that pointer.
    device: Arc<Device>,
    /// The GEM handle (`lg1xx_winsys.c:543`).
    handle: u32,
    /// The allocation size in bytes (`lg1xx_winsys.c:544`).
    size: u64,
    /// The CPU mapping, an owned `CpuMap`, `None` when unmapped
    /// (`lg1xx_winsys.c:545`). The C uses a `void *` with the `MAP_FAILED`
    /// sentinel. `None` is the Rust form of that sentinel. The `Mutex` lets a
    /// caller holding the BO through an `Arc` map and read it through `&self`,
    /// matching the C `bo->map` shared across the driver threads.
    map: Mutex<Option<CpuMap>>,
    /// The GPU VA if mapped, 0 if not (`lg1xx_winsys.c:546`). Raw `u64`,
    /// joining the planned `GpuVa` newtype in `RUST_PORT.md` 5.2.
    va: u64,
}

/// Reads `LG1XX_MAP_RETRY` per call, matching the C `getenv` inside
/// `lg1xx_bo_map` (`lg1xx_winsys.c:668`), and returns the clamped count. The
/// `var_os` read hands the parse the encoded bytes, the isel.rs getenv-knob
/// pattern, so a non-UTF-8 value reaches the parse as bytes like the C `getenv`.
/// The parse is the single owner `lg1xx_knobs::retry_count`, the C S4 map-retry
/// self-check (`lg1xx_winsys.c:660`): default 3, `LG1XX_MAP_RETRY` overrides
/// the count clamped to at least 1 (`lg1xx_winsys.c:654`, `:668-672`).
fn map_retry_attempts() -> i32 {
    let raw = std::env::var_os("LG1XX_MAP_RETRY");
    lg1xx_knobs::retry_count(raw.as_deref().map(std::ffi::OsStr::as_encoded_bytes))
}

impl Bo {
    /// Mirror of the C `lg1xx_bo_create` (`lg1xx_winsys.c:551`): create a GEM
    /// buffer of the given size, alignment, domains and flags.
    ///
    /// The C defaults a zero alignment to 16 KiB (`:567-568`), matching the
    /// closed source and the GART page. The C returns NULL when the GEM create
    /// fails (`:576-579`), the port returns the `io::Error` from the ioctl.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the GEM create ioctl fails, matching the C NULL
    /// return from the create failure.
    pub fn create(
        device: Arc<Device>,
        size: u64,
        alignment: u64,
        domains: u64,
        flags: u64,
    ) -> std::io::Result<Arc<Bo>> {
        // The C defaults a zero alignment to 16 KiB at `lg1xx_winsys.c:567-568`.
        let alignment = if alignment == 0 { 16384 } else { alignment };

        // SAFETY: GemCreate is a union of zeroable integer fields, GemCreateIn
        // and GemCreateOut are all integers, so the zeroed value is valid,
        // matching the C `= {0}` at `lg1xx_winsys.c:555`.
        let mut create = unsafe { mem::zeroed::<GemCreate>() };
        create.r#in.bo_size = size;
        create.r#in.alignment = alignment;
        create.r#in.domains = domains;
        create.r#in.domain_flags = flags;

        // SAFETY: the request matches the gsgpu GEM create numbering and the
        // argument pointer is a live `GemCreate` the kernel reads and writes,
        // matching the `lg1xx_ioctl` contract. The C prints the `fprintf`
        // diagnostic (`lg1xx_winsys.c:577`) on the failure branch, so the port
        // prints it through the log sink before returning the error.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &device.fd,
                DRM_IOCTL_GSGPU_GEM_CREATE,
                core::ptr::from_mut(&mut create).cast::<core::ffi::c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: GEM_CREATE failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return Err(errno.into());
        }

        // SAFETY: the GEM create ioctl wrote the handle into the union's `out`
        // arm, so reading it is safe.
        let handle = unsafe { create.out.handle };

        Ok(Arc::new(Bo {
            device,
            handle,
            size,
            map: Mutex::new(None),
            va: 0,
        }))
    }

    /// Mirror of the C `lg1xx_bo_from_handle` (`lg1xx_winsys.c:970`): wrap an
    /// already-valid GEM handle as a BO without a GEM create. The C zeroes the
    /// struct (`:972`) and sets the map to `MAP_FAILED` (`:979`), so the port
    /// starts the size, the VA and the map at 0, 0 and `None`.
    #[must_use]
    pub fn from_handle(device: Arc<Device>, handle: u32) -> Arc<Bo> {
        Arc::new(Bo {
            device,
            handle,
            size: 0,
            map: Mutex::new(None),
            va: 0,
        })
    }

    /// Mirror of the C `lg1xx_bo_handle` (`lg1xx_winsys.c:630`).
    #[must_use]
    pub fn handle(&self) -> u32 {
        self.handle
    }

    /// Mirror of the C `lg1xx_bo_size` (`lg1xx_winsys.c:636`).
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Mirror of the C `lg1xx_bo_winsys` (`lg1xx_winsys.c:642`): the device the
    /// BO lives on.
    #[must_use]
    pub fn winsys(&self) -> &Arc<Device> {
        &self.device
    }

    /// Mirror of the C `lg1xx_bo_va` (`lg1xx_winsys.c:809`): the GPU VA if
    /// mapped, 0 if the BO is not VA-mapped. The C returns 0 for a `NULL` bo.
    /// A Rust `&self` cannot be `NULL`, so the NULL arm lives in the caller.
    #[must_use]
    pub fn va(&self) -> u64 {
        self.va
    }

    /// Mirror of the C `lg1xx_bo_query_info` (`lg1xx_winsys.c:990`): query the
    /// BO creation info through the `GEM_OP` ioctl with `GET_GEM_CREATE_INFO`.
    /// The kernel writes the create struct to the user pointer in `op.value`,
    /// so the port wraps that indirection (`lg1xx_winsys.c:1001`).
    ///
    /// # Errors
    ///
    /// Returns `Err` when the handle is zero, matching the C guard at
    /// `lg1xx_winsys.c:996-997`, or when the `GEM_OP` ioctl fails, matching
    /// the C negative errno return.
    #[expect(
        clippy::as_conversions,
        reason = "the kernel uapi GemOp stores the create pointer as u64"
    )]
    pub fn query_info(&self, info: &mut BoInfo) -> std::io::Result<()> {
        // The C returns -EINVAL before the ioctl when the handle is zero
        // (lg1xx_winsys.c:996-997). Its null bo, winsys and info arms are
        // carried by the reference and Arc types, so only the handle needs a
        // check.
        if self.handle == 0 {
            return Err(std::io::Error::from(Errno::INVAL));
        }

        let mut create = GemCreateIn::default();
        let mut op = GemOp {
            handle: self.handle,
            op: GSGPU_GEM_OP_GET_GEM_CREATE_INFO,
            value: core::ptr::from_mut(&mut create) as u64,
        };

        // SAFETY: the request matches the gsgpu GEM_OP numbering and the
        // argument pointer is a live `GemOp` the kernel reads, writing the
        // create struct through `op.value`, matching the `lg1xx_ioctl`
        // contract.
        unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_OP,
                core::ptr::from_mut(&mut op).cast::<core::ffi::c_void>(),
            )?;
        }

        info.size = create.bo_size;
        info.alignment = create.alignment;
        info.domains = create.domains;
        info.flags = create.domain_flags;
        Ok(())
    }

    /// Mirror of the C `lg1xx_bo_map` (`lg1xx_winsys.c:648`): map the BO into
    /// the CPU address space and cache the mapping, returning the byte view of
    /// the C `void *` return, which the C callers assign to the `uint32_t *`
    /// `ib_map` field (declared `lg1xx_winsys.c:1720`, assigned `:1769`).
    ///
    /// The `&self` signature and the `Mutex` cache let a caller holding the BO
    /// through an `Arc` map and read it, matching the C `bo->map` shared across
    /// the driver threads. The lock serialises the map so two threads cannot map
    /// the same BO twice, a safe tightening of the unlocked C race.
    ///
    /// A cached mapping is returned without a new ioctl, matching the C
    /// `if (bo->map != MAP_FAILED) return bo->map` (`:657`). The S4 map-retry
    /// self-check (`lg1xx_winsys.c:660`) bounds the retry (`:674`) to 3 attempts,
    /// `LG1XX_MAP_RETRY` overrides the count and clamps it to at least 1
    /// (`:668-672`), and a failed attempt backs off 1 ms (`:686`). A failed map
    /// is never cached, so the next call retries, matching the C (`:680-683`). The
    /// C gates each attempt on the ioctl return (`r == 0`, `:677`). `lg1xx_ioctl`
    /// returns `Ok` only for a non-negative kernel return and `GEM_MMAP` returns 0
    /// on success, so the `Ok` arm is that gate. The C failure `fprintf` (`:689`)
    /// prints through the log sink before the error return.
    ///
    /// # Errors
    ///
    /// Returns `Err` when every attempt fails, carrying the errno of the last
    /// failure, matching the C `MAP_FAILED` return with `errno` set.
    pub fn map(&self) -> std::io::Result<*mut u8> {
        // The poison recovery keeps the guard on a poisoned lock instead of
        // panicking, the house rule for a fallible path.
        let mut guard = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(map) = &*guard {
            return Ok(map.ptr);
        }

        let attempts = map_retry_attempts();

        // The C passes bo->size straight to mmap as a size_t (lg1xx_winsys.c:678).
        // On the 64-bit targets usize and u64 are the same width, so the try is
        // lossless and the error arm is defensive.
        let len = usize::try_from(self.size).map_err(|_| std::io::Error::from(Errno::INVAL))?;

        // The C leaves errno from the last failed attempt (lg1xx_winsys.c:674).
        let mut last_err: Option<Errno> = None;
        // SAFETY: GemMmap is a union of zeroable integer fields, so the
        // zeroed value is valid, matching the C `= {0}` at :650. The C zeroes
        // the union once and re-sets only in.handle per attempt (:675).
        let mut mm = unsafe { mem::zeroed::<GemMmap>() };
        for attempt in 0..attempts {
            mm.r#in.handle = self.handle;

            // SAFETY: the request matches the gsgpu GEM_MMAP numbering and the
            // argument pointer is a live GemMmap the kernel reads and writes,
            // matching the lg1xx_ioctl contract.
            match unsafe {
                lg1xx_ioctl(
                    &self.device.fd,
                    DRM_IOCTL_GSGPU_GEM_MMAP,
                    core::ptr::from_mut(&mut mm).cast::<core::ffi::c_void>(),
                )
            } {
                Ok(_) => {
                    // SAFETY: the GEM_MMAP ioctl wrote the address into the
                    // union's out arm, so reading it is safe.
                    let addr = unsafe { mm.out.addr_ptr };
                    // SAFETY: a null pointer lets the kernel pick the address,
                    // the descriptor is the device fd and the offset is the GEM
                    // address the ioctl returned, matching the C mmap at :678.
                    match unsafe {
                        mmap(
                            core::ptr::null_mut(),
                            len,
                            ProtFlags::READ | ProtFlags::WRITE,
                            MapFlags::SHARED,
                            &self.device.fd,
                            addr,
                        )
                    } {
                        Ok(ptr) => {
                            let map_ptr = ptr.cast::<u8>();
                            *guard = Some(CpuMap { ptr: map_ptr, len });
                            return Ok(map_ptr);
                        }
                        Err(errno) => last_err = Some(errno),
                    }
                }
                Err(errno) => last_err = Some(errno),
            }

            if attempt + 1 < attempts {
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        // INFALLIBLE: `map_retry_attempts` returns at least 1 (`lg1xx_knobs::retry_count`
        // clamps it), so the loop body runs at least once and every non-returning
        // path sets `last_err`.
        let errno = last_err.unwrap_or(Errno::INTR);
        // The C prints the S4 self-check diagnostic on stderr (`lg1xx_winsys.c:689`)
        // through the log sink, the attempt count and handle as `%d`/`%u`, the size
        // as `0x%llx`, and the errno as `%d` with its `strerror` reason.
        lg1xx_log::stderr(format_args!(
            "lg1xx: S4 bo map FAILED after {} attempt(s): handle={} size=0x{:x} errno={} ({}); self-check: caller must not use this BO without a valid CPU mapping\n",
            attempts,
            self.handle,
            self.size,
            errno.raw_os_error(),
            crate::ioctl::strerror(errno),
        ));
        Err(std::io::Error::from(errno))
    }

    /// Mirror of the C `lg1xx_bo_map_fresh` (`lg1xx_winsys.c:699`): map the BO
    /// into the CPU address space without caching, returning an owned mapping
    /// the caller releases with its `Drop`. The C returns a fresh `void *` the
    /// caller `munmap`s (`lg1xx_winsys.c:953`, `:960`). The owned `CpuMap`
    /// replaces that manual `munmap`. The C `if (!bo)` guard at `:705-706` is
    /// carried by the reference type, a reference is never null. The C gates on
    /// the ioctl return (`if (r)`, `:710`). `lg1xx_ioctl` returns `Ok` only for a
    /// non-negative kernel return and `GEM_MMAP` returns 0 on success, so the
    /// port propagates the C failure. The C diagnostics (`:711`, `:718`) print
    /// through the log sink on their failure branches before the error returns.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the `GEM_MMAP` or the `mmap` fails, matching the C
    /// `MAP_FAILED` return.
    pub fn map_fresh(&self) -> std::io::Result<CpuMap> {
        // SAFETY: GemMmap is a union of zeroable integer fields, so the zeroed
        // value is valid, matching the C `= {0}` at :701.
        let mut mm = unsafe { mem::zeroed::<GemMmap>() };
        mm.r#in.handle = self.handle;

        // SAFETY: the request matches the gsgpu GEM_MMAP numbering and the
        // argument pointer is a live GemMmap the kernel reads and writes,
        // matching the lg1xx_ioctl contract. The C prints the `fprintf`
        // diagnostic (`lg1xx_winsys.c:711`) on the failure branch, so the port
        // prints it through the log sink before returning the error.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_MMAP,
                core::ptr::from_mut(&mut mm).cast::<core::ffi::c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: GEM_MMAP(fresh) failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return Err(errno.into());
        }

        // SAFETY: the GEM_MMAP ioctl wrote the address into the union's out arm.
        let addr = unsafe { mm.out.addr_ptr };
        // The C passes bo->size straight to mmap as a size_t (lg1xx_winsys.c:715).
        // On the 64-bit targets usize and u64 are the same width, so the try is
        // lossless and the error arm is defensive.
        let len = usize::try_from(self.size).map_err(|_| std::io::Error::from(Errno::INVAL))?;
        // SAFETY: a null pointer lets the kernel pick the address, the descriptor
        // is the device fd and the offset is the GEM address the ioctl returned,
        // matching the C mmap at :715. The C prints the `fprintf` diagnostic
        // (`lg1xx_winsys.c:718`) on the failure branch, so the port prints it
        // through the log sink before returning the error.
        let ptr = match unsafe {
            mmap(
                core::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &self.device.fd,
                addr,
            )
        } {
            Ok(ptr) => ptr,
            Err(errno) => {
                lg1xx_log::stderr(format_args!(
                    "lg1xx: mmap(fresh) failed: {}\n",
                    crate::ioctl::strerror(errno)
                ));
                return Err(errno.into());
            }
        };

        Ok(CpuMap {
            ptr: ptr.cast::<u8>(),
            len,
        })
    }

    /// Mirror of the C `lg1xx_bo_unmap` (`lg1xx_winsys.c:724`): release the
    /// cached CPU mapping. Dropping the `Option` runs the `CpuMap` `Drop`, which
    /// `munmap`s the region, matching the C `munmap(bo->map, bo->size)` at
    /// `:727` and the reset to `MAP_FAILED` at `:728`. An unmapped BO is a
    /// no-op, matching the C `if (bo->map != MAP_FAILED)` guard at `:726`.
    pub fn unmap(&self) {
        *self.map.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Mirror of the C `lg1xx_bo_va_map` (`lg1xx_winsys.c:733`): map the BO into
    /// the GPU virtual address space at `va_address` and record the VA on the
    /// BO. The C returns the VA on success and 0 on failure after an `fprintf`
    /// (`:748`). `lg1xx_ioctl` returns `Ok` only for a non-negative kernel
    /// return and the kernel `gsgpu_gem_va_ioctl` returns 0 on success, so the
    /// port matches the C `if (r)` gate (`:747`). The C failure `fprintf` prints
    /// through the log sink on the failure branch before the error return.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the `GEM_VA` map fails, matching the C 0 return.
    pub fn va_map(
        &mut self,
        va_address: u64,
        offset_in_bo: u64,
        map_size: u64,
        flags: u32,
    ) -> std::io::Result<u64> {
        // The C zeroes the GemVa at lg1xx_winsys.c:736 and sets the six fields
        // below, so pad stays 0.
        let mut va = GemVa {
            handle: self.handle,
            pad: 0,
            operation: GSGPU_VA_OP_MAP,
            flags,
            va_address,
            offset_in_bo,
            map_size,
        };

        // SAFETY: the request matches the gsgpu GEM_VA numbering and the
        // argument pointer is a live GemVa the kernel reads, matching the
        // lg1xx_ioctl contract.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_VA,
                core::ptr::from_mut(&mut va).cast::<core::ffi::c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: GEM_VA(MAP) failed: {} (handle={} va=0x{:x} off=0x{:x} size=0x{:x} flags=0x{:x})\n",
                crate::ioctl::strerror(errno),
                self.handle,
                va_address,
                offset_in_bo,
                map_size,
                flags,
            ));
            return Err(errno.into());
        }

        self.va = va_address;
        Ok(va_address)
    }

    /// Mirror of the C `lg1xx_bo_va_unmap` (`lg1xx_winsys.c:762`): unmap the BO
    /// from the GPU VA at `va_address`, return the interval to the VA manager
    /// under the knob, and clear the BO's VA when it matches. The C returns
    /// void and fires the `GEM_VA` unmap. Its only use of the result is a
    /// byte-neutral failure trace gated by the knob at `:784`, which prints
    /// through the log sink on the failure branch when `LG1XX_VA_UNMAP_TRACE` is
    /// on. The C `if (!va_address)` guard (`:766`) makes a zero address a no-op.
    /// The T-VA-FREE path (`:797`) returns the VA interval to the `VaManager` when
    /// `LG1XX_VA_FREE` is on.
    pub fn va_unmap(&mut self, va_address: u64) {
        if va_address == 0 {
            return;
        }

        // The C zeroes the GemVa at lg1xx_winsys.c:764 and sets the six fields
        // below, so pad stays 0.
        let mut va = GemVa {
            handle: self.handle,
            pad: 0,
            operation: GSGPU_VA_OP_UNMAP,
            flags: GSGPU_VM_PAGE_READABLE | GSGPU_VM_PAGE_WRITEABLE,
            va_address,
            offset_in_bo: 0,
            map_size: self.size,
        };

        // SAFETY: the request matches the gsgpu GEM_VA numbering and the
        // argument pointer is a live GemVa the kernel reads, matching the
        // lg1xx_ioctl contract. The C reads the unmap result only for the
        // knob-gated failure trace (`lg1xx_winsys.c:783` to `:789`), so the port
        // matches the result and prints the trace through the log sink when
        // `LG1XX_VA_UNMAP_TRACE` is on, the C `ut && ut[0] && strcmp(ut, "0") != 0`
        // gate the table lists as `TruthyWhole` for this knob.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_VA,
                core::ptr::from_mut(&mut va).cast::<core::ffi::c_void>(),
            )
        } {
            if env_knob_on("LG1XX_VA_UNMAP_TRACE") {
                lg1xx_log::stderr(format_args!(
                    "[lg1xx-reject] va-unmap-failed: {} (handle={} va=0x{:x} size=0x{:x})\n",
                    crate::ioctl::strerror(errno),
                    self.handle,
                    va_address,
                    self.size,
                ));
            }
        }

        // T-VA-FREE (lg1xx_winsys.c:797): return the interval to the manager
        // when LG1XX_VA_FREE is on. The C discards the free result and the
        // manager free is idempotent on an unknown or already-freed VA, so it
        // is safe beside the ring's explicit free. The C guards `bo->ws &&
        // bo->ws->vamgr` (:800), but the BO holds a live `Arc<Device>` whose
        // vamgr is always set, so the guard collapses.
        if env_knob_on("LG1XX_VA_FREE") {
            self.device.with_vamgr(|m| m.free(va_address));
        }

        if self.va == va_address {
            self.va = 0;
        }
    }

    /// Mirror of the C `lg1xx_bo_wait_idle` (`lg1xx_winsys.c:815`): wait for
    /// the GPU to finish writing this BO. The C builds the `GEM_WAIT_IDLE`
    /// union (`:817`), sets `in.handle` (`:822`) and `in.timeout`, defaulting a
    /// zero timeout to three seconds from now through the shared `wait_deadline`
    /// (`:823`), fires the ioctl (`:825`), and returns `-errno` on failure
    /// (`:830`) or `out.status` on success (`:837`). The C `lg1xx_wait_trace`
    /// timing (`:818`, `:827` to `:835`) lands here, timing each path through the
    /// wait-trace module.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        reason = "the C returns the u32 out status as int at lg1xx_winsys.c:837, the as cast mirrors it"
    )]
    pub fn wait_idle(&self, timeout_ns: u64) -> i32 {
        // The trace gate and the start time are captured before the ioctl,
        // matching the C, which reads the gate and captures the start time
        // (lg1xx_winsys.c:818 to :819) before the ioctl (:825).
        let trace = wait_trace();
        let t0 = if trace { now_ns() } else { 0 };

        // SAFETY: GemWaitIdle is a union of zeroable integer fields, so the
        // zeroed value is valid, matching the C `= {0}` at lg1xx_winsys.c:817.
        let mut wait = unsafe { mem::zeroed::<GemWaitIdle>() };
        wait.r#in.handle = self.handle;
        wait.r#in.timeout = wait_deadline(timeout_ns);

        // SAFETY: the request matches the gsgpu GEM_WAIT_IDLE numbering and the
        // argument pointer is a live GemWaitIdle the kernel reads and writes,
        // matching the lg1xx_ioctl contract. The C times the failure and the
        // success through the wait-trace (`lg1xx_winsys.c:826` to `:835`), so the
        // port does.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_WAIT_IDLE,
                core::ptr::from_mut(&mut wait).cast::<core::ffi::c_void>(),
            )
        } {
            if trace {
                wait_trace_add(
                    &WAIT_IDLE_STAT,
                    "GEM_WAIT_IDLE",
                    now_ns().wrapping_sub(t0),
                    false,
                );
            }
            // The C returns -errno at lg1xx_winsys.c:830.
            return -errno.raw_os_error();
        }
        // SAFETY: the GEM_WAIT_IDLE ioctl wrote the result into the union, so
        // the out arm read is safe, matching the C read at lg1xx_winsys.c:837.
        let status = unsafe { wait.out.status };
        // The C times the success as signalled when the status is zero
        // (lg1xx_winsys.c:833 to :835).
        if trace {
            wait_trace_add(
                &WAIT_IDLE_STAT,
                "GEM_WAIT_IDLE",
                now_ns().wrapping_sub(t0),
                status == 0,
            );
        }
        status as i32
    }

    /// Mirror of the C `lg1xx_bo_set_metadata_full` (`lg1xx_winsys.c:849`):
    /// set the BO metadata through the `GEM_METADATA` ioctl with
    /// `GSGPU_GEM_METADATA_OP_SET_METADATA`. The C guards `!bo || !bo->ws`
    /// (`:856`), the reference and the owned `Arc<Device>` carry it, and returns
    /// `-EINVAL` when `size_metadata` exceeds the 256-byte `data` array before
    /// the ioctl (`:864`), so `tiling_info` is not sent either. The C zeroes the
    /// metadata (`:853`), sets the handle, op, flags, `tiling_info` and
    /// `data_size_bytes` (`:867` to `:871`), memcpy's `size_metadata` bytes from
    /// `umd_metadata` when non-zero (`:872` to `:873`), fires the ioctl (`:875`)
    /// and returns `-errno` on failure (`:877`) or 0. The C comment (`:840` to
    /// `:847`) records the byte-exact port of the closed `gsgpu_bo_set_metadata`.
    pub fn set_metadata_full(
        &self,
        flags: u64,
        tiling_info: u64,
        size_metadata: u32,
        umd_metadata: &[u32],
    ) -> i32 {
        // SAFETY: GemMetadata is integer fields and a u32 array, so the zeroed
        // value is valid, matching the C `= {0}` at lg1xx_winsys.c:853.
        let mut md = unsafe { mem::zeroed::<GemMetadata>() };
        // INFALLIBLE: size_metadata is a u32 and usize is 64-bit on the targets,
        // so the conversion never fails. The usize::MAX fallback would exceed
        // the bound below and return -EINVAL like an oversized size_metadata.
        let size = usize::try_from(size_metadata).unwrap_or(usize::MAX);
        // The C returns -EINVAL before the ioctl when size_metadata exceeds
        // sizeof(md.data.data), the 64-element u32 array, 256 bytes
        // (lg1xx_winsys.c:864-865).
        if size > md.data.data.len() * 4 {
            return -Errno::INVAL.raw_os_error();
        }

        md.handle = self.handle;
        md.op = GSGPU_GEM_METADATA_OP_SET_METADATA;
        md.data.flags = flags;
        md.data.tiling_info = tiling_info;
        md.data.data_size_bytes = size_metadata;
        if size != 0 {
            // The C memcpy's size_metadata bytes from the u32 array
            // (lg1xx_winsys.c:873). The slice carries the array, so the byte
            // range is in bounds for the ceil(size_metadata / 4) elements the C
            // caller supplies (lg1xx_screen.c:1091, a 64-element array).
            // SAFETY: md.data.data is a fresh 256-byte local and size is at most
            // 256, the bound above. The caller supplies a slice holding at least
            // size bytes, the contract the C memcpy at lg1xx_winsys.c:873 also
            // relies on, so the nonoverlapping copy is in bounds on both sides.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    umd_metadata.as_ptr().cast::<u8>(),
                    md.data.data.as_mut_ptr().cast::<u8>(),
                    size,
                );
            }
        }

        // SAFETY: the request matches the gsgpu GEM_METADATA numbering and the
        // argument pointer is a live GemMetadata the kernel reads and writes,
        // matching the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_METADATA,
                core::ptr::from_mut(&mut md).cast::<core::ffi::c_void>(),
            )
        };
        if let Err(errno) = r {
            // The C returns -errno at lg1xx_winsys.c:877.
            return -errno.raw_os_error();
        }
        0
    }

    /// Mirror of the C `lg1xx_bo_set_metadata` (`lg1xx_winsys.c:883`): set the
    /// BO tiling with zero flags, zero size and a null metadata. The C comment
    /// (`:885` to `:886`) records that this sends the same bytes as the old
    /// implementation, so the port delegates to `set_metadata_full` with the
    /// empty slice.
    pub fn set_metadata(&self, tiling_info: u64) -> i32 {
        self.set_metadata_full(0, tiling_info, 0, &[])
    }

    /// Mirror of the C `lg1xx_bo_export_fd` (`lg1xx_winsys.c:891`): export the
    /// BO as a dmabuf fd through the core `PRIME_HANDLE_TO_FD` ioctl. The C
    /// guards `!bo || !bo->ws || !bo->handle` (`:896`), the reference and the
    /// owned `Arc<Device>` carry the first two, so only the handle needs a
    /// check, returning -1. The C zeroes the prime handle (`:893`), sets the
    /// handle and the `DRM_CLOEXEC` flags (`:902` to `:903`), fires the ioctl
    /// (`:905`) and returns -1 on failure after an `fprintf` (`:907` to `:908`),
    /// which prints through the log sink on the failure branch, or `ph.fd` on
    /// success (`:911`).
    pub fn export_fd(&self) -> i32 {
        // The C returns -1 before the ioctl when the handle is zero
        // (lg1xx_winsys.c:896-897).
        if self.handle == 0 {
            return -1;
        }
        // SAFETY: PrimeHandle is three integer fields, so the zeroed value is
        // valid, matching the C `= {0}` at lg1xx_winsys.c:893.
        let mut ph = unsafe { mem::zeroed::<PrimeHandle>() };
        ph.handle = self.handle;
        ph.flags = DRM_CLOEXEC;

        // SAFETY: the request matches the core PRIME_HANDLE_TO_FD numbering and
        // the argument pointer is a live PrimeHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_PRIME_HANDLE_TO_FD,
                core::ptr::from_mut(&mut ph).cast::<core::ffi::c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: PRIME_HANDLE_TO_FD failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            // The C returns -1 at lg1xx_winsys.c:908.
            return -1;
        }
        // SAFETY: the PRIME_HANDLE_TO_FD ioctl wrote the fd into the struct, so
        // the fd read is safe, matching the C read at lg1xx_winsys.c:911.
        ph.fd
    }

    /// Mirror of the C `lg1xx_bo_import_fd` (`lg1xx_winsys.c:915`): import a
    /// dmabuf fd as a new BO through the core `PRIME_FD_TO_HANDLE` ioctl. The C
    /// sets `ph.fd` (`:920`), fires the ioctl and returns NULL on failure
    /// (`:921` to `:922`), the port returns the `io::Error`. The C calloc's the
    /// BO (`:924`), sets the device, handle, size 0, map `MAP_FAILED`, va 0 and
    /// refcnt 1 (`:927` to `:932`), the `Arc` strong count. The G5 backfill
    /// (`:938` to `:943`) queries the creation info and backfills the size when
    /// non-zero, best-effort. The S4 probe (`:950` to `:963`) maps a fresh
    /// mapping under `LG1XX_IMPORT_MAP_CHK` and drops it, and the C `fprintf`
    /// diagnostics (`:955`, `:958`) print through the log sink on the probe's
    /// failure and success branches.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the prime import ioctl fails, matching the C NULL
    /// return from the import failure.
    pub fn import_fd(device: Arc<Device>, fd: i32) -> std::io::Result<Arc<Bo>> {
        // SAFETY: PrimeHandle is three integer fields, so the zeroed value is
        // valid, matching the C `= {0}` at lg1xx_winsys.c:917.
        let mut ph = unsafe { mem::zeroed::<PrimeHandle>() };
        ph.fd = fd;

        // SAFETY: the request matches the core PRIME_FD_TO_HANDLE numbering and
        // the argument pointer is a live PrimeHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        unsafe {
            lg1xx_ioctl(
                &device.fd,
                DRM_IOCTL_PRIME_FD_TO_HANDLE,
                core::ptr::from_mut(&mut ph).cast::<core::ffi::c_void>(),
            )?;
        }

        // SAFETY: the PRIME_FD_TO_HANDLE ioctl wrote the handle into the
        // struct, so the handle read is safe, matching the C read at
        // lg1xx_winsys.c:928.
        let handle = ph.handle;

        let mut bo = Arc::new(Bo {
            device,
            handle,
            size: 0,
            map: Mutex::new(None),
            va: 0,
        });

        // G5 (lg1xx_winsys.c:938-943): backfill the allocation size from the
        // kernel so an imported dmabuf can be GEM_VA-mapped. Best-effort: a
        // rejected query keeps the size at 0 and the caller falls back.
        let mut info = BoInfo::default();
        if bo.query_info(&mut info).is_ok() && info.size != 0 {
            // INFALLIBLE: the Arc above is the sole owner, so get_mut yields
            // Some, the `bo_mut` invariant (ctx.rs).
            if let Some(sole) = Arc::get_mut(&mut bo) {
                sole.size = info.size;
            }
        }

        // S4 (lg1xx_winsys.c:950-963): opt-in self-verification. The C maps a
        // fresh probe and munmaps it. The port drops the owned CpuMap, whose
        // Drop munmaps. The C fprintf diagnostics (`:955`, `:958`) print through
        // the log sink: the probe-failure line when `map_fresh` fails and the
        // probe-OK line when it succeeds. `map_fresh` itself prints the
        // GEM_MMAP/mmap failure diagnostics on its failure branches.
        if env_knob_on("LG1XX_IMPORT_MAP_CHK") {
            match bo.map_fresh() {
                Ok(probe) => {
                    lg1xx_log::stderr(format_args!(
                        "lg1xx: S4 imported BO handle={} CPU map probe OK\n",
                        bo.handle,
                    ));
                    drop(probe);
                }
                Err(_) => {
                    lg1xx_log::stderr(format_args!(
                        "lg1xx: S4 imported BO handle={} has NO CPU mapping (GEM_MMAP/mmap failed)\n",
                        bo.handle,
                    ));
                }
            }
        }

        Ok(bo)
    }

    /// Mirror of the C `lg1xx_bo_get_tiling` (`lg1xx_winsys.c:1016`): read the
    /// BO tiling flags through the `GEM_METADATA` ioctl with
    /// `GSGPU_GEM_METADATA_OP_GET_METADATA`. The C guards `!bo || !bo->ws ||
    /// !bo->handle || !tiling_info` (`:1021`), the reference and the owned
    /// `Arc<Device>` carry the first two and the `&mut u64` carries the last, so
    /// only the handle needs a check, returning -EINVAL. The C zeroes the
    /// metadata (`:1018`), sets the handle and op (`:1024` to `:1025`), fires
    /// the ioctl (`:1027`) and returns -errno on failure (`:1029`) or writes
    /// `md.data.tiling_info` to the out pointer (`:1031`) and returns 0.
    pub fn get_tiling(&self, tiling_info: &mut u64) -> i32 {
        // The C returns -EINVAL before the ioctl when the handle is zero
        // (lg1xx_winsys.c:1021-1022).
        if self.handle == 0 {
            return -Errno::INVAL.raw_os_error();
        }
        // SAFETY: GemMetadata is integer fields and a u32 array, so the zeroed
        // value is valid, matching the C `= {0}` at lg1xx_winsys.c:1018.
        let mut md = unsafe { mem::zeroed::<GemMetadata>() };
        md.handle = self.handle;
        md.op = GSGPU_GEM_METADATA_OP_GET_METADATA;

        // SAFETY: the request matches the gsgpu GEM_METADATA numbering and the
        // argument pointer is a live GemMetadata the kernel reads and writes,
        // matching the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_GEM_METADATA,
                core::ptr::from_mut(&mut md).cast::<core::ffi::c_void>(),
            )
        };
        if let Err(errno) = r {
            // The C returns -errno at lg1xx_winsys.c:1029.
            return -errno.raw_os_error();
        }
        *tiling_info = md.data.tiling_info;
        0
    }

    /// Test-only: cache an anonymous mapping so a later `map` returns it without
    /// a kernel GEM, standing in for the real `lg1xx_bo_map` on a device without
    /// the gsgpu ioctl. The command-stream tests build a context whose ring and
    /// fence BOs have no kernel GEM, so they seed the cache this way, the
    /// `anon_map` shape the bo tests use.
    #[cfg(test)]
    pub(crate) fn cache_map_for_test(&self, len: usize) {
        // SAFETY: a null pointer lets the kernel pick the address and a private
        // anonymous mapping needs no descriptor, so the mmap is valid.
        let ptr = unsafe {
            rustix::mm::mmap_anonymous(
                core::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )
        }
        .expect("anonymous mmap");
        // The poison recovery keeps the guard on a poisoned lock, the house rule.
        *self.map.lock().unwrap_or_else(PoisonError::into_inner) = Some(CpuMap {
            ptr: ptr.cast::<u8>(),
            len,
        });
    }
}

/// Mirror of the C `lg1xx_bo_reference` (`lg1xx_winsys.c:613`): move a BO
/// reference into `dst`, replacing the old one. The C increments the src refcnt
/// atomically (`:621`), stores it (`:623`) and destroys the old (`:626`, freeing
/// it at zero refcnt). The Rust `Arc` carries the refcnt: the caller clones the
/// Arc, the strong-count increment, and `*dst = src` moves that reference into
/// `dst`, dropping the old, the destroy path running when the strong count
/// reaches zero. The C `old == src` early
/// return (`:617`) skips the refcount dance when the caller re-stores the same
/// BO. The port compares the Arc pointers and returns, matching it. The C `!src`
/// arm (`:620`) leaves the refcnt untouched and stores NULL, the port stores
/// `None` and drops the old.
pub fn lg1xx_bo_reference(dst: &mut Option<Arc<Bo>>, src: Option<Arc<Bo>>) {
    if let (Some(old), Some(new)) = (dst.as_ref(), src.as_ref()) {
        if Arc::ptr_eq(old, new) {
            return;
        }
    }
    *dst = src;
}

/// The release path of the C `lg1xx_bo_destroy` (`lg1xx_winsys.c:587`). The C
/// decrements `refcnt` and returns early while it is still above zero, then at
/// zero unmaps the GPU VA, munmaps the CPU mapping, fires `GEM_CLOSE` on the
/// handle and frees the struct. The Rust `Arc` replaces the `refcnt`, so this
/// Drop is the zero point and runs that release path. The C `FREE` at `:609` is
/// the struct drop itself.
impl Drop for Bo {
    fn drop(&mut self) {
        // The C guards `if (bo->va)` at lg1xx_winsys.c:598 before the va
        // unmap, so the port guards the same.
        if self.va != 0 {
            self.va_unmap(self.va);
        }

        // The C munmaps a live mapping at lg1xx_winsys.c:602 before the
        // GEM_CLOSE at `:606`. Setting the map to None runs the `CpuMap` munmap
        // now, keeping that order, and an already-None map is a no-op that
        // matches the C `MAP_FAILED` guard.
        *self.map.lock().unwrap_or_else(PoisonError::into_inner) = None;

        // The C fires GEM_CLOSE at lg1xx_winsys.c:606 and ignores its result,
        // so the port discards it.
        if self.handle != 0 {
            let mut close = GemClose {
                handle: self.handle,
                pad: 0,
            };
            // SAFETY: the request matches the core DRM GEM_CLOSE numbering and
            // the argument pointer is a live GemClose the kernel reads, matching
            // the lg1xx_ioctl contract.
            let _ = unsafe {
                lg1xx_ioctl(
                    &self.device.fd,
                    DRM_IOCTL_GEM_CLOSE,
                    core::ptr::from_mut(&mut close).cast::<core::ffi::c_void>(),
                )
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::mm::{MprotectFlags, mprotect};
    use std::sync::Mutex;

    /// Serializes the tests that drive `LG1XX_VA_FREE`, so one test's `set_var`
    /// cannot land between another's `set_var` and its read of the knob, which
    /// would otherwise hand the wrong value to a parallel drop or unmap.
    static VA_FREE_KNOB: Mutex<()> = Mutex::new(());

    /// Serializes the tests that drive `LG1XX_MAP_RETRY`, as above for
    /// `LG1XX_VA_FREE`.
    static MAP_RETRY_KNOB: Mutex<()> = Mutex::new(());

    /// Opens `/dev/null` and builds a device on it, which has no gsgpu ioctl,
    /// so the device info falls back to the C defaults.
    fn null_device() -> Device {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        Device::new(&fd).expect("device new")
    }

    /// The handle wrap carries the handle and zeroes the size and the VA, and
    /// the winsys accessor returns the device the BO was wrapped on.
    /// Negative control: a non-zero size, a wrong handle or a non-zero va each
    /// fails its assert, and a winsys accessor that hands a bare `&Device`
    /// fails to compile the `Arc::ptr_eq` assert. At run time that assert is
    /// weak: it fails only if `from_handle` stored a different device.
    #[test]
    fn bo_from_handle_wraps_the_handle_and_the_accessors() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        assert_eq!(bo.handle(), 0x1234);
        assert_eq!(bo.size(), 0);
        assert_eq!(bo.va(), 0);
        assert!(Arc::ptr_eq(bo.winsys(), &device));
    }

    /// When the kernel does not answer the GEM create, the create fails and the
    /// error reaches the caller, matching the C NULL return.
    /// Negative control: dropping the `?` on the ioctl makes the create return
    /// `Ok` with a zero handle, which fails this.
    #[test]
    fn bo_create_rejects_when_the_gem_create_is_rejected() {
        let device = Arc::new(null_device());
        let result = Bo::create(device, 4096, 0, 0, 0);
        assert!(result.is_err());
    }

    /// When the kernel does not answer the `GEM_OP`, the query fails and the
    /// error reaches the caller, matching the C negative errno return, and the
    /// info stays untouched, matching the C returning before any `info->` write.
    /// Negative control: dropping the `?` on the ioctl makes the query return
    /// `Ok`, which fails the `is_err` assert, and moving the four info writes
    /// above the `?` overwrites the pre-filled info with the zeroed create,
    /// which fails the `assert_eq`.
    #[test]
    fn bo_query_info_rejects_when_the_gem_op_is_rejected() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        let mut info = BoInfo {
            size: 1,
            alignment: 2,
            domains: 3,
            flags: 4,
        };
        let result = bo.query_info(&mut info);
        assert!(result.is_err());
        assert_eq!(
            info,
            BoInfo {
                size: 1,
                alignment: 2,
                domains: 3,
                flags: 4
            }
        );
    }

    /// A zero handle returns EINVAL before the ioctl, matching the C guard at
    /// `lg1xx_winsys.c:996`, so the kernel is never reached.
    /// Negative control: dropping the handle-0 guard makes the query reach the
    /// ioctl and return its error, which is not EINVAL.
    #[test]
    fn bo_query_info_returns_einval_for_a_zero_handle() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0);
        let mut info = BoInfo::default();
        let result = bo.query_info(&mut info);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }

    /// Maps an anonymous region and wraps it as a `CpuMap`, a valid mapping for
    /// the cache and unmap tests, which need a mapped BO without a kernel GEM.
    fn anon_map(len: usize) -> CpuMap {
        // SAFETY: a null pointer lets the kernel pick the address, the length
        // and the protections are the caller's, and a private anonymous mapping
        // needs no descriptor, so the mmap is valid.
        let ptr = unsafe {
            rustix::mm::mmap_anonymous(
                core::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )
        }
        .expect("anonymous mmap");
        CpuMap {
            ptr: ptr.cast::<u8>(),
            len,
        }
    }

    /// When the kernel does not answer the `GEM_MMAP`, the map fails and the
    /// error reaches the caller, matching the C `MAP_FAILED` return.
    /// Negative control: returning `Ok` on the failure path instead of `Err`
    /// fails the `is_err` assert.
    #[test]
    fn bo_map_rejects_when_the_gem_mmap_is_rejected() {
        let device = Arc::new(null_device());
        let mut bo = Bo::from_handle(device, 0x1234);
        let result = Arc::get_mut(&mut bo).expect("unique bo").map();
        assert!(result.is_err());
    }

    /// When the kernel does not answer the `GEM_MMAP`, the fresh map fails and
    /// the error reaches the caller, matching the C `MAP_FAILED` return.
    /// Negative control: returning `Ok` on the failure path instead of `Err`
    /// fails the `is_err` assert.
    #[test]
    fn bo_map_fresh_rejects_when_the_gem_mmap_is_rejected() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        let result = bo.map_fresh();
        assert!(result.is_err());
    }

    /// A cached mapping is returned without a new ioctl, matching the C
    /// `if (bo->map != MAP_FAILED) return bo->map`. The pre-set mapping is an
    /// anonymous region, so the cached path needs no kernel GEM.
    /// Negative control: dropping the cached short-circuit makes the map reach
    /// the `GEM_MMAP` ioctl and return `Err` on `/dev/null`, which fails the
    /// `is_ok` assert.
    #[test]
    fn bo_map_returns_the_cached_mapping_without_an_ioctl() {
        let device = Arc::new(null_device());
        let mut bo = Bo::from_handle(device, 0x1234);
        let b = Arc::get_mut(&mut bo).expect("unique bo");
        *b.map.lock().unwrap() = Some(anon_map(4096));
        let cached = b.map.lock().unwrap().as_ref().expect("cached").as_ptr();
        let result = b.map();
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), cached);
    }

    /// `unmap` releases the cached mapping so the next `map` re-attempts the
    /// ioctl, matching the C `munmap` and the `MAP_FAILED` reset guarded by
    /// `if (bo->map != MAP_FAILED)` at `lg1xx_winsys.c:726-728`.
    /// Negative control: an `unmap` that does not clear the cache makes the next
    /// `map` return the cached pointer (`Ok`), which fails the `is_err` assert.
    #[test]
    fn bo_unmap_releases_the_mapping_so_the_next_map_retries() {
        let device = Arc::new(null_device());
        let mut bo = Bo::from_handle(device, 0x1234);
        let b = Arc::get_mut(&mut bo).expect("unique bo");
        *b.map.lock().unwrap() = Some(anon_map(4096));
        b.unmap();
        // The cache is gone, so the next map reaches the GEM_MMAP ioctl and
        // fails on /dev/null.
        let result = b.map();
        assert!(result.is_err());
    }

    /// The `CpuMap` `Drop` releases the region with `munmap`, matching the C
    /// `munmap` at `lg1xx_winsys.c:727` and `:602`. An unmapped region makes
    /// `mprotect` return ENOMEM, while a leaked region would succeed. The length
    /// is 1 MiB, above the largest mapping any parallel test makes, the ring BO
    /// at `RING_SIZE` 192 KiB, so no single mapping re-covers the whole dropped
    /// range. A concurrent test can still re-map it before the `mprotect`, a
    /// race this size makes unlikely, and it surfaced as a rare flake under ci
    /// load.
    /// Negative control: removing the `munmap` from `Drop` leaves the region
    /// mapped, the post-drop `mprotect` succeeds, which fails the `is_err`
    /// assert.
    #[test]
    fn cpu_map_drop_releases_the_region() {
        let map = anon_map(1_048_576);
        let ptr = map.as_ptr();
        drop(map);
        // SAFETY: `ptr` is a page-aligned region of 1048576 bytes that the `Drop`
        // unmapped, so `mprotect` on the now-unmapped range is a valid call.
        let result = unsafe {
            mprotect(
                ptr.cast::<core::ffi::c_void>(),
                1_048_576,
                MprotectFlags::READ,
            )
        };
        assert!(result.is_err(), "the dropped region should be unmapped");
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::OutOfMemory);
    }

    /// When the kernel does not answer the `GEM_VA`, the map fails and the
    /// error reaches the caller, matching the C 0 return at `lg1xx_winsys.c:754`,
    /// and the BO's VA stays unchanged, matching the C setting `bo->va` only
    /// after the ioctl succeeds (`:757`).
    /// Negative control: dropping the `?` on the ioctl makes the map return
    /// `Ok`, which fails the `is_err` assert, and setting `va` before the ioctl
    /// stores the requested VA on the failed map, which fails the `assert_eq`.
    #[test]
    fn bo_va_map_rejects_and_leaves_the_va_unchanged() {
        let device = Arc::new(null_device());
        let mut bo = Bo::from_handle(device, 0x1234);
        let b = Arc::get_mut(&mut bo).expect("unique bo");
        let result = b.va_map(0x1000_0000, 0, 4096, 0);
        assert!(result.is_err());
        assert_eq!(b.va(), 0);
    }

    /// `va_unmap` clears the BO's VA when it matches the mapped address and
    /// leaves it when it does not, matching the C `if (bo->va == va_address)`
    /// guard at `lg1xx_winsys.c:804`.
    /// Negative control: dropping the VA reset leaves the old VA on the match
    /// case, and resetting the VA unconditionally clears it on the mismatch
    /// case, each failing its `assert_eq`.
    #[test]
    fn bo_va_unmap_guards_the_va_reset_on_a_match() {
        let device = Arc::new(null_device());
        let mut bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        let b = Arc::get_mut(&mut bo).expect("unique bo");
        b.va = 0x1000_0000;
        b.va_unmap(0x1000_0000);
        assert_eq!(b.va(), 0);

        let mut bo2 = Bo::from_handle(Arc::clone(&device), 0x1234);
        let b2 = Arc::get_mut(&mut bo2).expect("unique bo");
        b2.va = 0x2000_0000;
        b2.va_unmap(0x1000_0000);
        assert_eq!(b2.va(), 0x2000_0000);
    }

    /// T-VA-FREE (`lg1xx_winsys.c:797`): with `LG1XX_VA_FREE` on, `va_unmap`
    /// returns the VA interval to the manager, and with it off, the interval
    /// stays live. The null device seeds the standard window, so an alloc
    /// hands out the high base and the free releases it. Negative control:
    /// dropping the free call leaves the interval live on the on arm, failing
    /// the zero assert, and freeing unconditionally empties the interval on the
    /// off arm, failing the one assert.
    #[test]
    fn bo_va_unmap_frees_the_interval_under_the_knob() {
        let _knob = VA_FREE_KNOB.lock().expect("VA_FREE_KNOB not poisoned");
        // SAFETY: edition 2024 makes set_var unsafe because setenv can
        // reallocate the environ array while another thread reads it in var_os.
        // The suite runs in parallel, so the race exists. It is test-only, a
        // concurrent read may see a stale or absent entry, and it is accepted.
        unsafe { std::env::set_var("LG1XX_VA_FREE", "1") };
        let device = Arc::new(null_device());
        let va = device.with_vamgr(|m| m.alloc(4096));
        assert_eq!(va, 0x1_0000_0000);
        let mut bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        let b = Arc::get_mut(&mut bo).expect("unique bo");
        b.va_unmap(va);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);

        // SAFETY: as above, set_var races setenv against a concurrent var_os.
        unsafe { std::env::set_var("LG1XX_VA_FREE", "0") };
        let device2 = Arc::new(null_device());
        let va2 = device2.with_vamgr(|m| m.alloc(4096));
        assert_eq!(va2, 0x1_0000_0000);
        let mut bo2 = Bo::from_handle(Arc::clone(&device2), 0x1234);
        let b2 = Arc::get_mut(&mut bo2).expect("unique bo");
        b2.va_unmap(va2);
        assert_eq!(device2.with_vamgr(|m| m.live_count()), 1);

        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_VA_FREE") };
    }

    /// `LG1XX_MAP_RETRY` overrides the map-retry count clamped to at least 1, the
    /// C S4 map-retry self-check (`lg1xx_winsys.c:654`, `:668-672`). The unit
    /// test behind the winsys read of this knob, which the subset pin couples by
    /// name only. Negative control: dropping the `retry_count` `.max(1)` clamp
    /// returns -3 on the negative arm and fails the one assert, and a wrong
    /// default fails the unset arm's assert.
    #[test]
    fn map_retry_attempts_reads_the_env_count() {
        let _knob = MAP_RETRY_KNOB.lock().expect("MAP_RETRY_KNOB not poisoned");
        // SAFETY: edition 2024 makes set_var unsafe because setenv can
        // reallocate the environ array while another thread reads it in var_os.
        // The suite runs in parallel, so the race exists. It is test-only, a
        // concurrent read may see a stale or absent entry, and it is accepted.
        unsafe { std::env::set_var("LG1XX_MAP_RETRY", "5") };
        assert_eq!(map_retry_attempts(), 5);
        // SAFETY: as above, a negative clamps to 1.
        unsafe { std::env::set_var("LG1XX_MAP_RETRY", "-3") };
        assert_eq!(map_retry_attempts(), 1);
        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_MAP_RETRY") };
        assert_eq!(map_retry_attempts(), 3);
    }

    /// The Bo Drop runs the C `bo_destroy` release path (`lg1xx_winsys.c:598`).
    /// With `LG1XX_VA_FREE` on, dropping a BO that holds a VA returns the
    /// interval to the manager, which the live count shows. The C fires the va
    /// unmap at `:598` when the refcnt hits zero, which in Rust is the Drop. The
    /// `GEM_CLOSE` arm at `:606` finds no handler on the null device, so its
    /// number and layout are pinned by the uapi test and its success path is
    /// unexercised until the parity harness lands. Negative control: removing the
    /// va unmap arm from the Drop leaves the interval live, failing the zero
    /// assert.
    #[test]
    fn bo_drop_returns_the_va_to_the_manager() {
        let _knob = VA_FREE_KNOB.lock().expect("VA_FREE_KNOB not poisoned");
        // SAFETY: edition 2024 makes set_var unsafe because setenv can
        // reallocate the environ array while another thread reads it in var_os.
        // The suite runs in parallel, so the race exists. It is test-only, a
        // concurrent read may see a stale or absent entry, and it is accepted.
        unsafe { std::env::set_var("LG1XX_VA_FREE", "1") };
        let device = Arc::new(null_device());
        let va = device.with_vamgr(|m| m.alloc(4096));
        assert_eq!(va, 0x1_0000_0000);
        let mut bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        {
            let b = Arc::get_mut(&mut bo).expect("unique bo");
            b.va = va;
        }
        drop(bo);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);

        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_VA_FREE") };
    }

    /// On `/dev/null` the gsgpu `GEM_WAIT_IDLE` ioctl is rejected, so
    /// `wait_idle` maps the ioctl `Err` to `-errno`, mirroring the C at
    /// `lg1xx_winsys.c:830`. The success arm, `out.status`, lands at the P7
    /// parity harness. Negative control: a version that returned the zeroed
    /// `out.status` (0) on the rejected ioctl fails the assert.
    #[test]
    fn wait_idle_reports_minus_errno_when_the_ioctl_is_rejected() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        // `/dev/null` returns ENOTTY (25) for the gsgpu ioctls.
        assert_eq!(bo.wait_idle(0), -Errno::NOTTY.raw_os_error());
        assert_eq!(bo.wait_idle(1_000_000), -Errno::NOTTY.raw_os_error());
    }

    /// An oversized `size_metadata` returns `-EINVAL` before the ioctl,
    /// mirroring the C guard at `lg1xx_winsys.c:864`. Negative control:
    /// dropping the guard reaches the `GEM_METADATA` ioctl, which `/dev/null`
    /// rejects with ENOTTY, failing the EINVAL assert.
    #[test]
    fn set_metadata_full_returns_einval_for_an_oversized_size() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        // 257 exceeds the 256-byte data array, so the guard fires pre-ioctl.
        assert_eq!(
            bo.set_metadata_full(0, 0, 257, &[0; 64]),
            -Errno::INVAL.raw_os_error()
        );
    }

    /// The size guard uses `>`, so a size of exactly 256 proceeds past the
    /// guard to the ioctl, which `/dev/null` rejects with ENOTTY. This pins the
    /// `>` boundary against a `>=` regression and exercises the copy path the
    /// oversized test does not reach. Negative control: changing `>` to `>=`
    /// returns -EINVAL for 256 and fails this assert.
    #[test]
    fn set_metadata_full_at_the_256_byte_boundary_proceeds_to_the_ioctl() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        // 256 is exactly the data array size, so the `>` guard does not fire.
        assert_eq!(
            bo.set_metadata_full(0, 0, 256, &[0; 64]),
            -Errno::NOTTY.raw_os_error()
        );
    }

    /// `set_metadata` delegates to `set_metadata_full` with zero flags, zero
    /// size and a null metadata (`lg1xx_winsys.c:887`), so on `/dev/null` it
    /// returns the same `-errno` as the full call. Negative control: a
    /// delegation that returned 0 fails the assert.
    #[test]
    fn set_metadata_delegates_and_reports_minus_errno() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        assert_eq!(bo.set_metadata(0x5678), -Errno::NOTTY.raw_os_error());
    }

    /// On `/dev/null` the core `PRIME_HANDLE_TO_FD` ioctl is rejected, so
    /// `export_fd` maps the ioctl `Err` to -1, mirroring the C at
    /// `lg1xx_winsys.c:908`. A zero handle returns -1 before the ioctl (C
    /// `:896`), indistinguishable from the rejection on `/dev/null`. The
    /// success arm, `ph.fd`, lands at the P7 parity harness. Negative control:
    /// returning `ph.fd` (0, unwritten) instead of -1 fails the assert.
    #[test]
    fn export_fd_returns_minus_one_on_rejection() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        assert_eq!(bo.export_fd(), -1);
    }

    /// On `/dev/null` the core `PRIME_FD_TO_HANDLE` ioctl is rejected, so
    /// `import_fd` returns the `io::Error`, mirroring the C NULL return at
    /// `lg1xx_winsys.c:922`. Negative control: dropping the `?` on the ioctl
    /// makes the import return Ok with a zero handle, failing the `is_err` assert.
    #[test]
    fn import_fd_rejects_when_the_prime_ioctl_is_rejected() {
        let device = Arc::new(null_device());
        let result = Bo::import_fd(device, 42);
        assert!(result.is_err());
    }

    /// A zero handle returns `-EINVAL` before the ioctl, mirroring the C guard
    /// at `lg1xx_winsys.c:1021`. Negative control: dropping the guard reaches
    /// the `GEM_METADATA` ioctl, which `/dev/null` rejects with ENOTTY, failing
    /// the EINVAL assert.
    #[test]
    fn get_tiling_returns_einval_for_a_zero_handle() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0);
        let mut tiling = 0xdead;
        assert_eq!(bo.get_tiling(&mut tiling), -Errno::INVAL.raw_os_error());
        // The out pointer is untouched, matching the C returning before the write.
        assert_eq!(tiling, 0xdead);
    }

    /// On `/dev/null` the gsgpu `GEM_METADATA` ioctl is rejected, so
    /// `get_tiling` maps the ioctl `Err` to `-errno`, mirroring the C at
    /// `lg1xx_winsys.c:1029`. The success arm writes `md.data.tiling_info`,
    /// landing at the P7 parity harness. Negative control: returning 0 instead
    /// of `-errno` fails the assert.
    #[test]
    fn get_tiling_reports_minus_errno_when_the_ioctl_is_rejected() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(device, 0x1234);
        let mut tiling = 0xdead;
        assert_eq!(bo.get_tiling(&mut tiling), -Errno::NOTTY.raw_os_error());
        assert_eq!(tiling, 0xdead);
    }

    /// `lg1xx_bo_reference` moves a Bo reference into `dst`, replacing the old,
    /// which the `Arc` drop destroys, mirroring the C refcount dance at
    /// `lg1xx_winsys.c:613`. The old Bo holds a va, so its drop returns the va
    /// to the manager under `LG1XX_VA_FREE`, which the live count shows.
    /// Negative control: a reference that did not replace the old, or that kept
    /// the old alive, fails the handle or live-count assert.
    #[test]
    fn bo_reference_replaces_and_drops_the_old() {
        let _knob = VA_FREE_KNOB.lock().expect("VA_FREE_KNOB not poisoned");
        // SAFETY: set_var races a concurrent var_os, test-only, accepted.
        unsafe { std::env::set_var("LG1XX_VA_FREE", "1") };
        let device = Arc::new(null_device());
        let va = device.with_vamgr(|m| m.alloc(4096));
        assert_eq!(va, 0x1_0000_0000);
        let mut old = Bo::from_handle(Arc::clone(&device), 0x1111);
        {
            let b = Arc::get_mut(&mut old).expect("unique bo");
            b.va = va;
        }
        let new = Bo::from_handle(Arc::clone(&device), 0x2222);
        let mut dst = Some(old);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 1);
        lg1xx_bo_reference(&mut dst, Some(new));
        // The old Bo was dropped, returning its va, and dst now holds the new Bo.
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);
        assert_eq!(dst.as_ref().unwrap().handle(), 0x2222);
        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_VA_FREE") };
    }

    /// `lg1xx_bo_reference` with a `None` src stores `None` and drops the old,
    /// mirroring the C `!src` arm at `lg1xx_winsys.c:620`. The old Bo holds a
    /// va, so its drop returns the va, which the live count shows. Negative
    /// control: a reference that kept the old alive fails the live-count assert.
    #[test]
    fn bo_reference_stores_none_and_drops_the_old() {
        let _knob = VA_FREE_KNOB.lock().expect("VA_FREE_KNOB not poisoned");
        // SAFETY: set_var races a concurrent var_os, test-only, accepted.
        unsafe { std::env::set_var("LG1XX_VA_FREE", "1") };
        let device = Arc::new(null_device());
        let va = device.with_vamgr(|m| m.alloc(4096));
        let mut old = Bo::from_handle(Arc::clone(&device), 0x1111);
        {
            let b = Arc::get_mut(&mut old).expect("unique bo");
            b.va = va;
        }
        let mut dst = Some(old);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 1);
        lg1xx_bo_reference(&mut dst, None);
        assert!(dst.is_none());
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);
        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_VA_FREE") };
    }

    /// The C `old == src` early return (`lg1xx_winsys.c:617`) is the `Arc`
    /// `ptr_eq` check: re-storing the same Bo leaves `dst` untouched, no refcount
    /// dance. The early return is an optimization, unobservable in the final
    /// state, so this test is weak: it pins that the path does not corrupt
    /// `dst`. Negative control: a reference that replaced `dst` with a different
    /// Bo fails the `ptr_eq` assert.
    #[test]
    fn bo_reference_self_assign_keeps_the_same_bo() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        let mut dst = Some(Arc::clone(&bo));
        let src = Arc::clone(&bo);
        lg1xx_bo_reference(&mut dst, Some(src));
        assert!(Arc::ptr_eq(dst.as_ref().unwrap(), &bo));
        assert_eq!(dst.as_ref().unwrap().handle(), 0x1234);
    }
}
