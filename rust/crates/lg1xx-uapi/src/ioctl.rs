use crate::types::{
    BoList, Cs, Ctx, FenceToHandle, GemClose, GemCreate, GemMetadata, GemMmap, GemOp, GemUserptr,
    GemVa, GemWaitIdle, HwSema, Info, PrimeHandle, Sched, SyncobjCreate, SyncobjDestroy,
    SyncobjHandle, Vm, WaitCs, WaitFences,
};

pub const DRM_GSGPU_GEM_CREATE: u32 = 0x00;
pub const DRM_GSGPU_GEM_MMAP: u32 = 0x01;
pub const DRM_GSGPU_CTX: u32 = 0x02;
pub const DRM_GSGPU_BO_LIST: u32 = 0x03;
pub const DRM_GSGPU_CS: u32 = 0x04;
pub const DRM_GSGPU_INFO: u32 = 0x05;
pub const DRM_GSGPU_GEM_METADATA: u32 = 0x06;
pub const DRM_GSGPU_GEM_WAIT_IDLE: u32 = 0x07;
pub const DRM_GSGPU_GEM_VA: u32 = 0x08;
pub const DRM_GSGPU_WAIT_CS: u32 = 0x09;
pub const DRM_GSGPU_GEM_OP: u32 = 0x10;
pub const DRM_GSGPU_GEM_USERPTR: u32 = 0x11;
pub const DRM_GSGPU_WAIT_FENCES: u32 = 0x12;
pub const DRM_GSGPU_VM: u32 = 0x13;
pub const DRM_GSGPU_FENCE_TO_HANDLE: u32 = 0x14;
pub const DRM_GSGPU_SCHED: u32 = 0x15;
pub const DRM_GSGPU_HWSEMA_OP: u32 = 0x16;

pub const DRM_IOCTL_GSGPU_GEM_CREATE: u32 = drm_iowr::<GemCreate>(DRM_GSGPU_GEM_CREATE);
pub const DRM_IOCTL_GSGPU_GEM_MMAP: u32 = drm_iowr::<GemMmap>(DRM_GSGPU_GEM_MMAP);
pub const DRM_IOCTL_GSGPU_CTX: u32 = drm_iowr::<Ctx>(DRM_GSGPU_CTX);
pub const DRM_IOCTL_GSGPU_BO_LIST: u32 = drm_iowr::<BoList>(DRM_GSGPU_BO_LIST);
pub const DRM_IOCTL_GSGPU_CS: u32 = drm_iowr::<Cs>(DRM_GSGPU_CS);
pub const DRM_IOCTL_GSGPU_INFO: u32 = drm_iow::<Info>(DRM_GSGPU_INFO);
pub const DRM_IOCTL_GSGPU_GEM_METADATA: u32 = drm_iowr::<GemMetadata>(DRM_GSGPU_GEM_METADATA);
pub const DRM_IOCTL_GSGPU_GEM_WAIT_IDLE: u32 = drm_iowr::<GemWaitIdle>(DRM_GSGPU_GEM_WAIT_IDLE);
pub const DRM_IOCTL_GSGPU_GEM_VA: u32 = drm_iow::<GemVa>(DRM_GSGPU_GEM_VA);
pub const DRM_IOCTL_GSGPU_WAIT_CS: u32 = drm_iowr::<WaitCs>(DRM_GSGPU_WAIT_CS);
pub const DRM_IOCTL_GSGPU_GEM_OP: u32 = drm_iowr::<GemOp>(DRM_GSGPU_GEM_OP);
pub const DRM_IOCTL_GSGPU_GEM_USERPTR: u32 = drm_iowr::<GemUserptr>(DRM_GSGPU_GEM_USERPTR);
pub const DRM_IOCTL_GSGPU_WAIT_FENCES: u32 = drm_iowr::<WaitFences>(DRM_GSGPU_WAIT_FENCES);
pub const DRM_IOCTL_GSGPU_VM: u32 = drm_iowr::<Vm>(DRM_GSGPU_VM);
pub const DRM_IOCTL_GSGPU_FENCE_TO_HANDLE: u32 =
    drm_iowr::<FenceToHandle>(DRM_GSGPU_FENCE_TO_HANDLE);
pub const DRM_IOCTL_GSGPU_SCHED: u32 = drm_iow::<Sched>(DRM_GSGPU_SCHED);
pub const DRM_IOCTL_GSGPU_HWSEMA_OP: u32 = drm_iowr::<HwSema>(DRM_GSGPU_HWSEMA_OP);

/// The core DRM `DRM_IOCTL_GEM_CLOSE` (`bridge/libdrm-gsgpu/include/drm/drm.h:1116`),
/// `DRM_IOW(0x09, struct drm_gem_close)`. The core DRM ioctls sit below
/// `DRM_COMMAND_BASE`, so this uses `ioc_core`, not `ioc`.
pub const DRM_IOCTL_GEM_CLOSE: u32 = ioc_core::<GemClose>(IOC_WRITE, 0x09);

/// The core DRM syncobj ioctls (`bridge/libdrm-gsgpu/include/drm/drm.h:1272` to
/// `:1275`), `DRM_IOWR(0xBF..0xC2, ...)`. The DRM core registers them because the
/// loonggpu driver sets `DRIVER_SYNCOBJ` in its driver features (`loonggpu_drv.c`),
/// and they are the bridge the `SYNCOBJ_IN/OUT` GPU-wait path needs for
/// cross-process sync. The C defines them with a raw nr and no `DRM_COMMAND_BASE`,
/// so these use `ioc_core`, not `ioc`, the core-ioctl encoding the `ioc_core` doc
/// describes. The driver-private range is `[DRM_COMMAND_BASE, DRM_COMMAND_END)`,
/// `0x40` to `0x9f` (`drm.h:1368` to `:1369`), and these nr sit above it in the
/// generic range that restarts at `0xA0` (`drm.h:1362` to `:1363`).
/// `HANDLE_TO_FD` and `FD_TO_HANDLE` share the `drm_syncobj_handle` struct, the
/// two directions of one struct.
pub const DRM_IOCTL_SYNCOBJ_CREATE: u32 = ioc_core::<SyncobjCreate>(IOC_READ | IOC_WRITE, 0xbf);
pub const DRM_IOCTL_SYNCOBJ_DESTROY: u32 = ioc_core::<SyncobjDestroy>(IOC_READ | IOC_WRITE, 0xc0);
pub const DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD: u32 =
    ioc_core::<SyncobjHandle>(IOC_READ | IOC_WRITE, 0xc1);
pub const DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE: u32 =
    ioc_core::<SyncobjHandle>(IOC_READ | IOC_WRITE, 0xc2);

/// The core DRM prime ioctls (`bridge/libdrm-gsgpu/include/drm/drm.h:1168` and
/// `:1187`), `DRM_IOWR(0x2d, struct drm_prime_handle)` and
/// `DRM_IOWR(0x2e, struct drm_prime_handle)`. The DRM core registers them, the
/// gsgpu driver hooks the prime import via `gem_prime_import_sg_table`
/// (`gsgpu_drv.c:695`), and the export is the core's, so the Bo prime path uses
/// them for the dmabuf export and import (`lg1xx_winsys.c:899`). They sit below
/// `DRM_COMMAND_BASE`, so these use `ioc_core`, not `ioc`, the core-ioctl
/// encoding the `ioc_core` doc describes.
pub const DRM_IOCTL_PRIME_HANDLE_TO_FD: u32 = ioc_core::<PrimeHandle>(IOC_READ | IOC_WRITE, 0x2d);
pub const DRM_IOCTL_PRIME_FD_TO_HANDLE: u32 = ioc_core::<PrimeHandle>(IOC_READ | IOC_WRITE, 0x2e);

const DRM_IOCTL_BASE: u32 = 0x64;
const DRM_COMMAND_BASE: u32 = 0x40;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const IOC_SIZE_LIMIT: usize = 1 << 14;

const fn drm_iow<T>(nr: u32) -> u32 {
    ioc::<T>(IOC_WRITE, nr)
}

const fn drm_iowr<T>(nr: u32) -> u32 {
    ioc::<T>(IOC_READ | IOC_WRITE, nr)
}

const fn ioc<T>(dir: u32, nr: u32) -> u32 {
    ioc_core::<T>(dir, DRM_COMMAND_BASE + nr)
}

/// Core DRM ioctl encoding (`drm.h`). The core ioctls, unlike the gsgpu driver
/// ioctls, do not add `DRM_COMMAND_BASE` to the nr, so this omits it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "const fn cannot use TryFrom, and the assert bounds the size to 14 bits"
)]
const fn ioc_core<T>(dir: u32, nr: u32) -> u32 {
    let size = size_of::<T>();
    assert!(size < IOC_SIZE_LIMIT);
    (dir << 30) | ((size as u32) << 16) | (DRM_IOCTL_BASE << 8) | nr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gem_create_matches_the_amdgpu_number_it_was_derived_from() {
        let expected_amdgpu_gem_create = 0xc020_6440;

        let actual = DRM_IOCTL_GSGPU_GEM_CREATE;

        assert_eq!(actual, expected_amdgpu_gem_create);
    }

    /// The core `DRM_IOCTL_GEM_CLOSE` is `DRM_IOW(0x09, drm_gem_close)`, which on
    /// the asm-generic encoding is `0x4008_6409`, and `drm_gem_close` is two u32
    /// (`drm.h:601`). Negative control: using `ioc` instead of `ioc_core`
    /// adds `DRM_COMMAND_BASE`, giving `0x4008_6449`, which fails the number.
    #[test]
    fn gem_close_matches_the_core_drm_number_and_layout() {
        assert_eq!(DRM_IOCTL_GEM_CLOSE, 0x4008_6409);
        assert_eq!(size_of::<GemClose>(), 8);
    }

    /// The core prime ioctls are `DRM_IOWR(0x2d/0x2e, drm_prime_handle)`, which
    /// on the asm-generic encoding are `0xC00C_642D` and `0xC00C_642E`, and
    /// `drm_prime_handle` is three i32/u32 (`drm.h:926`). Negative control:
    /// using `ioc` instead of `ioc_core` adds `DRM_COMMAND_BASE`, giving
    /// `0xC00C_646D` and `0xC00C_646E`, which fail the numbers, and using a
    /// two-i32 struct fails the size.
    #[test]
    fn prime_ioctls_match_the_core_drm_numbers_and_layout() {
        assert_eq!(DRM_IOCTL_PRIME_HANDLE_TO_FD, 0xc00c_642d);
        assert_eq!(DRM_IOCTL_PRIME_FD_TO_HANDLE, 0xc00c_642e);
        assert_eq!(size_of::<PrimeHandle>(), 12);
    }
}
