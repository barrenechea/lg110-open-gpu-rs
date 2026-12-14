//! The buffer object.
//!
//! This module ports the C `struct lg1xx_bo` buffer layer
//! (`lg1xx_winsys.c:541`), the GEM buffer object that owns a GEM handle and
//! the device it was created on. It ports `lg1xx_bo_create` (`:551`),
//! `lg1xx_bo_from_handle` (`:970`), `lg1xx_bo_handle` (`:630`),
//! `lg1xx_bo_size` (`:636`), `lg1xx_bo_winsys` (`:642`), `lg1xx_bo_va`
//! (`:809`) and `lg1xx_bo_query_info` (`:990`).
//!
//! Unit 15c lands the buffer object core: the GEM create and the handle wrap,
//! the accessors and the creation-info query. The CPU mapping lands with the
//! `BoMapping` slice, the GPU VA mapping with a later slice, and the destroy,
//! the reference, the wait-idle, the metadata and the prime export/import with
//! later slices. The create-failure `fprintf` (`lg1xx_winsys.c:577`) lands with
//! the log sink at P7 (`RUST_PORT.md` 6.5).

use core::mem;

use std::sync::Arc;

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_GEM_CREATE, DRM_IOCTL_GSGPU_GEM_OP, GSGPU_GEM_OP_GET_GEM_CREATE_INFO,
    GemCreate, GemCreateIn, GemOp,
};
use rustix::io::Errno;

use crate::device::Device;
use crate::ioctl::lg1xx_ioctl;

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

/// The buffer object: owns a GEM handle and the device it was created on.
///
/// Subset mirror of the C `struct lg1xx_bo` (`lg1xx_winsys.c:541`) reduced to
/// the fields this slice ports. The `map` field, the CPU mapping, lands with
/// the `BoMapping` slice, and the `refcnt` is replaced by `Arc`.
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
    /// The GPU VA if mapped, 0 if not (`lg1xx_winsys.c:546`). Raw `u64`,
    /// joining the planned `GpuVa` newtype in `RUST_PORT.md` 5.2.
    va: u64,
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
        // matching the `lg1xx_ioctl` contract.
        unsafe {
            lg1xx_ioctl(
                &device.fd,
                DRM_IOCTL_GSGPU_GEM_CREATE,
                core::ptr::from_mut(&mut create).cast::<core::ffi::c_void>(),
            )?;
        }

        // SAFETY: the GEM create ioctl wrote the handle into the union's `out`
        // arm, so reading it is safe.
        let handle = unsafe { create.out.handle };

        Ok(Arc::new(Bo {
            device,
            handle,
            size,
            va: 0,
        }))
    }

    /// Mirror of the C `lg1xx_bo_from_handle` (`lg1xx_winsys.c:970`): wrap an
    /// already-valid GEM handle as a BO without a GEM create. The C zeroes the
    /// struct (`:972`), so the size and the VA start at 0.
    #[must_use]
    pub fn from_handle(device: Arc<Device>, handle: u32) -> Arc<Bo> {
        Arc::new(Bo {
            device,
            handle,
            size: 0,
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
    pub fn winsys(&self) -> &Device {
        &self.device
    }

    /// Mirror of the C `lg1xx_bo_va` (`lg1xx_winsys.c:809`): the GPU VA if
    /// mapped, 0 if the BO is not VA-mapped. The C returns 0 for a `NULL` bo.
    /// The Rust bo is owned, so the NULL arm lives in the caller's `Option<Bo>`.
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
    /// fails its assert. The winsys assert is weak: it fails only if
    /// `from_handle` stored a different device.
    #[test]
    fn bo_from_handle_wraps_the_handle_and_the_accessors() {
        let device = Arc::new(null_device());
        let bo = Bo::from_handle(Arc::clone(&device), 0x1234);
        assert_eq!(bo.handle(), 0x1234);
        assert_eq!(bo.size(), 0);
        assert_eq!(bo.va(), 0);
        assert_eq!(bo.winsys().fd(), device.fd());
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
}
