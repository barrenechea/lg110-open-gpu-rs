//! The context object: the C `struct lg1xx_ctx` (`lg1xx_winsys.c:1055`) and
//! its create, destroy and accessor functions.
//!
//! The context owns the shared submission resources the C builds once per
//! context: the fence BO, the GFX ring BO and the DMA ring BO. The C `ws`
//! pointer becomes the `Arc<Device>`, and the `struct lg1xx_bo *` fields become
//! owned `Arc<Bo>` objects carrying the BO `refcnt` (`lg1xx_winsys.c:547`). The
//! `bo_list_handle` and `global_bos` fields and the bo-list functions land
//! with the next unit, so this module ports the context core only.
//!
//! The C diagnostics (the `fprintf` at `lg1xx_winsys.c:1098` and `:1149`) land
//! with the log sink at P7.

use core::ffi::c_void;
use core::mem;
use std::sync::Arc;

use rustix::io::Errno;

use lg1xx_uapi::{
    Ctx as CtxIoctl, DRM_IOCTL_GSGPU_CTX, GSGPU_CTX_OP_ALLOC_CTX, GSGPU_CTX_OP_FREE_CTX,
    GSGPU_CTX_PRIORITY_NORMAL, GSGPU_GEM_DOMAIN_GTT, GSGPU_VM_PAGE_EXECUTABLE,
    GSGPU_VM_PAGE_READABLE,
};

use crate::bo::Bo;
use crate::device::Device;
use crate::ioctl::lg1xx_ioctl;

/// Ring BO size, the C `LG1XX_RING_SIZE` (`lg1xx_winsys.c:1042`). The ring BO
/// must be at least 64 KiB (§75) and the closed stack uses 192 KiB.
const RING_SIZE: u64 = 196_608;
/// Shared fence BO size, the C `LG1XX_FENCE_SZ` (`lg1xx_winsys.c:1043`).
const FENCE_SZ: u64 = 16_384;
/// Fixed GFX ring VA, the C `LG1XX_RING_GFX_VA` (`lg1xx_winsys.c:1052`).
const RING_GFX_VA: u64 = 0x1_0106_0000;
/// Fixed DMA ring VA, the C `LG1XX_RING_DMA_VA` (`lg1xx_winsys.c:1053`).
const RING_DMA_VA: u64 = 0x1_0109_0000;

/// The context: the C `struct lg1xx_ctx` (`lg1xx_winsys.c:1055`) reduced to the
/// fields the context core covers. The `device` is the C `ws` (`:1056`), the
/// `ctx_id` the C `ctx_id` (`:1057`), and the three BO fields the C
/// `fence_bo`, `ring_gfx_bo` and `ring_dma_bo` (`:1059` to `:1063`) as owned
/// `Arc<Bo>` objects. The `ring_gfx_va` and `ring_dma_va` are the C
/// `ring_gfx_va` and `ring_dma_va` (`:1061`, `:1063`). The `bo_list_handle`
/// and `global_bos` (`:1064` to `:1066`) land with the bo-list unit.
#[derive(Debug)]
#[expect(
    dead_code,
    reason = "the submit and fence slices read the fence and ring BOs later in unit 15"
)]
pub struct Ctx {
    device: Arc<Device>,
    #[expect(
        clippy::struct_field_names,
        reason = "the C field is ctx_id at lg1xx_winsys.c:1057"
    )]
    ctx_id: u32,
    fence_bo: Arc<Bo>,
    ring_gfx_bo: Arc<Bo>,
    ring_gfx_va: u64,
    ring_dma_bo: Arc<Bo>,
    ring_dma_va: u64,
}

impl Ctx {
    /// Mirror of the C `lg1xx_ctx_create` (`lg1xx_winsys.c:1081`): allocate the
    /// kernel context with `CTX(ALLOC_CTX)` at normal priority, then build the
    /// shared fence BO and the two ring BOs. The C returns NULL on any failure.
    /// The port returns `Err`.
    ///
    /// The C zeroes the union (`:1085`) and sets only `op` and `priority`
    /// (`:1093` to `:1094`), so the port zeroes it and sets the same two. The C
    /// reads the ctx id from the alloc arm (`:1103`). The fence BO is created,
    /// mapped and zeroed (`:1106` to `:1112`). The two ring BOs are created and
    /// VA-mapped at their fixed VAs through `ctx_ring_va`, or at first-fit VAs
    /// when `skip_fixed_va` (`:1121` to `:1147`).
    ///
    /// On a failure after the ctx id is assigned the C runs `lg1xx_ctx_destroy`
    /// (`goto fail`, `:1154` to `:1156`), which frees the kernel context before
    /// the BOs. The port drops the BOs inside `build` as it returns `Err` and
    /// then frees the context in the error arm, the reverse of the C order. The
    /// unconditional return of the ring VA reservations lives in the Drop, so a
    /// failed create does not return them. The Bo `va_unmap` knob free covers
    /// them only under the knob, a watch item.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the CTX alloc, a GEM create, a GEM mmap or a `GEM_VA`
    /// map fails, matching the C NULL return.
    pub fn create(device: &Arc<Device>, skip_fixed_va: bool) -> std::io::Result<Ctx> {
        // SAFETY: CtxIoctl is a union of zeroable integer fields, so the zeroed
        // value is valid, matching the C `= {0}` at lg1xx_winsys.c:1085.
        let mut arg = unsafe { mem::zeroed::<CtxIoctl>() };
        arg.r#in.op = GSGPU_CTX_OP_ALLOC_CTX;
        arg.r#in.priority = GSGPU_CTX_PRIORITY_NORMAL;

        // SAFETY: the request matches the gsgpu CTX numbering and the argument
        // pointer is a live Ctx the kernel reads and writes, matching the
        // lg1xx_ioctl contract.
        unsafe {
            lg1xx_ioctl(
                &device.fd,
                DRM_IOCTL_GSGPU_CTX,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )?;
        }

        // SAFETY: the CTX alloc ioctl wrote the result into the union, so the
        // out arm read is safe, matching the C read at lg1xx_winsys.c:1103.
        let out = unsafe { arg.out };
        // SAFETY: the alloc arm holds the CtxOutAlloc the kernel filled, so the
        // ctx id read is safe.
        let ctx_id = unsafe { out.alloc.ctx_id };

        match build(device, ctx_id, skip_fixed_va) {
            Ok(ctx) => Ok(ctx),
            // The C goto fail at lg1xx_winsys.c:1155 runs lg1xx_ctx_destroy,
            // which frees the kernel context before the BOs. The BOs are locals
            // of build, so they drop as build returns Err and this arm then frees
            // the context, the reverse of the C order, harmless because the
            // FREE_CTX and the BO GEM_CLOSE ioctls are independent.
            Err(e) => {
                free_ctx(device, ctx_id);
                Err(e)
            }
        }
    }

    /// Mirror of the C `lg1xx_ctx_id` (`lg1xx_winsys.c:1206`): the kernel
    /// context id. The C dereferences without a NULL guard, the caller
    /// `lg1xx_fence_create` guards it at `:1354`, and the Rust reference carries
    /// the non-null guarantee.
    #[must_use]
    pub fn ctx_id(&self) -> u32 {
        self.ctx_id
    }

    /// Mirror of the C `lg1xx_ctx_winsys` (`lg1xx_winsys.c:1212`): the device
    /// the context lives on. The C dereferences without a NULL guard, the caller
    /// `lg1xx_fence_create` guards it at `:1353`, and the Rust reference carries
    /// the non-null guarantee.
    #[must_use]
    pub fn winsys(&self) -> &Device {
        &self.device
    }
}

/// Borrow the sole-owner Bo mutably. `Bo::create` returns the only `Arc`
/// owner, so the `None` arm carries the state the sole-owner invariant rules out.
fn bo_mut(bo: &mut Arc<Bo>) -> std::io::Result<&mut Bo> {
    // INFALLIBLE: Bo::create returned the sole Arc owner, so get_mut yields Some.
    match Arc::get_mut(bo) {
        Some(bo) => Ok(bo),
        None => Err(std::io::Error::from(Errno::INVAL)),
    }
}

/// Build the fence BO and the two ring BOs, mirroring the C block at
/// `lg1xx_winsys.c:1105` to `:1147`. The C `goto fail` on any failure runs
/// `lg1xx_ctx_destroy`. The port returns `Err` and the caller frees the context.
fn build(device: &Arc<Device>, ctx_id: u32, skip_fixed_va: bool) -> std::io::Result<Ctx> {
    // The C creates the fence BO at lg1xx_winsys.c:1106, maps it at :1110 and
    // zeroes it at :1112. The Rust Bo::map caches the mapping, so the pointer
    // is the cached region and the zero write covers its full length.
    let mut fence_bo = Bo::create(Arc::clone(device), FENCE_SZ, 0, GSGPU_GEM_DOMAIN_GTT, 0)?;
    {
        let bo = bo_mut(&mut fence_bo)?;
        let ptr = bo.map()?;
        let len = usize::try_from(FENCE_SZ).map_err(|_| std::io::Error::from(Errno::INVAL))?;
        // SAFETY: ptr is a live FENCE_SZ-byte CPU mapping, so writing zeros over
        // it in place is valid, matching the C memset at lg1xx_winsys.c:1112.
        unsafe { core::ptr::write_bytes(ptr, 0, len) };
    }

    // The C creates the GFX ring BO at lg1xx_winsys.c:1121 and VA-maps it at
    // :1125 to the fixed VA through lg1xx_ctx_ring_va, or to a first-fit VA
    // when skip_fixed_va. The Rust va_map returns the mapped VA.
    let mut ring_gfx_bo = Bo::create(Arc::clone(device), RING_SIZE, 0, GSGPU_GEM_DOMAIN_GTT, 0)?;
    let gfx_base = if skip_fixed_va {
        device.va_alloc(RING_SIZE)
    } else {
        ctx_ring_va(device, RING_GFX_VA)
    };
    let ring_gfx_va = {
        let bo = bo_mut(&mut ring_gfx_bo)?;
        bo.va_map(
            gfx_base,
            0,
            RING_SIZE,
            GSGPU_VM_PAGE_READABLE | GSGPU_VM_PAGE_EXECUTABLE,
        )?
    };

    // The C creates the DMA ring BO at lg1xx_winsys.c:1135 and VA-maps it at
    // :1139 the same way.
    let mut ring_dma_bo = Bo::create(Arc::clone(device), RING_SIZE, 0, GSGPU_GEM_DOMAIN_GTT, 0)?;
    let dma_base = if skip_fixed_va {
        device.va_alloc(RING_SIZE)
    } else {
        ctx_ring_va(device, RING_DMA_VA)
    };
    let ring_dma_va = {
        let bo = bo_mut(&mut ring_dma_bo)?;
        bo.va_map(
            dma_base,
            0,
            RING_SIZE,
            GSGPU_VM_PAGE_READABLE | GSGPU_VM_PAGE_EXECUTABLE,
        )?
    };

    Ok(Ctx {
        device: Arc::clone(device),
        ctx_id,
        fence_bo,
        ring_gfx_bo,
        ring_gfx_va,
        ring_dma_bo,
        ring_dma_va,
    })
}

/// Mirror of the C `lg1xx_ctx_ring_va` (`lg1xx_winsys.c:1071`): reserve the
/// fixed VA so the ring BO lands at the M0b recipe position, and fall back to a
/// first-fit alloc when the reserve returns zero, so multi-context and test
/// scenarios still load.
fn ctx_ring_va(device: &Device, fixed_va: u64) -> u64 {
    let va = device.va_reserve(fixed_va, RING_SIZE);
    if va != 0 {
        return va;
    }
    device.va_alloc(RING_SIZE)
}

/// Mirror of the C `lg1xx_ctx_destroy` context-free block (`lg1xx_winsys.c:1169`
/// to `:1171`): fire `CTX(FREE_CTX)` for the ctx id and discard the result. The
/// C drops the result, so the port drops it.
fn free_ctx(device: &Device, ctx_id: u32) {
    // SAFETY: CtxIoctl is a union of zeroable integer fields, so the zeroed
    // value is valid, matching the C `= {0}` at lg1xx_winsys.c:1162.
    let mut arg = unsafe { mem::zeroed::<CtxIoctl>() };
    arg.r#in.op = GSGPU_CTX_OP_FREE_CTX;
    arg.r#in.ctx_id = ctx_id;

    // SAFETY: the request matches the gsgpu CTX numbering and the argument
    // pointer is a live Ctx the kernel reads, matching the lg1xx_ioctl contract.
    let _ = unsafe {
        lg1xx_ioctl(
            &device.fd,
            DRM_IOCTL_GSGPU_CTX,
            core::ptr::from_mut(&mut arg).cast::<c_void>(),
        )
    };
}

/// The release path of the C `lg1xx_ctx_destroy` (`lg1xx_winsys.c:1159`). The C
/// frees the kernel context, destroys the `bo_list` and the global BOs, then
/// destroys the fence and ring BOs, returning each ring VA reservation. The
/// `bo_list` and global BO steps land with the bo-list unit. The Rust `Arc` BOs
/// drop after this method, each running the C `bo_destroy` release.
impl Drop for Ctx {
    fn drop(&mut self) {
        free_ctx(&self.device, self.ctx_id);

        // The C returns the fixed ring VA reservations at lg1xx_winsys.c:1190
        // and :1198, unconditionally, so the next context can reserve the same
        // ring VAs. The Bo va_unmap also frees under the knob and the manager
        // free is idempotent on an unknown or already-freed VA, so the free
        // beside it is safe.
        if self.ring_gfx_va != 0 {
            self.device.with_vamgr(|m| m.free(self.ring_gfx_va));
        }
        if self.ring_dma_va != 0 {
            self.device.with_vamgr(|m| m.free(self.ring_dma_va));
        }
        // The fence and ring BO fields drop after this method, each running the
        // C bo_destroy release, the va unmap under the C's own guard and the
        // GEM_CLOSE.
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

    /// Build a context on a null device with the BO fields wrapped from handles,
    /// bypassing the Ctx create, which needs the kernel CTX ioctl the null
    /// device lacks. The ring VAs are zero, so the Drop returns no reservation.
    fn null_ctx(device: &Arc<Device>, ctx_id: u32) -> Ctx {
        Ctx {
            device: Arc::clone(device),
            ctx_id,
            fence_bo: Bo::from_handle(Arc::clone(device), 0x100),
            ring_gfx_bo: Bo::from_handle(Arc::clone(device), 0x200),
            ring_gfx_va: 0,
            ring_dma_bo: Bo::from_handle(Arc::clone(device), 0x300),
            ring_dma_va: 0,
        }
    }

    /// `ctx_ring_va` reserves the fixed VA on a free window and falls back to a
    /// first-fit alloc when the reserve returns zero, matching the C
    /// `lg1xx_ctx_ring_va` (`lg1xx_winsys.c:1071`). The null device seeds the
    /// standard window, so the fixed GFX VA reserves cleanly the first time and
    /// the second reserve of the same VA fails and the fallback allocates a
    /// different VA. Negative control: dropping the fallback alloc makes the
    /// second call return 0, which fails the non-zero assert.
    #[test]
    fn ctx_ring_va_reserves_the_fixed_va_and_falls_back() {
        let device = null_device();
        let va = ctx_ring_va(&device, RING_GFX_VA);
        assert_eq!(va, RING_GFX_VA);
        let va2 = ctx_ring_va(&device, RING_GFX_VA);
        assert_ne!(va2, RING_GFX_VA);
        assert_ne!(va2, 0);
    }

    /// The `ctx_id` and winsys accessors return the context id and the device,
    /// mirroring the C `lg1xx_ctx_id` (`lg1xx_winsys.c:1206`) and
    /// `lg1xx_ctx_winsys` (`:1212`). Negative control: a wrong `ctx_id` fails the
    /// first assert. The winsys assert is weak: it fails only if the context
    /// stored a different device.
    #[test]
    fn ctx_accessors_return_the_id_and_the_device() {
        let device = Arc::new(null_device());
        let ctx = null_ctx(&device, 7);
        assert_eq!(ctx.ctx_id(), 7);
        assert_eq!(ctx.winsys().fd(), device.fd());
    }

    /// The Ctx Drop returns both fixed ring VA reservations, mirroring the C
    /// `lg1xx_ctx_destroy` reservation free (`lg1xx_winsys.c:1190` and `:1198`).
    /// The null device seeds the standard window, so the two allocs hand out the
    /// high base and the next free range and the drop releases both. The ring BO
    /// va is zero, so the Bo Drop skips its va unmap and the Ctx reservation free
    /// is the only release, independent of the knob. Negative control: dropping
    /// either Ctx reservation free leaves its interval live, failing the zero
    /// assert.
    #[test]
    fn ctx_drop_returns_the_ring_va_reservation() {
        let device = Arc::new(null_device());
        let gfx_va = device.with_vamgr(|m| m.alloc(RING_SIZE));
        let dma_va = device.with_vamgr(|m| m.alloc(RING_SIZE));
        assert_eq!(gfx_va, 0x1_0000_0000);
        assert_eq!(dma_va, 0x1_0003_0000);
        let mut ctx = null_ctx(&device, 7);
        ctx.ring_gfx_va = gfx_va;
        ctx.ring_dma_va = dma_va;
        drop(ctx);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);
    }
}
