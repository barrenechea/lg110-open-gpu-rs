//! The command stream: the C `struct lg1xx_cs` (`lg1xx_winsys.c:1710`) and its
//! create, destroy and accessor functions, plus the `lg1xx_cs_flush` (`:2003`)
//! submit call, which runs the submit core in the submit module.
//!
//! The command stream borrows the context's shared submission resources. The C
//! `ib_bo` is the context ring BO, not owned by the CS (`:1719`, `:1792`), and
//! the fence BO lives on the context. The C `ib_map` (`:1720`) is the ring BO's
//! CPU mapping, which is exactly `ib_bo->map`, so the port derives it through
//! `Bo::map` (the cached mapping, no new ioctl) instead of storing a redundant
//! raw `uint32_t *`. The `bos` list holds owned references, the C `bo->refcnt++`
//! at `:1814` is the `Arc` clone, and the C `cs_destroy` BO loop at `:1789` is
//! the `Vec` drop.
//!
//! The C `ws` (`:1711`) and `ib_va` (`:1722`) fields are written but never read
//! in the C, the port keeps them for the struct mirror. The C CS diagnostic
//! prints through the log sink in `submit.rs` (unit 16f).

use std::sync::Arc;

use lg1xx_uapi::{GSGPU_HW_IP_DMA, GSGPU_HW_IP_GFX};

use crate::bo::Bo;
use crate::ctx::{Ctx, RING_SIZE};
use crate::device::Device;

/// One GPU page of index buffer, the C `LG1XX_IB_SIZE` (`lg1xx_winsys.c:1705`).
const IB_SIZE: u32 = 16384;
/// Dwords in one IB page, the C `LG1XX_IB_SIZE / 4` bound at `:1800`.
const IB_DWORDS: u32 = IB_SIZE / 4;
/// Max BOs per command stream, the C `LG1XX_MAX_BOS` (`lg1xx_winsys.c:1708`),
/// distinct from the context `LG1XX_CTX_MAX_BOS` 32 (`:1044`). `pub(crate)` so the
/// submit core sizes its residency entry array from this owner and the
/// context owner together, the C `LG1XX_CTX_MAX_BOS + LG1XX_MAX_BOS + 3` at
/// `lg1xx_winsys.c:1893`.
pub(crate) const MAX_BOS: usize = 64;

/// The command stream: the C `struct lg1xx_cs` (`lg1xx_winsys.c:1710`) mirrored
/// field for field. The `device` is the C `ws` (`:1711`), the `ctx` the C `ctx`
/// (`:1712`), the `ip_type` the C `ip_type` (`:1714`), the `ip_instance` the C
/// `ip_instance` (`:1715`), the `ring` the C `ring` (`:1716`), the `ib_flags`
/// the C `ib_flags` (`:1717`), the `ib_bo` the C `ib_bo` (`:1719`), the `ib_dw`
/// the C `ib_dw` (`:1721`), the `ib_va` the C `ib_va` (`:1722`), and the
/// `fence_offset` the C `fence_offset` (`:1724`). The `bos` is the C `bos` and
/// `num_bos` (`:1726` to `:1727`) as a `Vec`, whose length is the C count.
///
/// The C `ib_map` (`:1720`) has no field here. It is the ring BO's CPU mapping,
/// `ib_bo->map`, so the port derives it through `Bo::map`, the cached mapping,
/// at the point of use. The destruction mirrors the C `lg1xx_cs_destroy`
/// (`:1781`): the `bos` `Vec` drop runs each `Arc<Bo>` drop, the C
/// `lg1xx_bo_destroy` loop at `:1789`, and the `ib_bo` and the context fence BO
/// are not destroyed here, the C `:1792`.
#[derive(Debug)]
pub struct Cs {
    /// The device, the C `ws` (`lg1xx_winsys.c:1711`). Written at create, never
    /// read in the C, kept for the struct mirror.
    #[expect(
        dead_code,
        reason = "the C ws is write-only in the ported slice, the field mirrors it"
    )]
    device: Arc<Device>,
    /// The context, the C `ctx` (`lg1xx_winsys.c:1712`). The ring and fence BOs
    /// are reached through it.
    ctx: Arc<Ctx>,
    /// The IP type, the C `ip_type` (`lg1xx_winsys.c:1714`), GFX or DMA.
    ip_type: u32,
    /// The IP instance, the C `ip_instance` (`lg1xx_winsys.c:1715`), always 0.
    #[expect(
        dead_code,
        reason = "the C ip_instance is always 0 and write-only, the field mirrors it"
    )]
    ip_instance: u32,
    /// The ring index, the C `ring` (`lg1xx_winsys.c:1716`), always 0.
    #[expect(dead_code, reason = "the C ring is always 0 and write-only")]
    ring: u32,
    /// The IB chunk flags, the C `ib_flags` (`lg1xx_winsys.c:1717`).
    ib_flags: u32,
    /// The ring BO, the C `ib_bo` (`lg1xx_winsys.c:1719`), the context ring BO
    /// the CS borrows. The `Arc` clone keeps it alive, the C shared pointer.
    ib_bo: Arc<Bo>,
    /// The dwords used so far, the C `ib_dw` (`lg1xx_winsys.c:1721`).
    ib_dw: u32,
    /// The ring VA, the C `ib_va` (`lg1xx_winsys.c:1722`). Written at create and
    /// `set_ip_type`, never read in the C, kept for the struct mirror.
    ib_va: u64,
    /// The FENCE chunk offset, the C `fence_offset` (`lg1xx_winsys.c:1724`).
    fence_offset: u32,
    /// The owned BO references, the C `bos` and `num_bos` (`lg1xx_winsys.c:1726`
    /// to `:1727`). The `Arc` clone is the C `bo->refcnt++` at `:1814`.
    bos: Vec<Arc<Bo>>,
}

impl Cs {
    /// Mirror of the C `lg1xx_cs_create` (`lg1xx_winsys.c:1750`): build the
    /// command stream over the context's GFX ring BO. The C zeroes the struct
    /// (`:1753`), sets the fields (`:1758` to `:1764`), points `ib_bo` and
    /// `ib_va` at the GFX ring (`:1767`, `:1768`), maps it (`:1769`) and fails
    /// the create on `MAP_FAILED` (`:1770`), then memsets `LG1XX_RING_SIZE` over
    /// the ring map (`:1772`). The port propagates the `Bo::map` error, the `Err`
    /// is the C `MAP_FAILED`, and the `?` is the C `goto fail`.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the GFX ring BO map fails, matching the C NULL return
    /// from the `goto fail` at `:1771`.
    ///
    /// # Safety
    ///
    /// From creation through drop, serialize this stream's access to both
    /// context rings with all other users, including submits and the GPU.
    /// Serialize flushes with submissions and BO list changes on the same
    /// context across both rings until each call returns.
    pub unsafe fn create(device: &Arc<Device>, ctx: &Arc<Ctx>) -> std::io::Result<Cs> {
        // The C maps the GFX ring BO at lg1xx_winsys.c:1769 and fails the create
        // on MAP_FAILED at :1770. The Bo::map Err is the C MAP_FAILED, so the ?
        // propagates it and the create returns Err, the C NULL.
        let ib_map = ctx.ring_gfx_bo().map()?;
        let cs = Cs {
            device: Arc::clone(device),
            ctx: Arc::clone(ctx),
            ip_type: GSGPU_HW_IP_GFX,
            ip_instance: 0,
            ring: 0,
            ib_flags: 0,
            ib_bo: Arc::clone(ctx.ring_gfx_bo()),
            ib_dw: 0,
            ib_va: ctx.ring_gfx_va(),
            fence_offset: 0,
            bos: Vec::new(),
        };
        // INFALLIBLE: RING_SIZE is 196608, below usize::MAX on every target, so
        // the conversion is lossless and the fallback never fires.
        let len = usize::try_from(RING_SIZE).unwrap_or(usize::MAX);
        // The C memsets the ring map at lg1xx_winsys.c:1772.
        // SAFETY: ib_map is the ring BO's CPU mapping of RING_SIZE bytes, so
        // zeroing it in place is valid, matching the C memset.
        unsafe { core::ptr::write_bytes(ib_map, 0u8, len) };
        Ok(cs)
    }

    /// Mirror of the C `lg1xx_cs_add_dword` (`lg1xx_winsys.c:1797`): append a
    /// dword to the index buffer, bounded by `LG1XX_IB_SIZE / 4`. The C guards
    /// `!cs` and the bound at `:1800`, the port carries cs as a reference and
    /// checks the bound. The C writes `ib_map[ib_dw++]` at `:1803`, the port
    /// re-fetches the cached ring map through `Bo::map`, no new ioctl, and
    /// writes through the IB page. Returns false when the buffer is full, the
    /// C return.
    pub fn add_dword(&mut self, dword: u32) -> bool {
        if self.ib_dw >= IB_DWORDS {
            return false;
        }
        // The C writes through cs->ib_map, the ring BO's CPU map. The port
        // re-fetches the cached map through Bo::map and writes through it. A
        // failed set_ip_type re-map at lg1xx_winsys.c:1833 can leave ib_map at
        // MAP_FAILED, and the C write at :1803 through it is UB. The port has
        // no pointer, so it returns false.
        let Ok(ptr) = self.ib_bo.map() else {
            return false;
        };
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the ring BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let ring = ptr.cast::<u32>();
        // INFALLIBLE: the bound above keeps ib_dw below IB_DWORDS (4096), below
        // usize::MAX on every target, so the conversion is lossless.
        let idx = usize::try_from(self.ib_dw).unwrap_or(usize::MAX);
        // SAFETY: ring points to the ring BO's cached CPU mapping of at least
        // IB_DWORDS u32 slots, and idx is below IB_DWORDS, so the offset to slot
        // idx stays in bounds.
        let target = unsafe { ring.add(idx) };
        // SAFETY: target points to slot idx of the cached ring map, so the u32
        // write at target is in range and the slot is aligned.
        unsafe { target.write(dword) };
        self.ib_dw += 1;
        true
    }

    /// Mirror of the C `lg1xx_cs_add_bo` (`lg1xx_winsys.c:1807`): register a BO
    /// into the command stream's BO list, capped at `LG1XX_MAX_BOS`. The C
    /// increments `bo->refcnt` at `:1814`, the `Arc` clone does. The C has no
    /// `!cs` guard here, unlike the other CS functions, the port carries cs as a
    /// reference.
    pub fn add_bo(&mut self, bo: &Arc<Bo>) {
        if self.bos.len() >= MAX_BOS {
            return;
        }
        self.bos.push(Arc::clone(bo));
    }

    /// Mirror of the C `lg1xx_cs_set_ip_type` (`lg1xx_winsys.c:1817`): select
    /// the context ring BO by `ip_type`, reset the IB and re-map it. The C guards
    /// `!cs` at `:1820`, the port carries cs as a reference. The C reselects at
    /// `:1826` to `:1831`, re-maps at `:1833` and memsets `LG1XX_RING_SIZE` only
    /// when the map succeeds (`:1834`), the port re-fetches the map through
    /// `Bo::map` and memsets on the same success arm, skipping it on failure.
    pub fn set_ip_type(&mut self, ip_type: u32) {
        self.ip_type = ip_type;
        self.ib_dw = 0;
        let (bo, va) = if ip_type == GSGPU_HW_IP_DMA {
            (self.ctx.ring_dma_bo(), self.ctx.ring_dma_va())
        } else {
            (self.ctx.ring_gfx_bo(), self.ctx.ring_gfx_va())
        };
        self.ib_bo = Arc::clone(bo);
        self.ib_va = va;
        // INFALLIBLE: RING_SIZE is 196608, below usize::MAX on every target, so
        // the conversion is lossless and the fallback never fires.
        let len = usize::try_from(RING_SIZE).unwrap_or(usize::MAX);
        // The C re-maps at lg1xx_winsys.c:1833 and memsets only on success at
        // :1834. The port re-fetches the cached map and memsets on success.
        if let Ok(ptr) = self.ib_bo.map() {
            // SAFETY: ptr is the ring BO's CPU mapping of RING_SIZE bytes, so
            // zeroing it in place is valid, matching the C memset.
            unsafe { core::ptr::write_bytes(ptr, 0u8, len) };
        }
    }

    /// Mirror of the C `lg1xx_cs_set_fence_offset` (`lg1xx_winsys.c:1838`): set
    /// the FENCE chunk offset. The C guards `cs` at `:1841`, the port carries cs
    /// as a reference.
    pub fn set_fence_offset(&mut self, offset: u32) {
        self.fence_offset = offset;
    }

    /// Mirror of the C `lg1xx_cs_set_ib_flags` (`lg1xx_winsys.c:1845`): set the
    /// IB chunk flags. The C guards `cs` at `:1848`, the port carries cs as a
    /// reference.
    pub fn set_ib_flags(&mut self, flags: u32) {
        self.ib_flags = flags;
    }

    /// Mirror of the C `lg1xx_cs_used_dw` (`lg1xx_winsys.c:1852`): the dwords
    /// used so far. The C returns 0 for a NULL cs, the port carries cs as a
    /// reference.
    #[must_use]
    pub fn used_dw(&self) -> u32 {
        self.ib_dw
    }

    /// Mirror of the C `lg1xx_cs_read_fence` (`lg1xx_winsys.c:1858`): read the
    /// shared fence value from the context fence BO. The C guards `cs`, `ctx`
    /// and `fence_bo` for NULL at `:1863`, the port carries cs and ctx as
    /// references and the `fence_bo` as an owned `Arc<Bo>`, so the guards
    /// collapse. The C maps the fence BO at `:1866` and returns 0 on
    /// `MAP_FAILED` (`:1867`), the port returns 0 on the `Bo::map` error. The C
    /// `__sync_synchronize` at `:1870` is a full barrier before the read.
    #[must_use]
    pub fn read_fence(&self) -> u64 {
        // The C maps the fence BO at lg1xx_winsys.c:1866 and returns 0 on
        // MAP_FAILED at :1867. The Bo::map Err is the C MAP_FAILED.
        let Ok(ptr) = self.ctx.fence_bo().map() else {
            return 0;
        };
        // The C __sync_synchronize at :1870 is a full barrier before the read.
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the fence BO map is page-aligned from mmap, so the *mut u8 to *mut u64 cast keeps u64 alignment"
        )]
        let fence = ptr.cast::<u64>();
        // SAFETY: fence points to the fence BO's CPU mapping, page-aligned, so
        // the u64 read at its base is aligned and valid, matching the C `*p`.
        unsafe { fence.read() }
    }

    /// Mirror of the C `lg1xx_cs_flush` (`lg1xx_winsys.c:2003`): run the submit
    /// core on the command stream, then reset the IB. The C guards `!cs` at
    /// `:2007`, the port carries cs as a reference and the guard collapses. The
    /// C passes `cs->ib_map`, the ring BO CPU mapping, as `ib`, so inside the
    /// submit core `ib == ring_map` and its memmove self-copy is the no-op the C
    /// comment at `:1917` to `:1918` states. The port derives the same map
    /// through `Bo::map`, the cached mapping, no new ioctl, the `ib_map` field
    /// decision above. The C passes `cs->ip_type`, `cs->fence_offset`,
    /// `cs->ib_dw`, `cs->bos`/`num_bos` and `cs->ib_flags` (`:2010` to `:2013`)
    /// with no sync chunks, the port does. The C resets `cs->ib_dw` to 0 on both
    /// arms (`:2015`) and returns the seq, the port does.
    pub fn flush(&mut self) -> u64 {
        // A failed remap at lg1xx_winsys.c:1833 can leave the C IB invalid.
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the ring BO map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let ib: *const u32 = self
            .ib_bo
            .map()
            .unwrap_or(core::ptr::null_mut())
            .cast::<u32>();
        // SAFETY: The cached ring holds ib_dw dwords or ib is null. Creation
        // requires serialized ring access for the lifetime of this stream.
        let seq = unsafe {
            crate::submit::submit_core(
                &self.ctx,
                self.ip_type,
                self.fence_offset,
                ib,
                self.ib_dw,
                &self.bos,
                self.ib_flags,
                None,
            )
        };
        self.ib_dw = 0;
        seq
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

    /// Build a device and a context on it. The null device has no gsgpu ioctl,
    /// so the ring BO map fails and the CS create returns Err unless the test
    /// seeds the cache.
    fn cs_on_null_device() -> (Arc<Device>, Arc<Ctx>) {
        let device = Arc::new(null_device());
        let ctx = Arc::new(Ctx::null(&device, 7));
        (device, ctx)
    }

    fn create_stream(device: &Arc<Device>, ctx: &Arc<Ctx>) -> std::io::Result<Cs> {
        // SAFETY: Each test uses a private context on one thread without GPU access.
        unsafe { Cs::create(device, ctx) }
    }

    /// The ring length as a usize for the cache seeding, the `RING_SIZE` owner.
    fn ring_len() -> usize {
        // INFALLIBLE: RING_SIZE is 196608, below usize::MAX, so the conversion
        // is lossless.
        usize::try_from(RING_SIZE).expect("RING_SIZE fits usize")
    }

    /// The fence length as a usize for the cache seeding, the `FENCE_SZ` owner.
    fn fence_len() -> usize {
        // INFALLIBLE: FENCE_SZ is 16384, below usize::MAX, so the conversion is
        // lossless.
        usize::try_from(crate::ctx::FENCE_SZ).expect("FENCE_SZ fits usize")
    }

    /// Fill a mapped region with a non-zero byte so a later memset is visible.
    fn fill_region(ptr: *mut u8, len: usize) {
        // SAFETY: ptr points to a live region of len bytes, so the byte fill is
        // in range and every byte is aligned.
        unsafe { core::ptr::write_bytes(ptr, 0xABu8, len) };
    }

    /// Assert every byte of a mapped region is zero, so a memset that left a
    /// sentinel fails the assert.
    fn assert_region_zero(ptr: *mut u8, len: usize) {
        // SAFETY: ptr points to a live region of len readable bytes, so the
        // slice read is in range and every byte is aligned.
        let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
        assert!(bytes.iter().all(|&b| b == 0));
    }

    /// The CS create fails when the GFX ring BO map fails, mirroring the C
    /// `goto fail` at `lg1xx_winsys.c:1770`. On the null device the `GEM_MMAP`
    /// ioctl fails, so the ring BO map fails and the create returns Err.
    /// Negative control: returning Ok on the failure path instead of Err fails
    /// the `is_err` assert.
    #[test]
    fn cs_create_rejects_when_the_ring_map_fails() {
        let (device, ctx) = cs_on_null_device();
        let result = create_stream(&device, &ctx);
        assert!(result.is_err());
    }

    /// The C create memsets `LG1XX_RING_SIZE` over the ring map at
    /// `lg1xx_winsys.c:1772`. The test fills the ring map with a non-zero
    /// sentinel so the memset is visible, then reads it back to confirm the ring
    /// is zero. Negative control: dropping the create `write_bytes` leaves the
    /// sentinel, failing the assert.
    #[test]
    fn cs_create_memsets_the_ring_map() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        fill_region(ctx.ring_gfx_bo().map().expect("ring map"), ring_len());
        let _cs = create_stream(&device, &ctx).expect("create");
        assert_region_zero(ctx.ring_gfx_bo().map().expect("ring map"), ring_len());
    }

    /// `add_dword` appends a dword and advances `ib_dw`, mirroring the C
    /// `cs->ib_map[cs->ib_dw++] = dword` at `lg1xx_winsys.c:1803`. The test
    /// seeds the ring cache so the create map and the `add_dword` map both
    /// succeed without a kernel GEM, and reads the dwords back to confirm they
    /// landed at slots 0 and 1. Negative control: dropping the `ib_dw += 1`
    /// leaves `used_dw` at 0, failing the assert, and writing the wrong slot
    /// fails the read-back assert.
    #[test]
    fn add_dword_writes_and_advances_within_the_bound() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        assert!(cs.add_dword(0xDEAD_BEEF));
        assert_eq!(cs.used_dw(), 1);
        assert!(cs.add_dword(0x1234_5678));
        assert_eq!(cs.used_dw(), 2);
        // The dwords land at ring slots 0 and 1.
        let ring = cs.ib_bo.map().expect("ring map");
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the ring map is page-aligned from mmap, so the *mut u8 to *mut u32 cast keeps u32 alignment"
        )]
        let words = ring.cast::<u32>();
        // SAFETY: words points to the cached ring map, so reading the base u32
        // is in range and aligned.
        let first = unsafe { words.read() };
        // SAFETY: words points to the cached ring map, so the offset to slot 1
        // stays in bounds.
        let slot_one = unsafe { words.add(1) };
        // SAFETY: slot_one points to slot 1 of the cached ring map, so reading
        // the u32 is in range and aligned.
        let second = unsafe { slot_one.read() };
        assert_eq!(first, 0xDEAD_BEEF);
        assert_eq!(second, 0x1234_5678);
    }

    /// `add_dword` refuses past `LG1XX_IB_SIZE / 4`, mirroring the C bound at
    /// `lg1xx_winsys.c:1800`. The IB page holds 4096 dwords, the 4097th fails.
    /// Negative control: dropping the bound check lets the 4097th write through
    /// and return true, failing the false assert.
    #[test]
    fn add_dword_refuses_past_the_ib_page() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        cs.ib_dw = IB_DWORDS;
        assert!(!cs.add_dword(0));
        assert_eq!(cs.used_dw(), IB_DWORDS);
    }

    /// `add_bo` caps the list at `LG1XX_MAX_BOS`, mirroring the C
    /// `if (cs->num_bos >= LG1XX_MAX_BOS) return` at `lg1xx_winsys.c:1810`. The
    /// 65th BO does not fit. Negative control: dropping the cap check lets the
    /// 65th push through, failing the length assert.
    #[test]
    fn add_bo_caps_at_max_bos() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        for i in 0u32..65 {
            cs.add_bo(&Bo::from_handle(Arc::clone(&device), 0x1000 + i));
        }
        assert_eq!(cs.bos.len(), MAX_BOS);
    }

    /// `add_bo` holds an `Arc` clone of the BO, mirroring the C `bo->refcnt++`
    /// at `lg1xx_winsys.c:1814`. The clone raises the strong count to two.
    /// Negative control: dropping the `Arc::clone` leaves the strong count at
    /// one, failing the assert.
    #[test]
    fn add_bo_holds_a_strong_reference() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        let bo = Bo::from_handle(Arc::clone(&device), 0x900);
        assert_eq!(Arc::strong_count(&bo), 1);
        cs.add_bo(&bo);
        assert_eq!(Arc::strong_count(&bo), 2);
    }

    /// `set_ip_type` reselects the DMA ring BO and resets the IB, mirroring the
    /// C at `lg1xx_winsys.c:1826` to `:1831`. The DMA select points `ib_bo` at
    /// the context DMA ring BO. Negative control: not reselecting leaves `ib_bo`
    /// at the GFX ring BO, failing the `ptr_eq` assert.
    #[test]
    fn set_ip_type_reselects_the_dma_ring_bo() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        cs.ib_dw = 5;
        cs.set_ip_type(GSGPU_HW_IP_DMA);
        assert_eq!(cs.ip_type, GSGPU_HW_IP_DMA);
        assert_eq!(cs.ib_dw, 0);
        assert!(Arc::ptr_eq(&cs.ib_bo, ctx.ring_dma_bo()));
    }

    /// `set_ip_type` back to GFX reselects the GFX ring BO, the C else arm at
    /// `lg1xx_winsys.c:1829` to `:1831`. Negative control: not reselecting leaves
    /// `ib_bo` at the DMA ring BO, failing the `ptr_eq` assert.
    #[test]
    fn set_ip_type_reselects_the_gfx_ring_bo() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        cs.set_ip_type(GSGPU_HW_IP_DMA);
        cs.set_ip_type(GSGPU_HW_IP_GFX);
        assert_eq!(cs.ip_type, GSGPU_HW_IP_GFX);
        assert!(Arc::ptr_eq(&cs.ib_bo, ctx.ring_gfx_bo()));
    }

    /// The C `set_ip_type` memsets `LG1XX_RING_SIZE` over the selected ring map
    /// on the success arm at `lg1xx_winsys.c:1834` to `:1835`. The test fills the
    /// DMA ring map with a non-zero sentinel, selects DMA, then reads it back to
    /// confirm the ring is zero. Negative control: dropping the `set_ip_type`
    /// `write_bytes` leaves the sentinel, failing the assert.
    #[test]
    fn set_ip_type_memsets_the_selected_ring_map() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        ctx.ring_dma_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        fill_region(ctx.ring_dma_bo().map().expect("dma map"), ring_len());
        cs.set_ip_type(GSGPU_HW_IP_DMA);
        assert_region_zero(ctx.ring_dma_bo().map().expect("dma map"), ring_len());
    }

    /// `set_fence_offset` and `set_ib_flags` store their arguments, mirroring the
    /// C at `lg1xx_winsys.c:1841` and `:1848`. Negative control: not storing
    /// leaves the field at 0, failing the assert.
    #[test]
    fn set_fence_offset_and_ib_flags_store() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        cs.set_fence_offset(16);
        cs.set_ib_flags(0x55);
        assert_eq!(cs.fence_offset, 16);
        assert_eq!(cs.ib_flags, 0x55);
    }

    /// `read_fence` returns 0 when the fence BO map fails, mirroring the C
    /// `MAP_FAILED` return at `lg1xx_winsys.c:1867`. On the null device the
    /// `GEM_MMAP` fails, so the read returns 0. Negative control: returning a
    /// non-zero value on the failure path fails the assert.
    #[test]
    fn read_fence_returns_zero_when_the_fence_map_fails() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let cs = create_stream(&device, &ctx).expect("create");
        assert_eq!(cs.read_fence(), 0);
    }

    /// `read_fence` returns the fence value when the fence BO map succeeds,
    /// mirroring the C `return *p` at `lg1xx_winsys.c:1871`. The test seeds the
    /// fence cache with a known u64 and reads it back. Negative control: dropping
    /// the read leaves the value at 0, failing the assert.
    #[test]
    fn read_fence_reads_the_fence_value() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let fence = Arc::clone(ctx.fence_bo());
        fence.cache_map_for_test(fence_len());
        // Write a known u64 at the fence map base.
        let ptr = fence.map().expect("fence map");
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "the fence map is page-aligned from mmap, so the *mut u8 to *mut u64 cast keeps u64 alignment"
        )]
        let word = ptr.cast::<u64>();
        // SAFETY: word points to the cached fence map, page-aligned, so the u64
        // write at its base is aligned and valid.
        unsafe { word.write(0xCAFE_FACE_CAFE_FACE) };
        let cs = create_stream(&device, &ctx).expect("create");
        assert_eq!(cs.read_fence(), 0xCAFE_FACE_CAFE_FACE);
    }

    /// The CS drop releases the `bos` `Arc` clones, mirroring the C
    /// `lg1xx_bo_destroy` loop at `lg1xx_winsys.c:1789`. Each clone's strong
    /// count returns to one when the CS drops. Negative control: keeping the
    /// `bos` alive past the CS drop leaves the strong count at two, failing the
    /// assert.
    #[test]
    fn cs_drop_releases_the_bos() {
        let (device, ctx) = cs_on_null_device();
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        let bo = Bo::from_handle(Arc::clone(&device), 0x900);
        cs.add_bo(&bo);
        assert_eq!(Arc::strong_count(&bo), 2);
        drop(cs);
        assert_eq!(Arc::strong_count(&bo), 1);
    }

    /// `cs_flush` runs the submit core and resets the IB, mirroring the C
    /// `lg1xx_cs_flush` (`lg1xx_winsys.c:2003`): the seq comes back from the
    /// submit core and `cs->ib_dw = 0` at `:2015`. The test sets the ring VAs so
    /// the submit core passes its ring-VA guard, maps the cached ring, takes the
    /// `ib == ring_map` self-copy skip in `submit_core` (the C no-op at
    /// `:1922`), then fails the bo-list apply on the null device, so the seq is 0
    /// but the reset still runs. Negative control: dropping the `ib_dw = 0` reset
    /// leaves `used_dw` at two, failing the assert.
    #[test]
    fn cs_flush_resets_the_ib() {
        let (device, mut ctx) = cs_on_null_device();
        // INFALLIBLE: cs_on_null_device returned the sole Arc owner, so get_mut
        // yields Some. The ring VAs are set before Cs::create clones the ctx so
        // the submit core sees nonzero ring VAs (the C plain fields at
        // lg1xx_winsys.c:1061 and :1063).
        Arc::get_mut(&mut ctx)
            .expect("sole owner")
            .set_ring_vas_for_test(0x1000, 0x2000);
        ctx.ring_gfx_bo().cache_map_for_test(ring_len());
        let mut cs = create_stream(&device, &ctx).expect("create");
        assert!(cs.add_dword(0x1));
        assert!(cs.add_dword(0x2));
        assert_eq!(cs.used_dw(), 2);
        let seq = cs.flush();
        assert_eq!(seq, 0);
        assert_eq!(cs.used_dw(), 0);
    }
}
