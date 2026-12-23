//! The draw packet surface (unit 40), mirroring the functions of `lg1xx_state.c`
//! that write the 128 state dwords and the command buffers around them. The C side
//! reads the options and passes them as values.
//!
//! `slots` is always the 128 dwords of a C `struct lg1xx_draw_state`. The functions
//! that fill a whole state or command buffer build it in a local and copy it out,
//! because the C callers pass stack memory that nobody has written yet.

use std::ptr;

use lg1xx_hw::apply::{self, CbSurfaceGates};
use lg1xx_hw::slots::{DRAW_PKG_DWORDS, IB_DWORDS, IB_DWORDS_DUAL, STATE_SLOTS};
use lg1xx_hw::types::{Draw1Params, Draw2TexParams, DrawState, PipeFbZbuf};

/// The C ABI form of the C `struct lg1xx_draw1_params` (`lg1xx_state.h:371`), with
/// the two depth surface values in place of the pointer.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Draw1ParamsC {
    pub clear_r: f32,
    pub clear_g: f32,
    pub clear_b: f32,
    pub clear_a: f32,
    pub cb_va: u64,
    pub vs_va: u64,
    pub fs_va: u64,
    pub arena_va: u64,
    pub cb_width: u32,
    pub cb_height: u32,
    pub cb_pitch: u32,
    pub is_offscreen: u32,
    pub zbuf_va: u64,
    pub zbuf_srd_format: u32,
    pub scissor_min_x: u16,
    pub scissor_max_x: u16,
    pub scissor_min_y: u16,
    pub scissor_max_y: u16,
    pub scissor_enable: u8,
    pub cb_srd_format: u32,
}

impl Draw1ParamsC {
    fn to_hw(self) -> Draw1Params {
        Draw1Params {
            clear_r: self.clear_r,
            clear_g: self.clear_g,
            clear_b: self.clear_b,
            clear_a: self.clear_a,
            cb_va: self.cb_va,
            vs_va: self.vs_va,
            fs_va: self.fs_va,
            arena_va: self.arena_va,
            cb_width: self.cb_width,
            cb_height: self.cb_height,
            cb_pitch: self.cb_pitch,
            is_offscreen: self.is_offscreen,
            zbuf: Some(PipeFbZbuf {
                base_va: self.zbuf_va,
                srd_format: self.zbuf_srd_format,
                ..PipeFbZbuf::default()
            }),
            scissor_min_x: self.scissor_min_x,
            scissor_max_x: self.scissor_max_x,
            scissor_min_y: self.scissor_min_y,
            scissor_max_y: self.scissor_max_y,
            scissor_enable: self.scissor_enable,
            cb_srd_format: self.cb_srd_format,
        }
    }
}

/// The options that the C `lg1xx_draw_state_build_draw1` (`lg1xx_state.c:259`)
/// reads, resolved by the C side.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Draw1GatesC {
    pub rb_swap_fix: u32,
    pub clear_dbctrl: bool,
    pub pad_256: bool,
    pub pack_wh_legacy: bool,
    pub cb_geom_hw49: bool,
    pub pitch_unify: bool,
    pub pitch_min64: bool,
}

impl Draw1GatesC {
    fn to_hw(self) -> CbSurfaceGates {
        CbSurfaceGates {
            pitch_unify: self.pitch_unify,
            pitch_min64: self.pitch_min64,
            pack_wh_legacy: self.pack_wh_legacy,
            cb_geom_hw49: self.cb_geom_hw49,
            pad_256: self.pad_256,
            rb_swap_fix: self.rb_swap_fix,
            ..CbSurfaceGates::default()
        }
    }
}

/// Build a whole state and copy it to `slots`.
///
/// # Safety
///
/// Supply NULL or an aligned `slots` valid for writes of 128 dwords.
unsafe fn fill_state(slots: *mut u32, build: impl FnOnce(&mut DrawState)) {
    if slots.is_null() {
        return;
    }
    let mut state = DrawState::default();
    build(&mut state);
    // SAFETY: slots is non-NULL, aligned and valid for writes of STATE_SLOTS dwords,
    // and the local does not overlap it.
    unsafe { ptr::copy_nonoverlapping(state.slots.as_ptr(), slots, STATE_SLOTS) };
}

/// Borrow the state at `slots` for one change.
///
/// # Safety
///
/// Supply NULL or an aligned `slots` valid for reads and writes of 128 initialized
/// dwords that nothing else accesses during the call.
unsafe fn edit_state(slots: *mut u32, edit: impl FnOnce(&mut DrawState)) {
    // SAFETY: slots is NULL or holds the 128 initialized dwords of a DrawState, which
    // is repr(C) over them, and nothing else accesses them.
    if let Some(state) = unsafe { slots.cast::<DrawState>().as_mut() } {
        edit(state);
    }
}

/// Build `N` dwords and copy them to `out` when `max_dw` allows it. Return the
/// number of dwords written.
///
/// # Safety
///
/// Supply NULL or an aligned `out` valid for writes of `max_dw` dwords.
unsafe fn emit_dwords<const N: usize>(
    out: *mut u32,
    max_dw: u32,
    build: impl FnOnce(&mut [u32; N]) -> usize,
) -> u32 {
    // INFALLIBLE: usize has 64 bits on every target of this crate.
    if out.is_null() || usize::try_from(max_dw).unwrap_or(0) < N {
        return 0;
    }
    let mut dwords = [0; N];
    let count = build(&mut dwords);
    // SAFETY: out is non-NULL, aligned and valid for writes of max_dw dwords, which is
    // at least N, and the local does not overlap it.
    unsafe { ptr::copy_nonoverlapping(dwords.as_ptr(), out, N) };
    // INFALLIBLE: count is at most IB_DWORDS_DUAL.
    u32::try_from(count).unwrap_or(0)
}

/// Fill a state with the captured defaults.
///
/// Mirrors the C `lg1xx_draw_state_init` (`lg1xx_state.c:43`). NULL does nothing.
///
/// # Safety
///
/// Supply NULL or an aligned `slots` valid for writes of 128 dwords. They may be
/// uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_init(slots: *mut u32) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, apply::draw_state_init) };
}

/// Write the draw initiator.
///
/// Mirrors the C `lg1xx_draw_state_set_initiator` (`lg1xx_state.c:85`).
/// `clear_ia_bit22` is the value of `LG1XX_TEST_CLEAR_IA_BIT22`, which changes
/// nothing: the bit it clears is never set. NULL does nothing.
///
/// # Safety
///
/// Supply NULL or an aligned `slots` valid for reads and writes of 128 initialized
/// dwords that nothing else accesses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_initiator(
    slots: *mut u32,
    prim: u32,
    num_attrs: u32,
    varying: u32,
    clear_ia_bit22: bool,
) {
    let edit =
        |s: &mut DrawState| apply::set_initiator(s, prim, num_attrs, varying, clear_ia_bit22);
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, edit) };
}

/// Write the vertex count.
///
/// Mirrors the C `lg1xx_draw_state_set_vertex_count` (`lg1xx_state.c:106`). NULL
/// does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_set_initiator`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_vertex_count(slots: *mut u32, n: u32) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_vertex_count(s, n)) };
}

/// Write a GPU VA to the slot pair at `lo_slot`.
///
/// Mirrors the C `lg1xx_draw_state_set_va` (`lg1xx_state.c:124`). NULL, or a
/// `lo_slot` above 126, does nothing. C writes past the state there.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_set_initiator`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_va(slots: *mut u32, lo_slot: u32, va: u64) {
    // INFALLIBLE: usize has 64 bits on every target of this crate.
    let lo_slot = usize::try_from(lo_slot).unwrap_or(STATE_SLOTS);
    if lo_slot >= STATE_SLOTS - 1 {
        return;
    }
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_va(s, lo_slot, va)) };
}

/// Write the descriptor table VAs of an arena.
///
/// Mirrors the C `lg1xx_draw_state_set_desc_table` (`lg1xx_state.c:132`). NULL does
/// nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_set_initiator`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_desc_table(slots: *mut u32, arena_va: u64) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_desc_table(s, arena_va)) };
}

/// Write the VS and FS program VAs that are not 0.
///
/// Mirrors the C `lg1xx_draw_state_set_event_va` (`lg1xx_state.c:149`). NULL does
/// nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_set_initiator`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_event_va(slots: *mut u32, va1: u64, va2: u64) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_event_va(s, va1, va2)) };
}

/// Write the fixed values of a draw to a bound render surface.
///
/// Mirrors the C `lg1xx_draw_state_set_x11_patches` (`lg1xx_state.c:159`). NULL does
/// nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_set_initiator`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_x11_patches(slots: *mut u32, cb_va: u64) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_x11_patches(s, cb_va)) };
}

/// Write the 130-dword DRAW packet of a state and return its length.
///
/// Mirrors the C `lg1xx_draw_state_emit` (`lg1xx_state.c:199`). A `max_dw` below the
/// length, or a NULL pointer, writes nothing and returns 0.
///
/// # Safety
///
/// Supply NULL or an aligned `slots` valid for reads of 128 initialized dwords. Supply
/// NULL or an aligned `out` valid for writes of `max_dw` dwords, which may be
/// uninitialized. Nothing else accesses either during the call, and they do not
/// overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_emit(
    slots: *const u32,
    out: *mut u32,
    max_dw: u32,
) -> u32 {
    // SAFETY: slots is NULL or holds the 128 initialized dwords of a DrawState.
    let Some(state) = (unsafe { slots.cast::<DrawState>().as_ref() }) else {
        return 0;
    };
    let build = |dwords: &mut [u32; DRAW_PKG_DWORDS]| apply::emit(state, dwords, DRAW_PKG_DWORDS);
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { emit_dwords(out, max_dw, build) }
}

/// Write the 144-dword command buffer of one draw and return its length.
///
/// Mirrors the C `lg1xx_draw_state_emit_ib` (`lg1xx_state.c:216`). A `max_dw` below
/// the length, or a NULL pointer, writes nothing and returns 0.
///
/// # Safety
///
/// The rules of [`lg1xx_rs_draw_state_emit`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_emit_ib(
    slots: *const u32,
    out: *mut u32,
    max_dw: u32,
) -> u32 {
    // SAFETY: slots is NULL or holds the 128 initialized dwords of a DrawState.
    let Some(state) = (unsafe { slots.cast::<DrawState>().as_ref() }) else {
        return 0;
    };
    let build = |dwords: &mut [u32; IB_DWORDS]| apply::emit_ib(state, dwords, IB_DWORDS);
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { emit_dwords(out, max_dw, build) }
}

/// Fill a state with the clear draw.
///
/// Mirrors the C `lg1xx_draw_state_build_draw1` (`lg1xx_state.c:259`). A NULL pointer
/// does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_init`]. `params` and `gates` are each
/// NULL or point to an initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_build_draw1(
    slots: *mut u32,
    params: *const Draw1ParamsC,
    gates: *const Draw1GatesC,
) {
    // SAFETY: params is NULL or points to an initialized struct.
    let params = unsafe { params.as_ref() };
    // SAFETY: gates is NULL or points to an initialized struct.
    let gates = unsafe { gates.as_ref() };
    let (Some(params), Some(gates)) = (params, gates) else {
        return;
    };
    let build = |s: &mut DrawState| {
        apply::build_draw1(s, &params.to_hw(), gates.to_hw(), gates.clear_dbctrl);
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, build) };
}

/// Write the 272-dword command buffer of a clear draw with the default color and a
/// second draw, and return its length.
///
/// Mirrors the C `lg1xx_draw_state_emit_ib_dual` (`lg1xx_state.c:443`). A `max_dw`
/// below the length, or a NULL pointer, writes nothing and returns 0.
///
/// # Safety
///
/// The rules of [`lg1xx_rs_draw_state_emit`], with `draw2` for `slots`. `gates` is NULL
/// or points to an initialized struct outside `out`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_emit_ib_dual(
    draw2: *const u32,
    arena_va: u64,
    event1_va: u64,
    event2_va: u64,
    cb_va: u64,
    out: *mut u32,
    max_dw: u32,
    gates: *const Draw1GatesC,
) -> u32 {
    // SAFETY: draw2 is NULL or holds the 128 initialized dwords of a DrawState.
    let draw2 = unsafe { draw2.cast::<DrawState>().as_ref() };
    // SAFETY: gates is NULL or points to an initialized struct.
    let gates = unsafe { gates.as_ref() };
    let (Some(draw2), Some(gates)) = (draw2, gates) else {
        return 0;
    };
    let build = |dwords: &mut [u32; IB_DWORDS_DUAL]| {
        apply::emit_ib_dual(
            draw2,
            arena_va,
            event1_va,
            event2_va,
            cb_va,
            dwords,
            IB_DWORDS_DUAL,
            gates.to_hw(),
            gates.clear_dbctrl,
        )
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { emit_dwords(out, max_dw, build) }
}

/// Write the 272-dword command buffer of a clear draw and a second draw, with a
/// preamble before each, and return its length.
///
/// Mirrors the C `lg1xx_draw_state_emit_ib_dual_tex` (`lg1xx_state.c:485`). A `max_dw`
/// below the length, or a NULL pointer, writes nothing and returns 0.
///
/// # Safety
///
/// The rules of [`lg1xx_rs_draw_state_emit`], with `draw2` for `slots`. `draw1` and
/// `gates` are each NULL or point to an initialized struct outside `out`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_emit_ib_dual_tex(
    draw2: *const u32,
    draw1: *const Draw1ParamsC,
    out: *mut u32,
    max_dw: u32,
    gates: *const Draw1GatesC,
) -> u32 {
    // SAFETY: draw2 is NULL or holds the 128 initialized dwords of a DrawState.
    let draw2 = unsafe { draw2.cast::<DrawState>().as_ref() };
    // SAFETY: draw1 is NULL or points to an initialized struct.
    let draw1 = unsafe { draw1.as_ref() };
    // SAFETY: gates is NULL or points to an initialized struct.
    let gates = unsafe { gates.as_ref() };
    let (Some(draw2), Some(draw1), Some(gates)) = (draw2, draw1, gates) else {
        return 0;
    };
    let build = |dwords: &mut [u32; IB_DWORDS_DUAL]| {
        apply::emit_ib_dual_tex(
            draw2,
            &draw1.to_hw(),
            dwords,
            IB_DWORDS_DUAL,
            gates.to_hw(),
            gates.clear_dbctrl,
        )
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { emit_dwords(out, max_dw, build) }
}

/// Fill a state with the clear draw in the default color.
///
/// Mirrors the C `lg1xx_draw_state_set_draw1` (`lg1xx_state.c:523`). A NULL pointer
/// does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_init`]. `gates` is NULL or points to an
/// initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_set_draw1(
    slots: *mut u32,
    arena_va: u64,
    event1_va: u64,
    event2_va: u64,
    cb_va: u64,
    gates: *const Draw1GatesC,
) {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return;
    };
    let build = |s: &mut DrawState| {
        apply::set_draw1(
            s,
            arena_va,
            event1_va,
            event2_va,
            cb_va,
            gates.to_hw(),
            gates.clear_dbctrl,
        );
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, build) };
}

/// Fill a state with the textured quad draw.
///
/// Mirrors the C `lg1xx_draw_state_build_draw2_tex` (`lg1xx_state.c:548`). A
/// `vertex_count` of 0 means 6. NULL does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_draw_state_init`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_draw_state_build_draw2_tex(
    slots: *mut u32,
    cb_va: u64,
    vs_va: u64,
    fs_va: u64,
    arena_va: u64,
    vertex_count: u32,
    rb_swap_fix: u32,
) {
    let params = Draw2TexParams {
        cb_va,
        vs_va,
        fs_va,
        arena_va,
        vertex_count,
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, |s| apply::build_draw2_tex(s, &params, rb_swap_fix)) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{assert_layout_probe, c_type_of, field_probe_lines};
    use std::mem::{MaybeUninit, align_of, offset_of, size_of};

    const PARAMS: Draw1ParamsC = Draw1ParamsC {
        clear_r: 0.25,
        clear_g: 0.5,
        clear_b: 0.75,
        clear_a: 1.0,
        cb_va: 0x1_2000_0000,
        vs_va: 0x1_0500_0000,
        fs_va: 0x1_0500_4000,
        arena_va: 0x1_0400_0000,
        cb_width: 800,
        cb_height: 600,
        cb_pitch: 0,
        is_offscreen: 0,
        zbuf_va: 0x1_3000_0000,
        zbuf_srd_format: 0x2500_0000,
        scissor_min_x: 1,
        scissor_max_x: 2,
        scissor_min_y: 3,
        scissor_max_y: 4,
        scissor_enable: 1,
        cb_srd_format: 0,
    };

    const GATES: Draw1GatesC = Draw1GatesC {
        rb_swap_fix: 1,
        clear_dbctrl: true,
        pad_256: false,
        pack_wh_legacy: false,
        cb_geom_hw49: false,
        pitch_unify: true,
        pitch_min64: false,
    };

    /// Runs `fill` on a state nobody has written and returns it.
    fn filled(fill: impl FnOnce(*mut u32)) -> DrawState {
        let mut state = MaybeUninit::<DrawState>::uninit();
        fill(state.as_mut_ptr().cast());
        // SAFETY: fill wrote every slot.
        unsafe { state.assume_init() }
    }

    /// Runs `emit` on a buffer nobody has written, with `max_dw` equal to its length.
    fn emitted<const N: usize>(emit: impl FnOnce(*mut u32, u32) -> u32) -> [u32; N] {
        let mut out = MaybeUninit::<[u32; N]>::uninit();
        let max_dw = u32::try_from(N).unwrap();
        assert_eq!(emit(out.as_mut_ptr().cast(), max_dw), max_dw);
        // SAFETY: emit returned N, so it wrote every dword.
        unsafe { out.assume_init() }
    }

    fn defaults() -> DrawState {
        // SAFETY: filled passes a writable state.
        filled(|slots| unsafe { lg1xx_rs_draw_state_init(slots) })
    }

    /// Negative control: a state read from `slots` in place of the local fails in Miri.
    #[test]
    fn the_filling_entries_take_uninitialized_memory() {
        let mut want = DrawState::default();
        apply::draw_state_init(&mut want);
        assert_eq!(defaults(), want);

        apply::build_draw1(&mut want, &PARAMS.to_hw(), GATES.to_hw(), true);
        // SAFETY: filled passes a writable state, and both structs are initialized.
        let got =
            filled(|slots| unsafe { lg1xx_rs_draw_state_build_draw1(slots, &PARAMS, &GATES) });
        assert_eq!(got, want);

        apply::set_draw1(&mut want, 1, 2, 3, 4, GATES.to_hw(), true);
        // SAFETY: filled passes a writable state, and the gates are initialized.
        let got =
            filled(|slots| unsafe { lg1xx_rs_draw_state_set_draw1(slots, 1, 2, 3, 4, &GATES) });
        assert_eq!(got, want);

        let params = Draw2TexParams {
            cb_va: 1,
            vs_va: 2,
            fs_va: 3,
            arena_va: 4,
            vertex_count: 5,
        };
        apply::build_draw2_tex(&mut want, &params, 1);
        // SAFETY: filled passes a writable state.
        let got =
            filled(|slots| unsafe { lg1xx_rs_draw_state_build_draw2_tex(slots, 1, 2, 3, 4, 5, 1) });
        assert_eq!(got, want);
    }

    #[test]
    fn the_emitters_take_uninitialized_memory() {
        let state = defaults();
        let slots = state.slots.as_ptr();

        let mut want = [0; DRAW_PKG_DWORDS];
        apply::emit(&state, &mut want, DRAW_PKG_DWORDS);
        // SAFETY: slots is a state, and emitted passes max_dw writable dwords.
        let got = emitted(|out, max_dw| unsafe { lg1xx_rs_draw_state_emit(slots, out, max_dw) });
        assert_eq!(got, want);

        let mut want = [0; IB_DWORDS];
        apply::emit_ib(&state, &mut want, IB_DWORDS);
        // SAFETY: slots is a state, and emitted passes max_dw writable dwords.
        let got = emitted(|out, max_dw| unsafe { lg1xx_rs_draw_state_emit_ib(slots, out, max_dw) });
        assert_eq!(got, want);

        let mut want = [0; IB_DWORDS_DUAL];
        let hw = GATES.to_hw();
        apply::emit_ib_dual(&state, 1, 2, 3, 4, &mut want, IB_DWORDS_DUAL, hw, true);
        // SAFETY: slots is a state, the gates are initialized, and emitted passes max_dw
        // writable dwords.
        let got = emitted(|out, max_dw| unsafe {
            lg1xx_rs_draw_state_emit_ib_dual(slots, 1, 2, 3, 4, out, max_dw, &GATES)
        });
        assert_eq!(got, want);

        let params = PARAMS.to_hw();
        apply::emit_ib_dual_tex(&state, &params, &mut want, IB_DWORDS_DUAL, hw, true);
        // SAFETY: slots is a state, both structs are initialized, and emitted passes max_dw
        // writable dwords.
        let got = emitted(|out, max_dw| unsafe {
            lg1xx_rs_draw_state_emit_ib_dual_tex(slots, &PARAMS, out, max_dw, &GATES)
        });
        assert_eq!(got, want);
    }

    /// Negative control: a compare with one dword less writes past the first `max_dw`.
    #[test]
    fn a_short_or_null_output_is_left_alone() {
        let state = defaults();
        let slots = state.slots.as_ptr();
        let mut buffer = [7; IB_DWORDS_DUAL];
        for (out, short) in [(buffer.as_mut_ptr(), 1), (ptr::null_mut(), 0)] {
            let max_dw = |full: usize| u32::try_from(full - short).unwrap();
            // SAFETY: out is NULL or holds more than max_dw dwords, and slots is a state.
            let count = unsafe { lg1xx_rs_draw_state_emit(slots, out, max_dw(DRAW_PKG_DWORDS)) };
            assert_eq!(count, 0);
            // SAFETY: as above.
            let count = unsafe { lg1xx_rs_draw_state_emit_ib(slots, out, max_dw(IB_DWORDS)) };
            assert_eq!(count, 0);
            let dual = max_dw(IB_DWORDS_DUAL);
            // SAFETY: as above, and the gates are initialized.
            let count =
                unsafe { lg1xx_rs_draw_state_emit_ib_dual(slots, 1, 2, 3, 4, out, dual, &GATES) };
            assert_eq!(count, 0);
            // SAFETY: as above, and both structs are initialized.
            let count =
                unsafe { lg1xx_rs_draw_state_emit_ib_dual_tex(slots, &PARAMS, out, dual, &GATES) };
            assert_eq!(count, 0);
        }
        assert_eq!(buffer, [7; IB_DWORDS_DUAL]);
    }

    #[test]
    fn null_inputs_write_nothing() {
        let state = defaults();
        let slots = state.slots.as_ptr();
        let mut buffer = [7; IB_DWORDS_DUAL];
        let out = buffer.as_mut_ptr();
        let max_dw = u32::try_from(IB_DWORDS_DUAL).unwrap();
        let none = ptr::null();
        // SAFETY: each entry accepts NULL, and out holds max_dw dwords.
        assert_eq!(unsafe { lg1xx_rs_draw_state_emit(none, out, max_dw) }, 0);
        // SAFETY: as above.
        assert_eq!(unsafe { lg1xx_rs_draw_state_emit_ib(none, out, max_dw) }, 0);
        for (draw2, gates) in [(none, ptr::from_ref(&GATES)), (slots, ptr::null())] {
            // SAFETY: as above, with a valid state or gates for the other pointer.
            let count =
                unsafe { lg1xx_rs_draw_state_emit_ib_dual(draw2, 1, 2, 3, 4, out, max_dw, gates) };
            assert_eq!(count, 0);
            // SAFETY: as above.
            let count =
                unsafe { lg1xx_rs_draw_state_emit_ib_dual_tex(draw2, &PARAMS, out, max_dw, gates) };
            assert_eq!(count, 0);
        }
        // SAFETY: as above.
        let count = unsafe {
            lg1xx_rs_draw_state_emit_ib_dual_tex(slots, ptr::null(), out, max_dw, &GATES)
        };
        assert_eq!(count, 0);
        // SAFETY: as above, and out holds more than 128 dwords.
        unsafe { lg1xx_rs_draw_state_build_draw1(out, ptr::null(), &GATES) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_draw_state_build_draw1(out, &PARAMS, ptr::null()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_draw_state_set_draw1(out, 1, 2, 3, 4, ptr::null()) };
        assert_eq!(buffer, [7; IB_DWORDS_DUAL]);

        let null = ptr::null_mut();
        // SAFETY: each entry accepts NULL.
        unsafe { lg1xx_rs_draw_state_init(null) };
        // SAFETY: each entry accepts NULL.
        unsafe { lg1xx_rs_draw_state_set_vertex_count(null, 1) };
        // SAFETY: each entry accepts NULL.
        unsafe { lg1xx_rs_draw_state_build_draw1(null, &PARAMS, &GATES) };
    }

    /// Negative control: a guard at 127 panics on the first index.
    #[test]
    fn a_va_past_the_last_slot_pair_is_skipped() {
        let mut state = defaults();
        let want = state;
        for lo_slot in [127, 128, u32::MAX] {
            // SAFETY: the slots are initialized and exclusive.
            unsafe { lg1xx_rs_draw_state_set_va(state.slots.as_mut_ptr(), lo_slot, u64::MAX) };
        }
        assert_eq!(state, want);
        // SAFETY: the slots are initialized and exclusive.
        unsafe { lg1xx_rs_draw_state_set_va(state.slots.as_mut_ptr(), 126, 0x2_0000_0001) };
        assert_eq!(state.slots[126..], [1, 2]);
    }

    fn probe_header(name: &str, size: usize, align: usize) -> Vec<String> {
        vec![
            String::from("#include \"lg1xx_rs.h\""),
            String::from("#include <stddef.h>"),
            format!("_Static_assert(sizeof({name}) == {size}, \"sizeof\");"),
            format!("_Static_assert(_Alignof({name}) == {align}, \"alignof\");"),
        ]
    }

    /// Negative control: swapping two header fields fails the `offsetof` asserts.
    #[test]
    #[cfg_attr(miri, ignore = "compiles a C layout probe")]
    fn the_draw1_structs_match_the_header() {
        macro_rules! probe {
            ($name:literal, $rust:ty, $value:ident, $($field:ident)*) => {{
                let mut lines = probe_header($name, size_of::<$rust>(), align_of::<$rust>());
                $(lines.extend(field_probe_lines(
                    $name,
                    stringify!($field),
                    offset_of!($rust, $field),
                    c_type_of(&$value.$field),
                ));)*
                lines.push(String::new());
                lines.join("\n")
            }};
        }
        let params = probe!("struct lg1xx_rs_draw1_params", Draw1ParamsC, PARAMS,
            clear_r clear_g clear_b clear_a cb_va vs_va fs_va arena_va cb_width cb_height
            cb_pitch is_offscreen zbuf_va zbuf_srd_format scissor_min_x scissor_max_x
            scissor_min_y scissor_max_y scissor_enable cb_srd_format);
        assert_layout_probe("lg1xx_capi_draw1_params", &params);
        let gates = probe!("struct lg1xx_rs_draw1_gates", Draw1GatesC, GATES,
            rb_swap_fix clear_dbctrl pad_256 pack_wh_legacy cb_geom_hw49 pitch_unify
            pitch_min64);
        assert_layout_probe("lg1xx_capi_draw1_gates", &gates);
    }
}
