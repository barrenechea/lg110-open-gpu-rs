//! The context object: the C `struct lg1xx_ctx` (`lg1xx_winsys.c:1055`) and
//! its create, destroy and accessor functions.
//!
//! The context owns the shared submission resources the C builds once per
//! context: the fence BO, the GFX ring BO and the DMA ring BO. The C `ws`
//! pointer becomes the `Arc<Device>`, and the `struct lg1xx_bo *` fields become
//! owned `Arc<Bo>` objects carrying the BO `refcnt` (`lg1xx_winsys.c:547`). The
//! `bo_list_handle` and `global_bos` fields and the bo-list functions land
//! with this unit, so this module ports the context core and the bo-list group.
//!
//! The C diagnostics (the `fprintf` at `lg1xx_winsys.c:1098` and `:1149`) print
//! through the log sink (unit 16f).

use core::ffi::c_void;
use core::mem;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rustix::io::Errno;

use lg1xx_uapi::{
    BoList, BoListEntry, Ctx as CtxIoctl, DRM_IOCTL_GSGPU_BO_LIST, DRM_IOCTL_GSGPU_CTX,
    GSGPU_BO_LIST_OP_CREATE, GSGPU_BO_LIST_OP_DESTROY, GSGPU_BO_LIST_OP_UPDATE,
    GSGPU_CTX_OP_ALLOC_CTX, GSGPU_CTX_OP_FREE_CTX, GSGPU_CTX_PRIORITY_NORMAL, GSGPU_GEM_DOMAIN_GTT,
    GSGPU_VM_PAGE_EXECUTABLE, GSGPU_VM_PAGE_READABLE,
};

use crate::bo::Bo;
use crate::device::Device;
use crate::ioctl::lg1xx_ioctl;

/// Ring BO size, the C `LG1XX_RING_SIZE` (`lg1xx_winsys.c:1042`). The ring BO
/// must be at least 64 KiB (§75) and the closed stack uses 192 KiB. The command
/// stream memsets this length over the ring map at `lg1xx_winsys.c:1772` and
/// `:1835`, so it is the one owner of the value.
pub(crate) const RING_SIZE: u64 = 196_608;
/// Shared fence BO size, the C `LG1XX_FENCE_SZ` (`lg1xx_winsys.c:1043`). The
/// command stream reads the fence value over this map at `lg1xx_winsys.c:1866`,
/// so it is the one owner of the value.
pub(crate) const FENCE_SZ: u64 = 16_384;
/// Fixed GFX ring VA, the C `LG1XX_RING_GFX_VA` (`lg1xx_winsys.c:1052`).
const RING_GFX_VA: u64 = 0x1_0106_0000;
/// Fixed DMA ring VA, the C `LG1XX_RING_DMA_VA` (`lg1xx_winsys.c:1053`).
const RING_DMA_VA: u64 = 0x1_0109_0000;
/// Max shared BOs per context, the C `LG1XX_CTX_MAX_BOS` (`lg1xx_winsys.c:1044`).
/// `pub(crate)` so the submit core sizes its residency entry array from this owner
/// and the command-stream owner together, the C `LG1XX_CTX_MAX_BOS +
/// LG1XX_MAX_BOS + 3` at `lg1xx_winsys.c:1893`.
pub(crate) const MAX_BOS: usize = 32;

/// The context: the C `struct lg1xx_ctx` (`lg1xx_winsys.c:1055`) reduced to the
/// fields the context core and the bo-list unit cover. The `device` is the C
/// `ws` (`:1056`), the `ctx_id` the C `ctx_id` (`:1057`), and the three BO
/// fields the C `fence_bo`, `ring_gfx_bo` and `ring_dma_bo` (`:1059` to `:1063`)
/// as owned `Arc<Bo>` objects. The `ring_gfx_va` and `ring_dma_va` are the C
/// `ring_gfx_va` and `ring_dma_va` (`:1061`, `:1063`). The `bo_list_handle` is
/// the C `bo_list_handle` (`:1064`), and the `global_bos` is the C
/// `global_bos` and `global_num_bos` (`:1065` to `:1066`) as a `Vec`, whose
/// length is the C count.
#[derive(Debug)]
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
    /// The shared bo-list handle, the C `bo_list_handle` (`lg1xx_winsys.c:1064`).
    /// Zero until the first `BO_LIST(CREATE)`. An atomic so the submit core can
    /// CREATE it once and UPDATE it on later submits through the shared
    /// `Arc<Ctx>` the command stream and the submit container both hold, the C
    /// mutating the plain field through its borrowed ctx pointer. `Relaxed`
    /// ordering matches the C single-process winsys with no lock (`:210` to
    /// `:211`), and the CREATE-once / UPDATE-per-submit sequence is not
    /// atomic as a whole, the same race the C has.
    bo_list_handle: AtomicU32,
    global_bos: Vec<Arc<Bo>>,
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
        // lg1xx_ioctl contract. The C prints the `fprintf` diagnostic
        // (`lg1xx_winsys.c:1098`) on the failure branch, so the port prints it
        // through the log sink before returning the error.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &device.fd,
                DRM_IOCTL_GSGPU_CTX,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: CTX(ALLOC) failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return Err(errno.into());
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

    /// The device `Arc`, the shared handle the C `ws` field (`lg1xx_winsys.c:1056`)
    /// holds. `winsys` above mirrors the C accessor `lg1xx_ctx_winsys` and hands
    /// the borrowed device, while this hands the `Arc` so the fence create clones
    /// the shared device at `lg1xx_winsys.c:1353`, the C `f->ws = ctx->ws` shared
    /// pointer.
    pub(crate) fn device(&self) -> &Arc<Device> {
        &self.device
    }

    /// Mirror of the C `lg1xx_ctx_bo_list_add` (`lg1xx_winsys.c:1220`): register
    /// the BO into the context's shared bo-list set, dedup by BO identity, capped
    /// at `LG1XX_CTX_MAX_BOS`. The C increments the BO refcnt, the `Arc` clone
    /// does. The C NULL guards on ctx and bo are carried by the reference types.
    pub fn bo_list_add(&mut self, bo: &Arc<Bo>) {
        for existing in &self.global_bos {
            if Arc::ptr_eq(existing, bo) {
                return;
            }
        }
        if self.global_bos.len() >= MAX_BOS {
            return;
        }
        self.global_bos.push(Arc::clone(bo));
    }

    /// Mirror of the C `lg1xx_ctx_bo_list_create` (`lg1xx_winsys.c:1316`): build
    /// the shared bo-list from the shared ring and fence BOs and the registered
    /// global BOs and CREATE it once. The C returns the existing handle when one
    /// is set and 0 on a NULL ctx or an empty list, the port returns the existing
    /// handle and 0, the NULL guard carried by the reference type.
    pub fn bo_list_create(&mut self) -> u32 {
        let handle = self.bo_list_handle.load(Ordering::Relaxed);
        if handle != 0 {
            return handle;
        }
        let mut entries = [BoListEntry::default(); MAX_BOS + 3];
        let n = self.build_bo_list(&[], &mut entries);
        if n == 0 {
            return 0;
        }
        self.bo_list_apply(&mut entries[..n])
    }

    /// Mirror of the C-static `lg1xx_ctx_build_bo_list` (`lg1xx_winsys.c:1257`):
    /// build the residency entry array from the shared ring and fence BOs, the
    /// registered global BOs and the per-submit BOs, dedup by handle. The C guards
    /// each ring and fence BO pointer (`:1264` to `:1272`) and each per-submit BO
    /// pointer (`if (bos[i])` at `:1277`). The owned `Arc<Bo>` fields and the
    /// `&[Arc<Bo>]` slice are always present and non-null, so every guard
    /// collapses and the slice length carries the C `max` parameter. The submit
    /// core reaches this through the shared `Arc<Ctx>`, so it is `pub(crate)`.
    /// Returns the entry count.
    pub(crate) fn build_bo_list(&self, bos: &[Arc<Bo>], entries: &mut [BoListEntry]) -> usize {
        let mut n = 0;
        bo_list_add_handle(entries, &mut n, self.ring_gfx_bo.handle());
        bo_list_add_handle(entries, &mut n, self.ring_dma_bo.handle());
        bo_list_add_handle(entries, &mut n, self.fence_bo.handle());
        for bo in &self.global_bos {
            bo_list_add_handle(entries, &mut n, bo.handle());
        }
        for bo in bos {
            bo_list_add_handle(entries, &mut n, bo.handle());
        }
        n
    }

    /// Mirror of the C-static `lg1xx_ctx_bo_list_apply` (`lg1xx_winsys.c:1287`):
    /// CREATE the shared bo-list once or UPDATE it on a later submit, firing the
    /// `BO_LIST` ioctl. The kernel UPDATE replaces the list in place, so the handle
    /// stays and the port CREATEs once. The C drops the result on failure, prints
    /// the `fprintf` diagnostic (`:1304`) through the log sink and returns 0, the
    /// port does. The C mutates the plain `bo_list_handle` field through its borrowed ctx
    /// pointer. The port mutates the atomic through `&self` so the submit core can
    /// reach it through the shared `Arc<Ctx>`, and is `pub(crate)` for that reach.
    #[expect(
        clippy::as_conversions,
        reason = "the kernel uapi BoList stores the entry pointer as u64"
    )]
    pub(crate) fn bo_list_apply(&self, entries: &mut [BoListEntry]) -> u32 {
        // SAFETY: BoList is a union of zeroable integer fields, so the zeroed
        // value is valid, matching the C `= {0}` at lg1xx_winsys.c:1291.
        let mut bl = unsafe { mem::zeroed::<BoList>() };
        let handle = self.bo_list_handle.load(Ordering::Relaxed);
        bl.r#in.operation = if handle != 0 {
            GSGPU_BO_LIST_OP_UPDATE
        } else {
            GSGPU_BO_LIST_OP_CREATE
        };
        bl.r#in.list_handle = handle;
        // INFALLIBLE: the entry count is at most MAX_BOS + 3, far below u32::MAX.
        bl.r#in.bo_number = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        // INFALLIBLE: BoListEntry is 8 bytes, far below u32::MAX.
        bl.r#in.bo_info_size = u32::try_from(size_of::<BoListEntry>()).unwrap_or(u32::MAX);
        bl.r#in.bo_info_ptr = entries.as_ptr() as u64;

        // SAFETY: the request matches the gsgpu BO_LIST numbering and the argument
        // pointer is a live BoList the kernel reads, matching the lg1xx_ioctl
        // contract. The C prints the `fprintf` diagnostic (`lg1xx_winsys.c:1304`)
        // on the failure branch, so the port prints it through the log sink.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_BO_LIST,
                core::ptr::from_mut(&mut bl).cast::<c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: ctx BO_LIST({}) failed: {}\n",
                if handle != 0 { "UPDATE" } else { "CREATE" },
                crate::ioctl::strerror(errno),
            ));
            return 0;
        }
        if handle == 0 {
            // SAFETY: the BO_LIST ioctl wrote the result into the union, so the
            // out arm read is safe, matching the C read at lg1xx_winsys.c:1309.
            self.bo_list_handle
                .store(unsafe { bl.out.list_handle }, Ordering::Relaxed);
        }
        self.bo_list_handle.load(Ordering::Relaxed)
    }

    /// The GFX ring BO, the C `ctx->ring_gfx_bo` (`lg1xx_winsys.c:1060`). The
    /// command stream borrows it at `:1767` and `:1830`. The C reaches it by
    /// direct field access in the same file, the crate-internal method gives the
    /// cross-module reach with the Ctx fields staying private.
    pub(crate) fn ring_gfx_bo(&self) -> &Arc<Bo> {
        &self.ring_gfx_bo
    }

    /// The GFX ring VA, the C `ctx->ring_gfx_va` (`lg1xx_winsys.c:1061`). The
    /// command stream copies it at `:1768` and `:1831`.
    pub(crate) fn ring_gfx_va(&self) -> u64 {
        self.ring_gfx_va
    }

    /// The DMA ring BO, the C `ctx->ring_dma_bo` (`lg1xx_winsys.c:1062`). The
    /// command stream borrows it at `:1827`.
    pub(crate) fn ring_dma_bo(&self) -> &Arc<Bo> {
        &self.ring_dma_bo
    }

    /// The DMA ring VA, the C `ctx->ring_dma_va` (`lg1xx_winsys.c:1063`). The
    /// command stream copies it at `:1828`.
    pub(crate) fn ring_dma_va(&self) -> u64 {
        self.ring_dma_va
    }

    /// The shared fence BO, the C `ctx->fence_bo` (`lg1xx_winsys.c:1059`). The
    /// command stream reads it in `cs_read_fence` at `:1866`.
    pub(crate) fn fence_bo(&self) -> &Arc<Bo> {
        &self.fence_bo
    }

    /// Build a context on a null device with the BO fields wrapped from handles,
    /// bypassing the Ctx create, which needs the kernel CTX ioctl the null
    /// device lacks. The ring VAs are zero, so the Drop returns no reservation.
    /// The context and command-stream tests build a context this way.
    #[cfg(test)]
    pub(crate) fn null(device: &Arc<Device>, ctx_id: u32) -> Ctx {
        Ctx {
            device: Arc::clone(device),
            ctx_id,
            fence_bo: Bo::from_handle(Arc::clone(device), 0x100),
            ring_gfx_bo: Bo::from_handle(Arc::clone(device), 0x200),
            ring_gfx_va: 0,
            ring_dma_bo: Bo::from_handle(Arc::clone(device), 0x300),
            ring_dma_va: 0,
            bo_list_handle: AtomicU32::new(0),
            global_bos: Vec::new(),
        }
    }

    /// Test-only: set the two ring VAs on a null context, the C `ring_gfx_va`
    /// and `ring_dma_va` fields (`lg1xx_winsys.c:1061`, `:1063`). The null
    /// context leaves them zero, so the submit core tests set them to a non-zero
    /// VA to pass the `!ring_va` guard at `lg1xx_winsys.c:1910` and reach the IB
    /// write and the ring selection.
    #[cfg(test)]
    pub(crate) fn set_ring_vas_for_test(&mut self, gfx_va: u64, dma_va: u64) {
        self.ring_gfx_va = gfx_va;
        self.ring_dma_va = dma_va;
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

/// Mirror of the C-static `lg1xx_bo_list_add_handle` (`lg1xx_winsys.c:1237`):
/// append a GEM handle to the entry array, dedup by handle. Returns false when
/// the handle is zero or the array is full, true otherwise, the C return. The C
/// max parameter is the array length, carried by the slice.
fn bo_list_add_handle(entries: &mut [BoListEntry], n: &mut usize, handle: u32) -> bool {
    if handle == 0 || *n >= entries.len() {
        return false;
    }
    if entries[..*n].iter().any(|e| e.bo_handle == handle) {
        return true;
    }
    entries[*n].bo_handle = handle;
    entries[*n].bo_priority = 0;
    *n += 1;
    true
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

    // The C prints the ring layout on stderr (`lg1xx_winsys.c:1149`) through the
    // log sink, the ctx id as `%d`, the two ring VAs as `0x%llx` and the
    // skip_fixed_va suffix.
    lg1xx_log::stderr(format_args!(
        "[lg1xx] winsys ctx{} ring: gfx=0x{:x} dma=0x{:x}{}\n",
        ctx_id,
        ring_gfx_va,
        ring_dma_va,
        if skip_fixed_va {
            " (dummy/first-fit)"
        } else {
            " (fixed)"
        },
    ));

    Ok(Ctx {
        device: Arc::clone(device),
        ctx_id,
        fence_bo,
        ring_gfx_bo,
        ring_gfx_va,
        ring_dma_bo,
        ring_dma_va,
        bo_list_handle: AtomicU32::new(0),
        global_bos: Vec::new(),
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

/// Mirror of the C `lg1xx_ctx_destroy` `bo_list` destroy block
/// (`lg1xx_winsys.c:1174` to `:1179`): fire `BO_LIST(DESTROY)` for the handle and
/// discard the result. The C sets operation, `list_handle` and `bo_info_size`
/// only, and drops the result.
fn bo_list_destroy(device: &Device, handle: u32) {
    // SAFETY: BoList is a union of zeroable integer fields, so the zeroed value
    // is valid, matching the C `= {0}` at lg1xx_winsys.c:1163.
    let mut bl = unsafe { mem::zeroed::<BoList>() };
    bl.r#in.operation = GSGPU_BO_LIST_OP_DESTROY;
    bl.r#in.list_handle = handle;
    // INFALLIBLE: BoListEntry is 8 bytes, far below u32::MAX.
    bl.r#in.bo_info_size = u32::try_from(size_of::<BoListEntry>()).unwrap_or(u32::MAX);

    // SAFETY: the request matches the gsgpu BO_LIST numbering and the argument
    // pointer is a live BoList the kernel reads, matching the lg1xx_ioctl contract.
    let _ = unsafe {
        lg1xx_ioctl(
            &device.fd,
            DRM_IOCTL_GSGPU_BO_LIST,
            core::ptr::from_mut(&mut bl).cast::<c_void>(),
        )
    };
}

/// The release path of the C `lg1xx_ctx_destroy` (`lg1xx_winsys.c:1159`). The C
/// frees the kernel context, destroys the `bo_list` and the global BOs, then
/// destroys the fence and ring BOs, returning each ring VA reservation. The Rust
/// `Arc` BOs drop after this method, each running the C `bo_destroy` release.
impl Drop for Ctx {
    fn drop(&mut self) {
        free_ctx(&self.device, self.ctx_id);

        // The C destroys the shared bo_list under if (ctx->bo_list_handle) at
        // lg1xx_winsys.c:1174 to :1179, before the global BOs and the fence and
        // ring BOs. The port fires BO_LIST(DESTROY) at the same point.
        let handle = self.bo_list_handle.load(Ordering::Relaxed);
        if handle != 0 {
            bo_list_destroy(&self.device, handle);
        }

        // The C destroys each global BO at lg1xx_winsys.c:1180 to :1181, before
        // the fence and ring BOs. The Vec<Arc<Bo>> drop drops the Arc clones, the
        // C bo_destroy refcnt decrement. Clear it here so it runs before the BO
        // fields drop, the C order.
        self.global_bos.clear();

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
        let ctx = Ctx::null(&device, 7);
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
        let mut ctx = Ctx::null(&device, 7);
        ctx.ring_gfx_va = gfx_va;
        ctx.ring_dma_va = dma_va;
        drop(ctx);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);
    }

    /// `bo_list_add` registers a BO into the shared set, dedup by BO identity,
    /// mirroring the C `lg1xx_ctx_bo_list_add` (`lg1xx_winsys.c:1220`). A repeat
    /// BO does not grow the set, the C dedup loop at `:1226` to `:1228`. Negative
    /// control: dropping the dedup loop lets the re-add grow the set, failing the
    /// length assert.
    #[test]
    fn bo_list_add_dedups_by_identity() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        let a = Bo::from_handle(Arc::clone(&device), 0x400);
        let b = Bo::from_handle(Arc::clone(&device), 0x500);
        let c = Bo::from_handle(Arc::clone(&device), 0x600);
        ctx.bo_list_add(&a);
        ctx.bo_list_add(&b);
        ctx.bo_list_add(&c);
        assert_eq!(ctx.global_bos.len(), 3);
        ctx.bo_list_add(&a);
        assert_eq!(ctx.global_bos.len(), 3);
    }

    /// `bo_list_add` caps the shared set at `LG1XX_CTX_MAX_BOS`, mirroring the C
    /// `if (ctx->global_num_bos >= LG1XX_CTX_MAX_BOS) return` at
    /// `lg1xx_winsys.c:1229` to `:1230`. The 33rd distinct BO does not fit.
    /// Negative control: dropping the cap check lets the 33rd push through,
    /// failing the length assert.
    #[test]
    fn bo_list_add_caps_at_max_bos() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        for i in 0u32..33 {
            ctx.bo_list_add(&Bo::from_handle(Arc::clone(&device), 0x1000 + i));
        }
        assert_eq!(ctx.global_bos.len(), MAX_BOS);
    }

    /// `bo_list_add` holds an Arc clone of the BO, mirroring the C
    /// `bo->refcnt++` at `lg1xx_winsys.c:1232`. The clone raises the strong count
    /// to two, and the dedup stops a re-add from cloning twice. Negative control:
    /// dropping the dedup loop clones the re-added BO again, failing the
    /// strong-count assert.
    #[test]
    fn bo_list_add_holds_a_strong_reference() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        let bo = Bo::from_handle(Arc::clone(&device), 0x900);
        assert_eq!(Arc::strong_count(&bo), 1);
        ctx.bo_list_add(&bo);
        assert_eq!(Arc::strong_count(&bo), 2);
        assert!(Arc::ptr_eq(&ctx.global_bos[0], &bo));
        ctx.bo_list_add(&bo);
        assert_eq!(Arc::strong_count(&bo), 2);
    }

    /// `build_bo_list` fills the residency entries from the shared ring and fence
    /// BOs, the registered global BOs and the per-submit BOs, dedup by handle,
    /// mirroring the C-static `lg1xx_ctx_build_bo_list` (`lg1xx_winsys.c:1257`).
    /// The null context's ring BOs are 0x200 and 0x300 and the fence 0x100. The
    /// per-submit slice is `&[Arc<Bo>]`, so the C `if (bos[i])` null-pointer skip
    /// at `:1277` collapses: every entry is a live BO, the same guarantee the C
    /// guarded pushes at `lg1xx_context.c:704` to `:710` give it. Negative
    /// control: dropping the handle dedup in `bo_list_add_handle` (the C loop at
    /// `:1244` to `:1247`) lets a repeat handle append again, failing the entry
    /// count assert.
    #[test]
    fn build_bo_list_entries() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        let mut entries = [BoListEntry::default(); MAX_BOS + 3];
        let n = ctx.build_bo_list(&[], &mut entries);
        assert_eq!(n, 3);
        assert_eq!(entries[0].bo_handle, 0x200);
        assert_eq!(entries[1].bo_handle, 0x300);
        assert_eq!(entries[2].bo_handle, 0x100);

        ctx.bo_list_add(&Bo::from_handle(Arc::clone(&device), 0x400));
        let n = ctx.build_bo_list(&[], &mut entries);
        assert_eq!(n, 4);
        assert_eq!(entries[3].bo_handle, 0x400);

        ctx.bo_list_add(&Bo::from_handle(Arc::clone(&device), 0x200));
        let n = ctx.build_bo_list(&[], &mut entries);
        assert_eq!(n, 4);

        let submit = [Bo::from_handle(Arc::clone(&device), 0x500)];
        let n = ctx.build_bo_list(&submit, &mut entries);
        assert_eq!(n, 5);
        assert_eq!(entries[4].bo_handle, 0x500);
    }

    /// `bo_list_create` returns the already-set handle without firing the ioctl,
    /// mirroring the C early return at `lg1xx_winsys.c:1323` to `:1324`. Negative
    /// control: dropping the early return makes the pre-set context build and
    /// apply, which fails on the null device and returns 0, failing the handle
    /// assert.
    #[test]
    fn bo_list_create_returns_the_existing_handle() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.bo_list_handle.store(42, Ordering::Relaxed);
        assert_eq!(ctx.bo_list_create(), 42);
    }

    /// `bo_list_create` on a fresh context builds the shared list and fires the
    /// `BO_LIST` ioctl, which the null device rejects, so the apply returns 0 at
    /// `lg1xx_winsys.c:1306` and the handle stays zero. The control is weak: the
    /// null device always fails the ioctl, so the apply success path lands at P7.
    #[test]
    fn bo_list_create_fails_on_the_null_device() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        assert_eq!(ctx.bo_list_create(), 0);
        assert_eq!(ctx.bo_list_handle.load(Ordering::Relaxed), 0);
    }

    /// The Ctx Drop fires the `bo_list` DESTROY and releases the global BOs when a
    /// bo-list handle and global BOs are set, mirroring the C destroy blocks at
    /// `lg1xx_winsys.c:1174` to `:1181`. The test runs that Drop path and asserts
    /// the `bo_list_add` Arc clone is released, the strong count going from two to
    /// one. The Drop body carries no negative control on the null device. The
    /// DESTROY ioctl is rejected so its effect is silent. When `Drop::drop` omits
    /// `clear`, the `global_bos` field drop still releases the clone, so the
    /// strong-count assert holds either way. The Drop body's order and the
    /// DESTROY effect land at P7.
    #[test]
    fn ctx_drop_runs_the_bo_list_destroy_path() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.bo_list_handle.store(42, Ordering::Relaxed);
        let bo = Bo::from_handle(Arc::clone(&device), 0x900);
        ctx.bo_list_add(&bo);
        assert_eq!(Arc::strong_count(&bo), 2);
        drop(ctx);
        assert_eq!(Arc::strong_count(&bo), 1);
        assert_eq!(device.with_vamgr(|m| m.live_count()), 0);
    }
}
