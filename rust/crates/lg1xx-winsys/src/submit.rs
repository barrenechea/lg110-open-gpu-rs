//! The submit path: the C `lg1xx_submit_core` (`lg1xx_winsys.c:1879`), the
//! `struct lg1xx_submit` container (`:2026`) and its functions, and the
//! `lg1xx_winsys_last_submit_fence` (`:1366`). The `lg1xx_cs_flush` (`:2003`)
//! submit call lives as `Cs::flush` in the command-stream module.
//!
//! The submit core writes the IB into the ring BO selected by `ip_type`, refreshes
//! the shared bo-list (CREATE once, UPDATE per submit), and fires one CS ioctl
//! with an IB chunk and a FENCE chunk, plus optional `SYNCOBJ_IN` / `SYNCOBJ_OUT`
//! chunks. On a successful CS it records the `(seq, ctx_id, ip_type)` triple on
//! the device for the cross-context readback fence.
//!
//! The C `submit_core` is a file-static function, so the port is a `pub(crate)`
//! free function here. It reaches the context bo-list through the `pub(crate)`
//! `Ctx::build_bo_list` and `Ctx::bo_list_apply`, the C-static calls at
//! `lg1xx_winsys.c:1929` and `:1931`. The `bo_list_apply` mutates the shared
//! `bo_list_handle` through `&self` so the submit core can reach it through the
//! `Arc<Ctx>` the command stream and the submit container both hold.
//!
//! The C diagnostic (the `fprintf` at `lg1xx_winsys.c:1979`) prints through the
//! log sink on the failure branch (unit 16f, `RUST_PORT.md` 6.5).

use core::ffi::c_void;
use core::mem;
use std::sync::Arc;
use std::sync::atomic::{Ordering, fence};

use lg1xx_uapi::{
    BoListEntry, Cs, CsChunk, CsChunkFence, CsChunkIb, DRM_IOCTL_GSGPU_CS, GSGPU_CHUNK_ID_FENCE,
    GSGPU_CHUNK_ID_IB, GSGPU_CHUNK_ID_SYNCOBJ_IN, GSGPU_CHUNK_ID_SYNCOBJ_OUT, GSGPU_HW_IP_DMA,
    GSGPU_HW_IP_GFX,
};

use crate::bo::Bo;
use crate::ctx::Ctx;
use crate::ioctl::lg1xx_ioctl;

/// One GPU page NOP packet, the C `LG1XX_IB_NOP` (`lg1xx_winsys.c:1706`),
/// `GSPKT(GSPKT_NOP, 0)`. The submit core writes it into the ring for an empty
/// IB (`:1920`).
const IB_NOP: u32 = 0x0000_0080;

/// Max residency entries for one submit, the C
/// `LG1XX_CTX_MAX_BOS + LG1XX_MAX_BOS + 3` (`lg1xx_winsys.c:1893`): the three
/// shared BOs (the two ring BOs and the fence BO) plus the context global BO cap
/// plus the per-submit BO cap. The two caps are the `pub(crate)` owners in the
/// context and command-stream modules, so this derives them, one owner per cap.
const SUBMIT_ENTRIES_MAX: usize = crate::ctx::MAX_BOS + crate::cs::MAX_BOS + 3;

/// Round `value` up to a power-of-two `alignment`, the Mesa `align`
/// (`u_math.h:725`, upstream `uint32_t`) over `ALIGN_POT` (`macros.h:399`),
/// whose formula is `(value + alignment - 1) & ~(alignment - 1)` on wrapping
/// u32. The C asserts a nonzero power-of-two alignment (`u_math.h:727`). The
/// submit core passes `MAX2(info->gfx_ib_size_alignment, 8)`
/// (`lg1xx_winsys.c:1926`), so the alignment is at least 8 and `alignment - 1`
/// cannot underflow. The wrapping ops mirror the C unsigned wrap.
fn align(value: u32, alignment: u32) -> u32 {
    // The debug_assert mirrors the C assert util_is_power_of_two_nonzero at
    // u_math.h:727, false for a zero alignment (bitscan.h:167).
    debug_assert!(alignment.is_power_of_two());
    let mask = alignment.wrapping_sub(1);
    value.wrapping_add(mask) & !mask
}

/// Per-submit syncobj dependencies, the C `struct lg1xx_submit_sync`
/// (`lg1xx_winsys.h:392`). The C carries a pointer and a count per array. The
/// slice carries both, an empty slice is the C zero count. The lifetime is the
/// duration of the submit call, the C contract: the ioctl copies both arrays
/// synchronously, so the caller only needs to keep them alive for the call. The
/// GPU waits on the `syncobj_in` handles before executing and signals the
/// `syncobj_out` handles on completion (`lg1xx_winsys.c:1955` to `:1970`).
#[derive(Debug)]
pub struct SubmitSync<'a> {
    /// Syncobj handles the GPU waits on before executing, the C `syncobj_in`.
    pub syncobj_in: &'a [u32],
    /// Syncobj handles the GPU signals on completion, the C `syncobj_out`.
    pub syncobj_out: &'a [u32],
}

/// The per-context submit container: the C `struct lg1xx_submit`
/// (`lg1xx_winsys.c:2026`) mirrored field for field. The `ctx` is the C `ctx`
/// (`:2027`), and the `last_seq` the C `last_seq` (`:2028`). The C `submit->ctx`
/// is a borrowed pointer. The `Arc` clone is the shared-ownership idiom, the
/// `Cs` precedent (`lg1xx_winsys.c:1712`). The C `submit_destroy` (`:2043`) is
/// the struct drop, and the submit holds no resource beyond the ctx reference, so
/// there is no `Drop` impl, the `Fence` precedent.
#[derive(Debug)]
pub struct Submit {
    /// The context, the C `ctx` (`lg1xx_winsys.c:2027`). The submit borrows the
    /// context's shared submission resources through it.
    ctx: Arc<Ctx>,
    /// The submission seq of the most recent submit, the C `last_seq`
    /// (`lg1xx_winsys.c:2028`). Zero until the first submit. The D1 flush wraps a
    /// fence on it (`lg1xx_winsys.h:417`).
    last_seq: u64,
}

impl Submit {
    /// Mirror of the C `lg1xx_submit_create` (`lg1xx_winsys.c:2031`): build the
    /// submit container over the context. The C calloc's the struct (`:2034`),
    /// zeroes `last_seq`, and sets `ctx` (`:2038`). The C `!submit` calloc guard
    /// collapses: the port returns the `Submit` by value, so no heap allocation
    /// can fail, and the ctx reference is an `Arc` clone that does not allocate.
    #[must_use]
    pub fn create(ctx: &Arc<Ctx>) -> Submit {
        Submit {
            ctx: Arc::clone(ctx),
            last_seq: 0,
        }
    }

    /// Mirror of the C-static `lg1xx_submit_ring` (`lg1xx_winsys.c:2048`): run
    /// the submit core on the context and record the seq as the last submit. The
    /// C guards `!submit || !submit->ctx` (`:2056`), the owned container and the
    /// `Arc<Ctx>` carry that guard, so it collapses. The C passes `ib_flags = 0`
    /// (`:2060`), the port does.
    ///
    /// # Safety
    ///
    /// Follow [`Self::gfx`]'s IB and ring access requirements for the selected ring.
    unsafe fn submit_ring(
        &mut self,
        ip_type: u32,
        fence_offset: u32,
        ib: *const u32,
        num_dw: u32,
        bos: &[Arc<Bo>],
        sync: Option<&SubmitSync<'_>>,
    ) -> u64 {
        // SAFETY: The caller guarantees readable IB data and serialized ring access.
        let seq =
            unsafe { submit_core(&self.ctx, ip_type, fence_offset, ib, num_dw, bos, 0, sync) };
        self.last_seq = seq;
        seq
    }

    /// Mirror of the C `lg1xx_submit_gfx` (`lg1xx_winsys.c:2065`): submit a
    /// pre-built IB on the GFX ring, fence chunk offset 0, no sync chunks. The C
    /// calls `submit_ring` with `LOONGGPU_HW_IP_GFX` and fence offset 0 (`:2070`
    /// to `:2071`).
    ///
    /// A nonempty NULL IB or an IB larger than the ring returns zero.
    ///
    /// # Safety
    ///
    /// For a nonempty IB that fits, a non-null `ib` must be readable for
    /// `num_dw` dwords during the call. Serialize access to the selected
    /// ring with all other users, including command streams and the GPU.
    /// Both rings share the context's BO list. Serialize submissions, flushes
    /// and BO list changes on that context until each call returns.
    /// Wait for GPU completion before reusing a ring. The GPU may fetch its
    /// IB after the ioctl returns (`lg1xx_winsys.c:1992-1996`).
    pub unsafe fn gfx(&mut self, ib: *const u32, num_dw: u32, bos: &[Arc<Bo>]) -> u64 {
        // SAFETY: The caller guarantees readable IB data and serialized ring access.
        unsafe { self.submit_ring(GSGPU_HW_IP_GFX, 0, ib, num_dw, bos, None) }
    }

    /// Mirror of the C `lg1xx_submit_gfx_sync` (`lg1xx_winsys.c:2074`): submit a
    /// pre-built IB on the GFX ring with optional syncobj chunks. The C calls
    /// `submit_ring` with `LOONGGPU_HW_IP_GFX`, fence offset 0 and the caller
    /// `sync` (`:2080` to `:2081`). `sync` may be NULL, the `Option` carries it.
    ///
    /// # Safety
    ///
    /// Follow [`Self::gfx`]'s IB and ring access requirements for the selected ring.
    pub unsafe fn gfx_sync(
        &mut self,
        ib: *const u32,
        num_dw: u32,
        bos: &[Arc<Bo>],
        sync: Option<&SubmitSync<'_>>,
    ) -> u64 {
        // SAFETY: The caller guarantees readable IB data and serialized ring access.
        unsafe { self.submit_ring(GSGPU_HW_IP_GFX, 0, ib, num_dw, bos, sync) }
    }

    /// Mirror of the C `lg1xx_submit_xdma` (`lg1xx_winsys.c:2084`): submit a
    /// pre-built IB on the XDMA (DMA) ring, fence chunk offset 16. The C calls
    /// `submit_ring` with `LOONGGPU_HW_IP_DMA` and fence offset 16 (`:2089` to
    /// `:2090`).
    ///
    /// # Safety
    ///
    /// Follow [`Self::gfx`]'s IB and ring access requirements for the selected ring.
    pub unsafe fn xdma(&mut self, ib: *const u32, num_dw: u32, bos: &[Arc<Bo>]) -> u64 {
        // SAFETY: The caller guarantees readable IB data and serialized ring access.
        unsafe { self.submit_ring(GSGPU_HW_IP_DMA, 16, ib, num_dw, bos, None) }
    }

    /// Mirror of the C `lg1xx_submit_read_fence` (`lg1xx_winsys.c:2093`): read
    /// the submission seq the GPU wrote into the shared fence BO for the given
    /// ring. The C guards `!submit || !submit->ctx || !submit->ctx->fence_bo`
    /// (`:2098`), the owned container and the `Arc<Ctx>` carry that guard, and
    /// the owned fence BO collapses it. The C maps the fence BO (`:2101`) and
    /// returns 0 on `MAP_FAILED` (`:2102`), the port returns 0 on the `Bo::map`
    /// error. The C `__sync_synchronize` (`:2105`) is a full barrier before the
    /// read.
    ///
    /// The C reads `p[ip_type == LOONGGPU_HW_IP_DMA ? 16 : 0]` through a
    /// `uint32_t *` (`:2096`, `:2106`), a u32 at the dword offset, zero-extended
    /// to the u64 return. This differs from `Cs::read_fence`, which reads a u64
    /// at the base (`lg1xx_winsys.c:1861`, `:1871`). The port mirrors each as
    /// written.
    #[must_use]
    pub fn read_fence(&self, ip_type: u32) -> u64 {
        // The C maps the fence BO at lg1xx_winsys.c:2101 and returns 0 on
        // MAP_FAILED at :2102. The Bo::map Err is the C MAP_FAILED.
        let Ok(ptr) = self.ctx.fence_bo().map() else {
            return 0;
        };
        // The C __sync_synchronize at :2105 is a full barrier before the read.
        fence(Ordering::SeqCst);
        // The C ternary picks the dword offset at lg1xx_winsys.c:2106, 16 for the
        // DMA ring and 0 otherwise.
        let offset: usize = if ip_type == GSGPU_HW_IP_DMA { 16 } else { 0 };
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the fence BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let words = ptr.cast::<u32>();
        // SAFETY: words points to the fence BO's cached CPU mapping of FENCE_SZ
        // bytes, page-aligned, so the offset to slot `offset` (0 or 16) stays in
        // bounds, matching the C `p[...]`.
        let target = unsafe { words.add(offset) };
        // SAFETY: target points to slot `offset` of the cached fence mapping, so
        // the u32 read is in range and aligned.
        let word = unsafe { target.read() };
        u64::from(word)
    }

    /// Mirror of the C `lg1xx_submit_last_seq` (`lg1xx_winsys.c:2109`): the
    /// submission seq of the most recent submit, zero for nothing submitted yet.
    /// The C returns 0 for a NULL submit, the reference carries it.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }
}

/// Mirror of the C-static `lg1xx_submit_core` (`lg1xx_winsys.c:1879`): the shared
/// submit core for the GFX and DMA rings. The C takes `ctx`, `ip_type`,
/// `fence_offset`, `ib`, `num_dw`, `bos`, `num_bos`, `ib_flags` and `sync`
/// (`:1879` to `:1883`). The port folds `num_bos` into the `bos` slice length,
/// giving eight parameters.
///
/// The C selects the ring by `ip_type` (`:1903` to `:1909`) and guards
/// `!ring_bo || !ring_va` (`:1910`). The owned `Arc<Bo>` is always present, so
/// the `ring_bo` guard collapses and the `ring_va` guard is the zero check. The
/// C maps the ring (`:1913`) and returns 0 on `MAP_FAILED` (`:1914`), the port
/// returns 0 on the `Bo::map` error. The C writes the IB into the ring, a NOP for
/// an empty IB, and skips the copy when the IB is the ring map itself (`:1919` to
/// `:1924`). The port carries `ib` as a raw pointer and compares addresses, the
/// faithful translation of the C pointer identity check. The C aligns the IB byte
/// count (`:1925` to `:1926`), builds the shared bo-list and applies it (`:1929`
/// to `:1932`), builds the IB and FENCE chunks (`:1934` to `:1950`) and the
/// optional syncobj chunks (`:1957` to `:1970`), fills the CS union (`:1972` to
/// `:1975`) and fires the CS ioctl (`:1977`). On success with a non-zero handle
/// it records the triple on the device (`:1986` to `:1990`) and returns the
/// handle (`:1999`). The C `fprintf` (`:1979`) prints through the log sink on
/// the failure branch.
///
/// # Safety
///
/// Follow [`Submit::gfx`]'s IB and ring access requirements for the selected ring.
#[expect(
    clippy::too_many_arguments,
    reason = "the C signature carries nine parameters at lg1xx_winsys.c:1879 to :1883, the port folds num_bos into the bos slice"
)]
#[expect(
    clippy::as_conversions,
    reason = "the kernel uapi CS stores the chunk pointers and the chunk array pointer as u64, and the IB copy length is a usize"
)]
#[expect(
    clippy::too_many_lines,
    reason = "the C submit_core (lg1xx_winsys.c:1879) is long by faithfulness, building the bo-list, the IB and FENCE chunks and the syncobj chunks and firing the CS ioctl, and the port mirrors each step"
)]
pub(crate) unsafe fn submit_core(
    ctx: &Ctx,
    ip_type: u32,
    fence_offset: u32,
    ib: *const u32,
    num_dw: u32,
    bos: &[Arc<Bo>],
    ib_flags: u32,
    sync: Option<&SubmitSync<'_>>,
) -> u64 {
    if (num_dw != 0 && ib.is_null()) || u64::from(num_dw) * 4 > crate::ctx::RING_SIZE {
        return 0;
    }

    let device = ctx.winsys();
    let info = device.device_info();

    // The C selects the ring by ip_type at lg1xx_winsys.c:1903 to :1909.
    let (ring_bo, ring_va) = if ip_type == GSGPU_HW_IP_DMA {
        (ctx.ring_dma_bo(), ctx.ring_dma_va())
    } else {
        (ctx.ring_gfx_bo(), ctx.ring_gfx_va())
    };
    // The C guards !ring_bo || !ring_va at :1910 to :1911. The owned Arc<Bo> is
    // always present, so the ring_bo guard collapses. The ring_va guard is zero.
    if ring_va == 0 {
        return 0;
    }

    // The C maps the ring BO at lg1xx_winsys.c:1913 and returns 0 on MAP_FAILED
    // at :1914. The Bo::map Err is the C MAP_FAILED.
    let Ok(ring_map) = ring_bo.map() else {
        return 0;
    };

    // The C writes the IB into the ring at lg1xx_winsys.c:1919 to :1924: an empty
    // IB gets a NOP, and a non-empty IB is copied unless it is the ring map
    // itself, the cs_flush path, where the C memmove self-copy is a no-op.
    let mut num_dw = num_dw;
    if num_dw == 0 {
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the ring BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let ring = ring_map.cast::<u32>();
        // SAFETY: ring points to the ring BO's cached CPU mapping of RING_SIZE
        // bytes, page-aligned, so the u32 write at its base is aligned and in
        // range, matching the C `ring_map[0] = LG1XX_IB_NOP`.
        unsafe { ring.write(IB_NOP) };
        num_dw = 1;
    } else if ib.cast::<u8>() != ring_map.cast_const() {
        // INFALLIBLE: The byte count fits RING_SIZE, which fits usize on both targets.
        let count = num_dw as usize * 4;
        // SAFETY: The caller supplies count readable bytes and serializes ring
        // access. The size check bounds the write and copy permits overlap.
        unsafe { core::ptr::copy(ib.cast::<u8>(), ring_map, count) };
    }
    // The C aligns the IB byte count at lg1xx_winsys.c:1925 to :1926, wrapping
    // `ib_bytes = num_dw * 4` on the unsigned type, then `align` over
    // MAX2(gfx_ib_size_alignment, 8) (macros.h:384). The port mirrors the wrap.
    let ib_bytes = align(num_dw.wrapping_mul(4), info.gfx_ib_size_alignment.max(8));

    // The C builds the shared bo-list and applies it at :1929 to :1932, 0 on failure.
    let mut entries = [BoListEntry::default(); SUBMIT_ENTRIES_MAX];
    let n = ctx.build_bo_list(bos, &mut entries);
    let handle = ctx.bo_list_apply(&mut entries[..n]);
    if handle == 0 {
        return 0;
    }

    // The C builds the chunk payloads and headers at lg1xx_winsys.c:1886 to
    // :1892 (zeroed) and fills the IB and FENCE chunks at :1934 to :1950. The
    // port zeroes them through Default and fills the same fields.
    let mut chunk_ib = CsChunkIb::default();
    let mut chunk_fence = CsChunkFence::default();
    let mut ib_chunk = CsChunk::default();
    let mut fence_chunk = CsChunk::default();
    let mut sin_chunk = CsChunk::default();
    let mut sout_chunk = CsChunk::default();

    chunk_ib.flags = ib_flags;
    chunk_ib.va_start = ring_va;
    chunk_ib.ib_bytes = ib_bytes;
    chunk_ib.ip_type = ip_type;
    chunk_ib.ip_instance = 0;
    chunk_ib.ring = 0;

    ib_chunk.chunk_id = GSGPU_CHUNK_ID_IB;
    // INFALLIBLE: CsChunkIb is 32 bytes, so / 4 is 8, below u32::MAX.
    ib_chunk.length_dw = u32::try_from(size_of::<CsChunkIb>() / 4).unwrap_or(u32::MAX);
    ib_chunk.chunk_data = core::ptr::addr_of!(chunk_ib) as u64;

    chunk_fence.handle = ctx.fence_bo().handle();
    chunk_fence.offset = fence_offset;

    fence_chunk.chunk_id = GSGPU_CHUNK_ID_FENCE;
    // INFALLIBLE: CsChunkFence is 8 bytes, so / 4 is 2, below u32::MAX.
    fence_chunk.length_dw = u32::try_from(size_of::<CsChunkFence>() / 4).unwrap_or(u32::MAX);
    fence_chunk.chunk_data = core::ptr::addr_of!(chunk_fence) as u64;

    // The C fills the chunk pointer array at lg1xx_winsys.c:1952 to :1953.
    let mut chunk_ptrs = [0u64; 4];
    let mut nchunks = 0usize;
    chunk_ptrs[nchunks] = core::ptr::addr_of!(ib_chunk) as u64;
    nchunks += 1;
    chunk_ptrs[nchunks] = core::ptr::addr_of!(fence_chunk) as u64;
    nchunks += 1;

    // The C appends the optional SYNCOBJ_IN / SYNCOBJ_OUT chunks at
    // lg1xx_winsys.c:1957 to :1970. Each length_dw is num * sizeof(sem) / 4
    // (:1959, :1966). CsChunkSem is 4 bytes, so it equals the handle count.
    if let Some(sync) = sync {
        if !sync.syncobj_in.is_empty() {
            sin_chunk.chunk_id = GSGPU_CHUNK_ID_SYNCOBJ_IN;
            // INFALLIBLE: the syncobj count is below u32::MAX.
            sin_chunk.length_dw = u32::try_from(sync.syncobj_in.len()).unwrap_or(u32::MAX);
            sin_chunk.chunk_data = sync.syncobj_in.as_ptr() as u64;
            chunk_ptrs[nchunks] = core::ptr::addr_of!(sin_chunk) as u64;
            nchunks += 1;
        }
        if !sync.syncobj_out.is_empty() {
            sout_chunk.chunk_id = GSGPU_CHUNK_ID_SYNCOBJ_OUT;
            // INFALLIBLE: the syncobj count is below u32::MAX.
            sout_chunk.length_dw = u32::try_from(sync.syncobj_out.len()).unwrap_or(u32::MAX);
            sout_chunk.chunk_data = sync.syncobj_out.as_ptr() as u64;
            chunk_ptrs[nchunks] = core::ptr::addr_of!(sout_chunk) as u64;
            nchunks += 1;
        }
    }

    // The C fills the CS union at lg1xx_winsys.c:1972 to :1975. The
    // bo_list_handle is the handle the apply returned, the C `ctx->bo_list_handle`
    // read at :1973, the same value.
    // SAFETY: Cs is a union of zeroable integer fields, so the zeroed value is
    // valid, matching the C `= {0}` at lg1xx_winsys.c:1896.
    let mut cs_arg = unsafe { mem::zeroed::<Cs>() };
    cs_arg.r#in.ctx_id = ctx.ctx_id();
    cs_arg.r#in.bo_list_handle = handle;
    // INFALLIBLE: the chunk count is at most 4, below u32::MAX.
    cs_arg.r#in.num_chunks = u32::try_from(nchunks).unwrap_or(u32::MAX);
    cs_arg.r#in.chunks = chunk_ptrs.as_ptr() as u64;

    // The C fires the CS ioctl at lg1xx_winsys.c:1977 and sets the handle to 0 on
    // failure at :1980, printing the `fprintf` diagnostic (:1979) through the log
    // sink on the failure branch.
    // SAFETY: the request matches the gsgpu CS numbering and the argument pointer
    // is a live Cs the kernel reads and writes, matching the lg1xx_ioctl contract.
    let r = unsafe {
        lg1xx_ioctl(
            &device.fd,
            DRM_IOCTL_GSGPU_CS,
            core::ptr::from_mut(&mut cs_arg).cast::<c_void>(),
        )
    };
    let handle_out = if let Err(errno) = &r {
        lg1xx_log::stderr(format_args!(
            "lg1xx: CS failed: {}\n",
            crate::ioctl::strerror(*errno)
        ));
        0
    } else {
        // SAFETY: the CS ioctl wrote the result into the union, so the out arm
        // read is safe, matching the C read at lg1xx_winsys.c:1999.
        unsafe { cs_arg.out.handle }
    };

    // The C records the last successful submit at lg1xx_winsys.c:1986 to :1990,
    // only on success with a non-zero handle. The seq is the CS out handle, the
    // same seq lg1xx_fence_create wraps.
    if r.is_ok() && handle_out != 0 {
        device.last_submit_seq.store(handle_out, Ordering::Relaxed);
        device
            .last_submit_ctx_id
            .store(ctx.ctx_id(), Ordering::Relaxed);
        device.last_submit_ip_type.store(ip_type, Ordering::Relaxed);
    }

    handle_out
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::device::Device;

    /// A non-zero u32 sentinel that differs from the NOP and the IB dwords, so a
    /// write that overwrites it is visible.
    const RING_SENTINEL: u32 = 0xABAB_ABAB;
    /// The fence value the GFX slot carries in the `read_fence` test.
    const FENCE_GFX_VAL: u32 = 0xCAFE_0001;
    /// The fence value the DMA slot carries in the `read_fence` test.
    const FENCE_DMA_VAL: u32 = 0xCAFE_0002;

    /// Opens `/dev/null` and builds a device on it, which has no gsgpu ioctl,
    /// so the `BO_LIST` and CS ioctls fail and the submit core returns 0 at the
    /// bo-list apply guard.
    fn null_device() -> Device {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        Device::new(&fd).expect("device new")
    }

    /// The ring length as a usize for the cache seeding, the `RING_SIZE` owner.
    fn ring_len() -> usize {
        // INFALLIBLE: RING_SIZE is below usize::MAX, so the conversion is lossless.
        usize::try_from(crate::ctx::RING_SIZE).expect("RING_SIZE fits usize")
    }

    /// The fence length as a usize for the cache seeding, the `FENCE_SZ` owner.
    fn fence_len() -> usize {
        // INFALLIBLE: FENCE_SZ is below usize::MAX, so the conversion is lossless.
        usize::try_from(crate::ctx::FENCE_SZ).expect("FENCE_SZ fits usize")
    }

    /// Read the u32 at `slot` of a BO's cached CPU mapping.
    fn read_word(bo: &Bo, slot: usize) -> u32 {
        let ptr = bo.map().expect("BO map");
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let words = ptr.cast::<u32>();
        // SAFETY: words points to the cached BO mapping, page-aligned, so the
        // offset to slot stays in range.
        let target = unsafe { words.add(slot) };
        // SAFETY: target points to slot of the cached BO mapping, so the u32
        // read is in range and aligned.
        unsafe { target.read() }
    }

    /// Write the u32 `val` at `slot` of a BO's cached CPU mapping.
    fn write_word(bo: &Bo, slot: usize, val: u32) {
        let ptr = bo.map().expect("BO map");
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let words = ptr.cast::<u32>();
        // SAFETY: words points to the cached BO mapping, page-aligned, so the
        // offset to slot stays in range.
        let target = unsafe { words.add(slot) };
        // SAFETY: target points to slot of the cached BO mapping, so the u32
        // write is in range and aligned.
        unsafe { target.write(val) };
    }

    /// An empty IB gets the one-page NOP in the ring, the C `ring_map[0] =
    /// LG1XX_IB_NOP` at `lg1xx_winsys.c:1919` to `:1921`. The test seeds the ring
    /// cache with a sentinel, submits with `num_dw = 0`, then reads the ring base
    /// to confirm the NOP landed. The bo-list apply fails on the null device, so
    /// the seq is 0, but the NOP write happens before it. Negative control:
    /// dropping the NOP write leaves the sentinel, failing the assert.
    #[test]
    fn submit_core_writes_the_nop_for_an_empty_ib() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.set_ring_vas_for_test(0x1000, 0x2000);
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        write_word(ctx.ring_gfx_bo(), 0, RING_SENTINEL);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq =
            unsafe { submit_core(&ctx, GSGPU_HW_IP_GFX, 0, core::ptr::null(), 0, &[], 0, None) };
        assert_eq!(seq, 0);
        assert_eq!(read_word(ctx.ring_gfx_bo(), 0), IB_NOP);
    }

    /// A non-empty IB that is not the ring map is copied into it, the C memmove
    /// at `lg1xx_winsys.c:1922` to `:1923`. The test submits two dwords from a
    /// separate buffer and reads them back from the ring. Negative control:
    /// dropping the copy leaves the ring zeroed, failing the asserts, and
    /// inverting the identity check to copy only when `ib == ring_map` skips the
    /// copy here, also failing them.
    #[test]
    fn submit_core_copies_the_ib_when_it_is_not_the_ring_map() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.set_ring_vas_for_test(0x1000, 0x2000);
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let ib = [0xDEAD_BEEFu32, 0x1234_5678u32];
        // SAFETY: Only this test uses the ring and the IB holds two dwords.
        let seq = unsafe { submit_core(&ctx, GSGPU_HW_IP_GFX, 0, ib.as_ptr(), 2, &[], 0, None) };
        assert_eq!(seq, 0);
        assert_eq!(read_word(ctx.ring_gfx_bo(), 0), 0xDEAD_BEEF);
        assert_eq!(read_word(ctx.ring_gfx_bo(), 1), 0x1234_5678);
    }

    #[test]
    fn submit_checks_ring_capacity_and_null_ib() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.set_ring_vas_for_test(0x1000, 0x2000);
        let ctx = Arc::new(ctx);
        let ring = ctx.ring_gfx_bo();
        ring.cache_map_for_test(ring_len() + size_of::<u32>());
        let words = ring_len() / size_of::<u32>();
        let count = u32::try_from(words).expect("ring dword count");
        let mut ib = vec![1u32; words + 1];
        ib[words - 1] = 2;
        write_word(ring, words, RING_SENTINEL);
        let mut submit = Submit::create(&ctx);
        // SAFETY: The test owns the ring and ib has more than count dwords.
        let seq = unsafe { submit.gfx(ib.as_ptr(), count, &[]) };
        assert_eq!(seq, 0);
        assert_eq!(read_word(ring, words - 1), 2);
        assert_eq!(read_word(ring, words), RING_SENTINEL);

        write_word(ring, 0, RING_SENTINEL);
        submit.last_seq = 7;
        // SAFETY: The test owns the ring and ib holds count + 1 dwords.
        let seq = unsafe { submit.gfx(ib.as_ptr(), count + 1, &[]) };
        assert_eq!(seq, 0);
        assert_eq!(submit.last_seq(), 0);
        assert_eq!(read_word(ring, 0), RING_SENTINEL);
        assert_eq!(read_word(ring, words), RING_SENTINEL);

        submit.last_seq = 7;
        // SAFETY: The test owns the ring and a null IB is rejected before use.
        let seq = unsafe { submit.gfx(core::ptr::null(), 1, &[]) };
        assert_eq!(seq, 0);
        assert_eq!(submit.last_seq(), 0);
        assert_eq!(read_word(ring, 0), RING_SENTINEL);
    }

    /// A zero ring VA returns 0 before the IB write, the C `!ring_va` guard at
    /// `lg1xx_winsys.c:1910` to `:1911`. The null context leaves the ring VAs
    /// zero. The test seeds the ring with a sentinel and confirms the NOP does
    /// not overwrite it, so the guard returned before the write. Negative
    /// control: dropping the guard writes the NOP over the sentinel, failing the
    /// second assert.
    #[test]
    fn submit_core_returns_zero_when_the_ring_va_is_zero() {
        let device = Arc::new(null_device());
        let ctx = Ctx::null(&device, 7);
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        write_word(ctx.ring_gfx_bo(), 0, RING_SENTINEL);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq =
            unsafe { submit_core(&ctx, GSGPU_HW_IP_GFX, 0, core::ptr::null(), 0, &[], 0, None) };
        assert_eq!(seq, 0);
        assert_eq!(read_word(ctx.ring_gfx_bo(), 0), RING_SENTINEL);
    }

    /// A failed ring BO map returns 0, the C `MAP_FAILED` return at
    /// `lg1xx_winsys.c:1913` to `:1914`. The null device has no gsgpu ioctl, so
    /// the `GEM_MMAP` fails and the map errors. The test sets a non-zero ring VA
    /// so the ring-VA guard passes and the map guard is the one that returns. The
    /// control is a crash: replacing the `Err` arm with a null stand-in turns the
    /// NOP write into a null write, so the test fails with a signal instead of
    /// passing.
    #[test]
    fn submit_core_returns_zero_when_the_ring_map_fails() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.set_ring_vas_for_test(0x1000, 0x2000);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq =
            unsafe { submit_core(&ctx, GSGPU_HW_IP_GFX, 0, core::ptr::null(), 0, &[], 0, None) };
        assert_eq!(seq, 0);
    }

    /// The DMA ip type selects the DMA ring BO, the C selection at
    /// `lg1xx_winsys.c:1903` to `:1909`. The test caches both ring maps, seeds
    /// each with its own sentinel, submits an empty IB on the DMA ring, then
    /// confirms the NOP landed in the DMA ring and the GFX ring kept its
    /// sentinel. Negative control: selecting the GFX ring for the DMA ip type
    /// puts the NOP in the GFX ring, failing both asserts.
    #[test]
    fn submit_core_selects_the_dma_ring() {
        let device = Arc::new(null_device());
        let mut ctx = Ctx::null(&device, 7);
        ctx.set_ring_vas_for_test(0x1000, 0x2000);
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        ctx.ring_dma_bo().cache_map_for_test(ring_len());
        write_word(ctx.ring_gfx_bo(), 0, RING_SENTINEL);
        write_word(ctx.ring_dma_bo(), 0, RING_SENTINEL);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq = unsafe {
            submit_core(
                &ctx,
                GSGPU_HW_IP_DMA,
                16,
                core::ptr::null(),
                0,
                &[],
                0,
                None,
            )
        };
        assert_eq!(seq, 0);
        assert_eq!(read_word(ctx.ring_dma_bo(), 0), IB_NOP);
        assert_eq!(read_word(ctx.ring_gfx_bo(), 0), RING_SENTINEL);
    }

    /// `read_fence` reads the u32 at the ring's fence slot, the C
    /// `p[ip_type == LOONGGPU_HW_IP_DMA ? 16 : 0]` at `lg1xx_winsys.c:2106`. The
    /// test seeds the fence cache with a distinct value at slot 0 and slot 16,
    /// then confirms the GFX read returns slot 0 and the DMA read returns slot
    /// 16. Negative control: inverting the ternary swaps the two reads, failing
    /// one assert.
    #[test]
    fn submit_read_fence_reads_the_ring_slot() {
        let device = Arc::new(null_device());
        let ctx = Arc::new(Ctx::null(&device, 7));
        let fence = Arc::clone(ctx.fence_bo());
        fence.cache_map_for_test(fence_len());
        write_word(&fence, 0, FENCE_GFX_VAL);
        write_word(&fence, 16, FENCE_DMA_VAL);
        let submit = Submit::create(&ctx);
        assert_eq!(submit.read_fence(GSGPU_HW_IP_GFX), u64::from(FENCE_GFX_VAL));
        assert_eq!(submit.read_fence(GSGPU_HW_IP_DMA), u64::from(FENCE_DMA_VAL));
    }

    /// `read_fence` returns 0 when the fence BO map fails, the C `MAP_FAILED`
    /// return at `lg1xx_winsys.c:2101` to `:2102`. The null device has no gsgpu
    /// ioctl, so the `GEM_MMAP` fails. Negative control: returning a non-zero
    /// value on the failure path fails the assert.
    #[test]
    fn submit_read_fence_returns_zero_when_the_fence_map_fails() {
        let device = Arc::new(null_device());
        let ctx = Arc::new(Ctx::null(&device, 7));
        let submit = Submit::create(&ctx);
        assert_eq!(submit.read_fence(GSGPU_HW_IP_GFX), 0);
    }

    /// The submit container create zeroes `last_seq` and the submit entry points
    /// run the submit core and record its seq, the C `lg1xx_submit_create`
    /// (`lg1xx_winsys.c:2031`) and `submit_ring` (`:2048`). On the null device
    /// the ring VAs are zero, so every submit returns 0 at the ring-VA guard and
    /// `last_seq` tracks it. The success path, where a non-zero seq is recorded,
    /// lands at P7 with the bo-list and CS success arms. Negative control: not
    /// zeroing `last_seq` at create fails the first assert.
    #[test]
    fn submit_container_create_and_submit_on_the_null_device() {
        let device = Arc::new(null_device());
        let ctx = Arc::new(Ctx::null(&device, 7));
        let mut submit = Submit::create(&ctx);
        assert_eq!(submit.last_seq(), 0);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq = unsafe { submit.gfx(core::ptr::null(), 0, &[]) };
        assert_eq!(seq, 0);
        assert_eq!(submit.last_seq(), 0);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq = unsafe { submit.xdma(core::ptr::null(), 0, &[]) };
        assert_eq!(seq, 0);
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq = unsafe { submit.gfx_sync(core::ptr::null(), 0, &[], None) };
        assert_eq!(seq, 0);
        let sync = SubmitSync {
            syncobj_in: &[1u32],
            syncobj_out: &[2u32],
        };
        // SAFETY: Only this test uses the ring and the IB is empty.
        let seq = unsafe { submit.gfx_sync(core::ptr::null(), 0, &[], Some(&sync)) };
        assert_eq!(seq, 0);
        assert_eq!(submit.last_seq(), 0);
    }
}
