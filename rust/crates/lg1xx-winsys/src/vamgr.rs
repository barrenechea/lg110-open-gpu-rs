//! The GPU virtual-address manager.
//!
//! This module ports the standalone VA manager (`lg1xx_vamgr.c`), the interval
//! allocator the winsys uses to hand out GPU virtual addresses. It replaces the
//! M0b bump allocator with a real interval manager: 16 KiB alignment,
//! high-window allocation, kernel VA-hole avoidance, fixed-VA reservation and
//! free/reuse.
//!
//! The allocatable space is the high window only, `[high_base, high_end)`,
//! because the LG110 CP fetches the IB and the shader and descriptor tables
//! only from `base_hi=1` VAs. The low window is the kernel's general VA range,
//! used only as the ceiling clamp (`virtual_address_max`). `reserve` refuses a
//! range in the kernel VA hole with the explicit `range_in_hole` guard, and
//! `alloc` is covered by the window since the LG110 window never reaches the hole.
//!
//! The C keeps a sorted free-interval list and a sorted allocated-interval list
//! in `struct lg1xx_vamgr` (`lg1xx_vamgr.c:42`), which the header describes as
//! modeled on `gsgpu_vamgr.c`, a port of `amdgpu_vamgr.c`, and simplified to a
//! single ordered free-interval list (`lg1xx_vamgr.h:13-14`). The Rust mirror
//! keeps both as sorted `Vec<Interval>`, the same interval policy and window,
//! the linked list being an implementation detail. The C `lg1xx_vamgr_destroy`
//! (`lg1xx_vamgr.c:322`) frees the node lists and the manager, and the Rust
//! `VaManager` drops its `Vec`s on drop, so there is no separate destroy method.
//!
//! Unit 15f lands the VA manager. The Device seeding and the shared-manager
//! registry (`va_share`, the `LG1XX_VA_MGR_SHARED` knob) land with the
//! winsys object slice.

/// The kernel VA hole start (`lg1xx_vamgr.c:32`). The kernel header's
/// `LOONGGPU_VA_HOLE_START` (`loonggpu_vm.h:48`) is lower.
const VA_HOLE_START: u64 = 0x8000_0000_0000_0000;
/// The kernel VA hole end (`loonggpu_vm.h:49`, `lg1xx_vamgr.c:33`).
const VA_HOLE_END: u64 = 0xffff_8000_0000_0000;

/// A half-open GPU VA interval `[start, end)`, the C `struct lg1xx_vamgr_node`
/// (`lg1xx_vamgr.c:36`) without its list pointer.
#[derive(Debug)]
struct Interval {
    start: u64,
    end: u64,
}

/// Round `v` up to the next multiple of `a`, which the C requires to be a
/// non-zero power of two (`lg1xx_vamgr.c:51`).
fn align_up(v: u64, a: u64) -> u64 {
    (v.wrapping_add(a).wrapping_sub(1)) & !(a - 1)
}

/// Does `[start, end)` touch the kernel VA hole (`lg1xx_vamgr.c:60`)?
fn range_in_hole(start: u64, end: u64) -> bool {
    start < VA_HOLE_END && end > VA_HOLE_START
}

/// Mirror of the C `struct lg1xx_vamgr` (`lg1xx_vamgr.c:42`), the GPU VA
/// interval manager. The free and allocated lists are sorted by start, the free
/// list canonical so no two free intervals touch.
#[derive(Debug)]
pub struct VaManager {
    #[expect(
        dead_code,
        reason = "the C struct keeps the window record and no code in this slice reads it"
    )]
    high_base: u64,
    #[expect(
        dead_code,
        reason = "the C struct keeps the window record and no code in this slice reads it"
    )]
    high_end: u64,
    align: u64,
    free: Vec<Interval>,
    alloc: Vec<Interval>,
    live: u32,
}

impl VaManager {
    /// Mirror of the C `lg1xx_vamgr_init` (`lg1xx_vamgr.c:203`): build a manager
    /// over the high window, `None` on an invalid parameter.
    #[must_use]
    pub fn new(base: u64, size: u64, align: u64, high_va_offset: u64) -> Option<VaManager> {
        let mut align = align;
        if align == 0 {
            align = 16384;
        }
        if align & (align - 1) != 0 {
            return None;
        }
        let low_end = base.wrapping_add(size);
        if low_end < base {
            return None;
        }
        let mut high_end = (high_va_offset & !0xffff_ffff).wrapping_add(0x1_0000_0000);
        if high_end <= high_va_offset {
            return None;
        }
        if high_va_offset < base {
            return None;
        }
        if high_end > low_end {
            high_end = low_end;
        }
        if high_end <= high_va_offset {
            return None;
        }
        let mut mgr = VaManager {
            high_base: high_va_offset,
            high_end,
            align,
            free: Vec::new(),
            alloc: Vec::new(),
            live: 0,
        };
        mgr.free_list_insert(high_va_offset, high_end);
        Some(mgr)
    }

    /// Mirror of the C `lg1xx_vamgr_alloc` (`lg1xx_vamgr.c:248`): allocate an
    /// aligned range from the high window, 0 when the window is exhausted.
    #[must_use]
    pub fn alloc(&mut self, size: u64) -> u64 {
        if size == 0 {
            return 0;
        }
        let size = align_up(size, self.align);
        if size == 0 {
            return 0;
        }
        let Some((idx, aligned)) = self.find_free(size) else {
            return 0;
        };
        self.carve(idx, aligned, size)
    }

    /// Mirror of the C `lg1xx_vamgr_reserve` (`lg1xx_vamgr.c:268`): reserve the
    /// fixed range `[va, va + size)`, 0 when it is unaligned, out of bounds,
    /// overlapping or in the VA hole.
    #[must_use]
    pub fn reserve(&mut self, va: u64, size: u64) -> u64 {
        if size == 0 {
            return 0;
        }
        if va % self.align != 0 {
            return 0;
        }
        let size = align_up(size, self.align);
        if size == 0 {
            return 0;
        }
        let end = va.wrapping_add(size);
        if end < va {
            return 0;
        }
        if range_in_hole(va, end) {
            return 0;
        }
        for (idx, interval) in self.free.iter().enumerate() {
            if va >= interval.start && end <= interval.end {
                return self.carve(idx, va, size);
            }
        }
        0
    }

    /// Mirror of the C `lg1xx_vamgr_free` (`lg1xx_vamgr.c:301`): release a range
    /// returned by `alloc` or `reserve`, false when `va` is not a live base and
    /// false for `va == 0` even when `0` is a live base.
    #[must_use]
    pub fn free(&mut self, va: u64) -> bool {
        if va == 0 {
            return false;
        }
        let Some(pos) = self.alloc.iter().position(|i| i.start == va) else {
            return false;
        };
        let start = self.alloc[pos].start;
        let end = self.alloc[pos].end;
        self.alloc.remove(pos);
        self.free_list_insert(start, end);
        self.live = self.live.wrapping_sub(1);
        true
    }

    /// Mirror of the C `lg1xx_vamgr_live_count` (`lg1xx_vamgr.c:341`): the number
    /// of live allocated intervals. The C `!mgr` guard at `:343` is carried by the
    /// reference type, a reference is never null.
    #[must_use]
    pub fn live_count(&self) -> u32 {
        self.live
    }

    /// Insert `[start, end)` into the sorted free list, merging with adjacent
    /// intervals so the list stays canonical (`lg1xx_vamgr.c:80`).
    fn free_list_insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let pos = self
            .free
            .iter()
            .position(|i| i.start >= start)
            .unwrap_or(self.free.len());
        if pos > 0 && self.free[pos - 1].end == start {
            self.free[pos - 1].end = end;
            if pos < self.free.len() && self.free[pos].start == end {
                self.free[pos - 1].end = self.free[pos].end;
                self.free.remove(pos);
            }
            return;
        }
        if pos < self.free.len() && self.free[pos].start == end {
            self.free[pos].start = start;
            return;
        }
        self.free.insert(pos, Interval { start, end });
    }

    /// Insert an interval into the sorted allocated list (`lg1xx_vamgr.c:127`).
    fn alloc_list_insert(&mut self, interval: Interval) {
        let pos = self
            .alloc
            .iter()
            .position(|i| i.start >= interval.start)
            .unwrap_or(self.alloc.len());
        self.alloc.insert(pos, interval);
    }

    /// Carve `[start, start + size)` out of the free interval at `fn_index` and
    /// return the aligned start (`lg1xx_vamgr.c:155`).
    fn carve(&mut self, fn_index: usize, start: u64, size: u64) -> u64 {
        let fn_start = self.free[fn_index].start;
        let fn_end = self.free[fn_index].end;
        self.free.remove(fn_index);
        if fn_start < start {
            self.free_list_insert(fn_start, start);
        }
        let carved_end = start.wrapping_add(size);
        if carved_end < fn_end {
            self.free_list_insert(carved_end, fn_end);
        }
        self.alloc_list_insert(Interval {
            start,
            end: carved_end,
        });
        self.live = self.live.wrapping_add(1);
        start
    }

    /// Find the first free interval that can hold `size` aligned bytes,
    /// returning its index and the aligned start (`lg1xx_vamgr.c:187`).
    fn find_free(&self, size: u64) -> Option<(usize, u64)> {
        for (idx, interval) in self.free.iter().enumerate() {
            let aligned = align_up(interval.start, self.align);
            if aligned.wrapping_add(size) <= interval.end {
                return Some((idx, aligned));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard LG110 window: low `[0x10_0000, 0xff_fff0_0000)`, high
    /// `[0x1_0000_0000, 0x2_0000_0000)`, 16 KiB alignment.
    fn std_mgr() -> VaManager {
        VaManager::new(0x10_0000, 0xff_ffe0_0000, 16384, 0x1_0000_0000).expect("valid manager")
    }

    /// `new` rejects a non-power-of-two alignment, a `base + size` overflow and a
    /// high window below the low base. Negative control: reverting the
    /// power-of-two guard turns the first `None` into `Some`, and reverting the
    /// `high_va_offset < base` guard turns the third into `Some`. The overflow
    /// guard is not a sharp control on its own: the `high_va_offset < base`
    /// guard also rejects the overflow input, so that assert stays green with
    /// the overflow guard dropped.
    #[test]
    fn init_rejects_invalid_parameters() {
        assert!(VaManager::new(0x10_0000, 0xff_fef0_0000, 3, 0x1_0000_0000).is_none());
        assert!(VaManager::new(u64::MAX, 2, 16384, 0x1_0000_0000).is_none());
        assert!(VaManager::new(0x2_0000_0000, 0x1_0000_0000, 16384, 0x1_0000_0000).is_none());
    }

    /// A zero alignment defaults to 16 KiB before the power-of-two check, so the
    /// manager still allocates. Negative control: dropping the default leaves
    /// `align` 0 and the power-of-two check underflows on `align - 1` in a debug
    /// build, so the test fails before it allocates.
    #[test]
    fn init_defaults_zero_align_to_16k() {
        let mut mgr = VaManager::new(0x10_0000, 0xff_fef0_0000, 0, 0x1_0000_0000)
            .expect("zero align defaults to 16 KiB");
        let va = mgr.alloc(4096);
        assert_eq!(va, 0x1_0000_0000);
        assert_eq!(va % 16384, 0);
    }

    /// `new` rejects a high window that clamps to empty, when the low ceiling
    /// `low_end` sits at or below `high_va_offset`. Negative control: dropping the
    /// second `high_end <= high_va_offset` guard returns Some with an empty free
    /// list instead of None.
    #[test]
    fn init_rejects_a_clamped_empty_high_window() {
        assert!(VaManager::new(0, 0x1_0000_0000, 16384, 0x1_0000_0000).is_none());
    }

    /// `alloc` rounds the base up to the alignment and is first-fit, so a second
    /// alloc follows the first. Negative control: dropping the `align_up` in
    /// `find_free` returns the unaligned base, and dropping the high leftover
    /// re-insert in `carve` makes the second alloc return 0.
    #[test]
    fn alloc_aligns_up_and_is_first_fit() {
        let mut mgr =
            VaManager::new(0x10_0000, 0xff_fef0_0000, 16384, 0x1_0000_1000).expect("valid manager");
        let a = mgr.alloc(4096);
        assert_eq!(a, 0x1_0000_4000);
        assert_eq!(a % 16384, 0);
        let b = mgr.alloc(16384);
        assert_eq!(b, 0x1_0000_8000);
    }

    /// `reserve` carves a middle range, `free` returns it, and the next `alloc`
    /// reuses the window start because `carve` re-inserted the low leftover.
    /// Negative control: dropping the low leftover re-insert in `carve` loses
    /// `[0x1_0000_0000, 0x1_0000_4000)`, the freed range merges only into the
    /// high leftover, and the alloc returns `0x1_0000_4000` instead of the start.
    #[test]
    fn carve_low_leftover_merges_on_free() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.reserve(0x1_0000_4000, 0x4000), 0x1_0000_4000);
        assert!(mgr.free(0x1_0000_4000));
        assert_eq!(mgr.alloc(0x4000), 0x1_0000_0000);
    }

    /// `alloc` returns 0 when the high window cannot hold the size. Negative
    /// control: dropping the `aligned + size <= end` bound in `find_free` hands
    /// out the leftover and the second alloc returns a base instead of 0.
    #[test]
    fn alloc_returns_zero_when_the_window_is_exhausted() {
        let mut mgr =
            VaManager::new(0, 0x1_0000_5000, 16384, 0x1_0000_0000).expect("valid manager");
        assert_eq!(mgr.alloc(16384), 0x1_0000_0000);
        assert_eq!(mgr.alloc(16384), 0);
    }

    /// `alloc` rejects a zero size and a size whose `align_up` wraps to 0. The
    /// zero case is caught by the first `size == 0` guard, which the post-`align_up`
    /// guard also catches since `align_up(0, align)` is 0, so the zero assert stays
    /// green with either guard dropped. Negative control: dropping the post-`align_up`
    /// `size == 0` guard carves an empty interval and returns the aligned base for
    /// the wrapping size.
    #[test]
    fn alloc_rejects_a_zero_or_wrapping_size() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.alloc(0), 0);
        assert_eq!(mgr.alloc(u64::MAX), 0);
    }

    /// `reserve` returns `va` when the aligned range fits, and 0 when it is
    /// unaligned or runs past the high window. The two bad ranges run against
    /// the fresh window so each reaches its own guard. Negative control:
    /// dropping the `va % align` check accepts the unaligned base, and dropping
    /// the `end <= interval.end` bound accepts the over-long range.
    #[test]
    fn reserve_returns_va_and_rejects_bad_ranges() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.reserve(0x1_0000_1000, 0x3_0000), 0);
        assert_eq!(mgr.reserve(0x1_0000_0000, 0x1_0001_0000), 0);
        assert_eq!(mgr.reserve(0x1_0000_0000, 0x3_0000), 0x1_0000_0000);
    }

    /// `reserve` refuses a VA in the kernel VA hole even when the high window
    /// reaches it, which the standard window never does. Negative control:
    /// dropping the `range_in_hole` guard carves the hole VA and returns the
    /// base instead of 0.
    #[test]
    fn reserve_rejects_a_va_in_the_hole() {
        let mut mgr = VaManager::new(
            0x8000_0000_0000_0000,
            0x1_0000_0000,
            16384,
            0x8000_0000_0000_0000,
        )
        .expect("valid manager");
        assert_eq!(mgr.reserve(0x8000_0000_0000_0000, 0x1000), 0);
    }

    /// `reserve` rejects a range whose `va + size` wraps past `u64::MAX`.
    /// Negative control: dropping the `end < va` guard returns the wrapped base
    /// instead of 0, because the wrapped end 0 passes the containment check and
    /// carves a rolled range.
    #[test]
    fn reserve_rejects_an_overflowing_range() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.reserve(0xffff_ffff_ffff_c000, 0x4000), 0);
    }

    /// `reserve` rejects a range overlapping an earlier reservation, because the
    /// free-list containment check refuses a range that starts below the free
    /// interval. Negative control: dropping the `va >= interval.start` bound
    /// carves the overlap and returns the base instead of 0.
    #[test]
    fn reserve_rejects_an_overlapping_range() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.reserve(0x1_0000_0000, 0x8000), 0x1_0000_0000);
        assert_eq!(mgr.reserve(0x1_0000_4000, 0x8000), 0);
    }

    /// `reserve` rejects a zero size and a size whose `align_up` wraps to 0. The
    /// zero case is caught by the first `size == 0` guard, which the post-`align_up`
    /// guard also catches since `align_up(0, align)` is 0, so the zero assert stays
    /// green with either guard dropped. Negative control: dropping the post-`align_up`
    /// `size == 0` guard returns the aligned base for the wrapping size.
    #[test]
    fn reserve_rejects_a_zero_or_wrapping_size() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.reserve(0x1_0000_0000, 0), 0);
        assert_eq!(mgr.reserve(0x1_0000_0000, u64::MAX), 0);
    }

    /// `free` releases a live range so the next `alloc` reuses its base, and a
    /// second `free` of the same base finds nothing. Negative control: dropping
    /// the `free_list_insert` in `free` makes the re-alloc return the next base
    /// instead of the freed one.
    #[test]
    fn free_releases_and_reuses_the_range() {
        let mut mgr = std_mgr();
        let va = mgr.alloc(16384);
        assert_eq!(va, 0x1_0000_0000);
        assert!(mgr.free(va));
        assert_eq!(mgr.live_count(), 0);
        assert!(!mgr.free(va));
        assert_eq!(mgr.alloc(16384), 0x1_0000_0000);
    }

    /// `free` rejects a zero VA, which a `high_base == 0` manager can hand out
    /// as a live base. Negative control: dropping the `va == 0` guard frees the
    /// interval at start 0 and returns true instead of false.
    #[test]
    fn free_rejects_a_zero_va() {
        let mut mgr = VaManager::new(0, 0x1_0000_0000, 16384, 0).expect("valid manager");
        assert_eq!(mgr.alloc(16384), 0);
        assert_eq!(mgr.live_count(), 1);
        assert!(!mgr.free(0));
    }

    /// `live_count` tracks the live allocations. Negative control: dropping the
    /// `live` increment in `carve` or the decrement in `free` breaks the count.
    #[test]
    fn live_count_tracks_allocations() {
        let mut mgr = std_mgr();
        assert_eq!(mgr.live_count(), 0);
        let a = mgr.alloc(16384);
        let b = mgr.alloc(16384);
        assert_eq!(mgr.live_count(), 2);
        assert!(mgr.free(a));
        assert!(mgr.free(b));
        assert_eq!(mgr.live_count(), 0);
    }

    /// `carve` wraps the live count at `u32::MAX`, matching the C `unsigned`
    /// increment (`lg1xx_vamgr.c:181`). Negative control: plain `+=` panics in a
    /// debug build at the overflow instead of wrapping to 0.
    #[test]
    fn live_count_wraps_at_u32_max() {
        let mut mgr = std_mgr();
        mgr.live = u32::MAX;
        assert_eq!(mgr.alloc(16384), 0x1_0000_0000);
        assert_eq!(mgr.live_count(), 0);
    }

    /// `free` wraps the live count down through zero, matching the C `unsigned`
    /// decrement (`lg1xx_vamgr.c:314`). Negative control: plain `-=` panics in a
    /// debug build at the underflow instead of wrapping to `u32::MAX`.
    #[test]
    fn free_wraps_the_live_count_at_zero() {
        let mut mgr = std_mgr();
        let va = mgr.alloc(16384);
        mgr.live = 0;
        assert!(mgr.free(va));
        assert_eq!(mgr.live_count(), u32::MAX);
    }
}
