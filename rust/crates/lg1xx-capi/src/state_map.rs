//! The state map surface (unit 41), mirroring the functions of `lg1xx_state_map.c`.
//! The C side reads the options and passes them as values. It also prints, copies
//! the constant buffer data and holds the shader arrays.
//!
//! The Gallium state structs cross as they are, because the types of
//! [`lg1xx_hw::types`] have their C layout. [`MapInputC`] is the exception, because
//! the C `struct lg1xx_map_input` holds pointers. `slots` is always the 128 dwords of
//! a C `struct lg1xx_draw_state`.

use std::ffi::c_void;
use std::ptr;

use lg1xx_hw::apply::{self, ApplyGates, CbSurfaceGates};
use lg1xx_hw::pitch::{self, SrdPitchGates};
use lg1xx_hw::srd;
use lg1xx_hw::tile::{self, TileGates, TileUnify};
use lg1xx_hw::types::{
    FsInput, MapInput, PipeBlend, PipeClear, PipeConst, PipeDepthStencil, PipeFbCbuf, PipeFbZbuf,
    PipeRasterizer, PipeScissor, PipeVbo, PipeViewport,
};

use crate::state::{edit_state, fill_state};

/// The options that the C `lg1xx_state_map_image_srd_ex` (`lg1xx_state_map.c:385`)
/// and `lg1xx_image_srd_pitch` (`:168`) read, resolved by the C side.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct PitchGatesC {
    pub srd_pitch_pow2: bool,
    pub pitch_unify: bool,
    pub pitch_min64: bool,
    pub srd_pitch_align: bool,
    pub pad_256: bool,
}

impl PitchGatesC {
    fn to_hw(self) -> SrdPitchGates {
        SrdPitchGates {
            srd_pitch_pow2: self.srd_pitch_pow2,
            pitch_unify: self.pitch_unify,
            pitch_min64: self.pitch_min64,
            srd_pitch_align: self.srd_pitch_align,
            pad_256: self.pad_256,
        }
    }
}

/// The options that the C `lg1xx_tile_addr` (`lg1xx_state_map.c:306`) reads, resolved
/// by the C side. `unify` is the result of `lg1xx_tile_unify` (`:243`).
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct TileGatesC {
    pub xy_swap: bool,
    pub macro_swap: bool,
    pub unify: u32,
}

impl TileGatesC {
    fn to_hw(self) -> TileGates {
        TileGates {
            xy_swap: self.xy_swap,
            macro_swap: self.macro_swap,
            unify: match self.unify {
                2 => TileUnify::Readback,
                3 => TileUnify::Off,
                _ => TileUnify::Present,
            },
        }
    }
}

/// The options that the C `lg1xx_state_map_cb_surface` (`lg1xx_state_map.c:2109`)
/// reads, resolved by the C side.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct CbGatesC {
    pub pitch_unify: bool,
    pub pitch_min64: bool,
    pub size_derive: bool,
    pub s23_const: bool,
    pub slot_parity: bool,
    pub stride_truth: bool,
    pub pack_wh_legacy: bool,
    pub cb_geom_hw49: bool,
    pub pad_256: bool,
    pub cb_geom_derive: bool,
    pub viewport_derive: bool,
    pub rb_swap_fix: u32,
}

impl CbGatesC {
    fn to_hw(self) -> CbSurfaceGates {
        CbSurfaceGates {
            pitch_unify: self.pitch_unify,
            pitch_min64: self.pitch_min64,
            size_derive: self.size_derive,
            s23_const: self.s23_const,
            slot_parity: self.slot_parity,
            stride_truth: self.stride_truth,
            pack_wh_legacy: self.pack_wh_legacy,
            cb_geom_hw49: self.cb_geom_hw49,
            pad_256: self.pad_256,
            cb_geom_derive: self.cb_geom_derive,
            viewport_derive: self.viewport_derive,
            rb_swap_fix: self.rb_swap_fix,
        }
    }
}

/// The options that the C `lg1xx_state_map_apply` (`lg1xx_state_map.c:978`) reads
/// besides [`CbGatesC`], resolved by the C side.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct ApplyGatesC {
    pub slot86_reset: bool,
    pub test_slot68_bit11: bool,
    pub spi_input_map: bool,
    pub fs_head_legacy: bool,
    pub fs_head_raise_only: bool,
    pub fs_head_from_carriers: bool,
    pub slot96_from_attrs: bool,
    pub slot32_legacy: bool,
    pub cb_offscreen_surf: bool,
    pub present_linear_cb: bool,
    pub slot21_22_legacy: bool,
    pub test_ia_s45_arena: bool,
    pub rt_num_bits: bool,
    pub clear_ia_bit22: bool,
    pub rt_blend_slots: bool,
    pub rt_cb_srd_slots: bool,
    pub attr_table_on: bool,
    pub attr_table_retired: bool,
    pub has_test_s10: bool,
    pub has_test_slot96_val: bool,
    pub test_s10: u32,
    pub test_slot96_val: u32,
    pub cb_display_linear: u32,
}

impl ApplyGatesC {
    fn to_hw(self) -> ApplyGates {
        ApplyGates {
            slot86_reset: self.slot86_reset,
            test_s10: self.has_test_s10.then_some(self.test_s10),
            test_slot68_bit11: self.test_slot68_bit11,
            spi_input_map: self.spi_input_map,
            fs_head_legacy: self.fs_head_legacy,
            fs_head_raise_only: self.fs_head_raise_only,
            fs_head_from_carriers: self.fs_head_from_carriers,
            slot96_from_attrs: self.slot96_from_attrs,
            test_slot96_val: self.has_test_slot96_val.then_some(self.test_slot96_val),
            slot32_legacy: self.slot32_legacy,
            cb_offscreen_surf: self.cb_offscreen_surf,
            cb_display_linear: match self.cb_display_linear {
                0 => None,
                value => Some(value == 2),
            },
            present_linear_cb: self.present_linear_cb,
            slot21_22_legacy: self.slot21_22_legacy,
            test_ia_s45_arena: self.test_ia_s45_arena,
            rt_num_bits: self.rt_num_bits,
            clear_ia_bit22: self.clear_ia_bit22,
            rt_blend_slots: self.rt_blend_slots,
            rt_cb_srd_slots: self.rt_cb_srd_slots,
            attr_table_on: self.attr_table_on,
            attr_table_retired: self.attr_table_retired,
        }
    }
}

/// The C ABI form of the C `struct lg1xx_map_input` (`lg1xx_state_map.h:532`).
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct MapInputC {
    pub prim: u32,
    pub num_attrs: u32,
    pub vertex_count: u32,
    pub vertices_per_patch: u32,
    pub start: u32,
    pub textured: u32,
    pub arena_va: u64,
    pub vs_va: u64,
    pub vs_code_size: u32,
    pub vs_input_vgprs: u32,
    pub vs_vgpr_decl: u32,
    pub vs_sgpr_decl: u32,
    pub fs_code_size: u32,
    pub fs_va: u64,
    pub fs_sgpr_decl: u32,
    pub fs_vgpr_decl: u32,
    pub fs_input_ena: u32,
    pub fs_input_addr: u32,
    pub fs_input_vgprs: u32,
    pub vbo_srd_va: u64,
    pub viewport: *const PipeViewport,
    pub scissor: *const PipeScissor,
    pub blend: *const PipeBlend,
    pub dsa: *const PipeDepthStencil,
    pub rast: *const PipeRasterizer,
    pub zbuf: *const PipeFbZbuf,
    pub cbuf: *const PipeFbCbuf,
    pub rt_cbufs: *const PipeFbCbuf,
    pub rt_num: u32,
    pub vbo: *const PipeVbo,
    pub consts: [*const PipeConst; 2],
    pub clear: *const PipeClear,
    pub flags: u32,
    pub fs_vgpr_floor: u32,
    pub fs_inputs: *const FsInput,
    pub num_fs_inputs: u32,
}

impl MapInputC {
    /// Convert the fields that are not pointers.
    fn scalars(&self) -> MapInput {
        MapInput {
            prim: self.prim,
            num_attrs: self.num_attrs,
            vertex_count: self.vertex_count,
            vertices_per_patch: self.vertices_per_patch,
            start: self.start,
            textured: self.textured,
            arena_va: self.arena_va,
            vs_va: self.vs_va,
            vs_code_size: self.vs_code_size,
            vs_input_vgprs: self.vs_input_vgprs,
            vs_vgpr_decl: self.vs_vgpr_decl,
            vs_sgpr_decl: self.vs_sgpr_decl,
            fs_code_size: self.fs_code_size,
            fs_va: self.fs_va,
            fs_sgpr_decl: self.fs_sgpr_decl,
            fs_vgpr_decl: self.fs_vgpr_decl,
            fs_input_ena: self.fs_input_ena,
            fs_input_addr: self.fs_input_addr,
            fs_input_vgprs: self.fs_input_vgprs,
            vbo_srd_va: self.vbo_srd_va,
            rt_num: self.rt_num,
            flags: self.flags,
            fs_vgpr_floor: self.fs_vgpr_floor,
            num_fs_inputs: self.num_fs_inputs,
            ..MapInput::default()
        }
    }

    /// Copy the input of the C `lg1xx_state_map_apply`.
    ///
    /// # Safety
    ///
    /// Every pointer but `scissor`, `vbo` and `clear` is NULL or points to an
    /// initialized struct. `rt_cbufs` and `fs_inputs` are arrays that hold at least
    /// `min(rt_num, 8)` and `min(num_fs_inputs, 32)` elements.
    unsafe fn read_apply_input(&self) -> MapInput {
        let [vertex, fragment] = self.consts;
        // SAFETY: the first constant buffer is NULL or an initialized struct.
        let vertex = unsafe { read_optional(vertex) };
        // SAFETY: the second constant buffer is NULL or an initialized struct.
        let fragment = unsafe { read_optional(fragment) };
        MapInput {
            // SAFETY: viewport is NULL or points to an initialized struct.
            viewport: unsafe { read_optional(self.viewport) },
            // SAFETY: blend is NULL or points to an initialized struct.
            blend: unsafe { read_optional(self.blend) },
            // SAFETY: dsa is NULL or points to an initialized struct.
            dsa: unsafe { read_optional(self.dsa) },
            // SAFETY: rast is NULL or points to an initialized struct.
            rast: unsafe { read_optional(self.rast) },
            // SAFETY: zbuf is NULL or points to an initialized struct.
            zbuf: unsafe { read_optional(self.zbuf) },
            // SAFETY: cbuf is NULL or points to an initialized struct.
            cbuf: unsafe { read_optional(self.cbuf) },
            // SAFETY: rt_cbufs is NULL or holds min(rt_num, MAX_RT) initialized elements.
            rt_cbufs: unsafe { read_counted(self.rt_cbufs, self.rt_num) },
            consts: [vertex, fragment],
            // SAFETY: fs_inputs is NULL or holds min(num_fs_inputs, MAX_FS_INPUTS)
            // initialized elements.
            fs_inputs: unsafe { read_counted(self.fs_inputs, self.num_fs_inputs) },
            ..self.scalars()
        }
    }

    /// Copy the input of the C `lg1xx_state_map_apply_clear`.
    ///
    /// # Safety
    ///
    /// `cbuf` and `clear` are each NULL or point to an initialized struct.
    unsafe fn read_clear_input(&self) -> MapInput {
        // SAFETY: cbuf is NULL or points to an initialized struct.
        let cbuf = unsafe { read_optional(self.cbuf) };
        // SAFETY: clear is NULL or points to an initialized struct.
        let clear = unsafe { read_optional(self.clear) };
        MapInput {
            cbuf,
            clear,
            ..self.scalars()
        }
    }
}

/// Copy the struct at `source`, or return `None` for NULL.
///
/// # Safety
///
/// Supply NULL or an aligned `source` valid for reads of one initialized `T`.
unsafe fn read_optional<T: Copy>(source: *const T) -> Option<T> {
    // SAFETY: source is NULL or points to an initialized T.
    unsafe { source.as_ref() }.copied()
}

/// Copy the first `min(count, N)` elements at `source` into a zeroed array, or return
/// `None` for NULL.
///
/// # Safety
///
/// Supply NULL or an aligned `source` valid for reads of `min(count, N)` initialized
/// elements.
unsafe fn read_counted<T: Copy + Default, const N: usize>(
    source: *const T,
    count: u32,
) -> Option<[T; N]> {
    if source.is_null() {
        return None;
    }
    let mut elements = [T::default(); N];
    // INFALLIBLE: usize has 64 bits on every target of this crate.
    let count = usize::try_from(count).unwrap_or(N).min(N);
    // SAFETY: source is non-NULL and holds count initialized elements, the local has
    // room for them, and the two do not overlap.
    unsafe { ptr::copy_nonoverlapping(source, elements.as_mut_ptr(), count) };
    Some(elements)
}

/// Write `words` to `out`. NULL does nothing.
///
/// # Safety
///
/// Supply NULL or an aligned `out` valid for writes of `N` dwords.
unsafe fn write_words<const N: usize>(out: *mut u32, words: [u32; N]) {
    if !out.is_null() {
        // SAFETY: out is non-NULL, aligned and valid for writes of N dwords.
        unsafe { out.cast::<[u32; N]>().write(words) };
    }
}

/// Encode the buffer SRD of a vertex buffer.
///
/// Mirrors the C `lg1xx_state_map_vbo_srd` (`lg1xx_state_map.c:123`). `base_mask` is
/// the value of `LG1XX_SRD_BASE_MASK`. A NULL pointer writes nothing.
///
/// # Safety
///
/// `vbo` is NULL or points to an initialized struct. `out` is NULL or aligned and valid
/// for writes of 4 dwords, which may be uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_vbo_srd(vbo: *const PipeVbo, base_mask: bool, out: *mut u32) {
    // SAFETY: vbo is NULL or points to an initialized struct.
    let Some(vbo) = (unsafe { vbo.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, srd::vbo_srd(vbo, base_mask)) };
}

/// Encode the render surface SRD of a color buffer.
///
/// Mirrors the C `lg1xx_state_map_cb_srd` (`lg1xx_state_map.c:137`). `rb_swap_fix` is
/// the result of `lg1xx_rb_swap_fix`. A NULL pointer writes nothing.
///
/// # Safety
///
/// `cb` is NULL or points to an initialized struct. `out` is NULL or aligned and valid
/// for writes of 2 dwords, which may be uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_cb_srd(
    cb: *const PipeFbCbuf,
    rb_swap_fix: u32,
    out: *mut u32,
) {
    // SAFETY: cb is NULL or points to an initialized struct.
    let Some(cb) = (unsafe { cb.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, srd::cb_srd(cb, rb_swap_fix)) };
}

/// Encode the inline SRD of a depth buffer.
///
/// Mirrors the C `lg1xx_state_map_zbuf_srd` (`lg1xx_state_map.c:1472`). A NULL pointer
/// writes nothing.
///
/// # Safety
///
/// `zb` is NULL or points to an initialized struct. `out` is NULL or aligned and valid
/// for writes of 2 dwords, which may be uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_zbuf_srd(zb: *const PipeFbZbuf, out: *mut u32) {
    // SAFETY: zb is NULL or points to an initialized struct.
    let Some(zb) = (unsafe { zb.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, srd::zbuf_srd(zb)) };
}

/// Encode the buffer SRD of a texture buffer.
///
/// Mirrors the C `lg1xx_state_map_texbuf_srd` (`lg1xx_state_map.c:748`). `base_mask` is
/// the value of `LG1XX_SRD_BASE_MASK`. A NULL `out` writes nothing.
///
/// # Safety
///
/// `out` is NULL or aligned and valid for writes of 4 dwords, which may be
/// uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_texbuf_srd(
    base_va: u64,
    stride: u32,
    num_records: u32,
    srd_format: u32,
    base_mask: bool,
    out: *mut u32,
) {
    let words = srd::texbuf_srd(base_va, stride, num_records, srd_format, base_mask);
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, words) };
}

/// Encode a sampler SRD.
///
/// Mirrors the C `lg1xx_state_map_sampler_srd` (`lg1xx_state_map.c:500`), without the
/// two LODs that it ignores. A NULL `out` writes nothing.
///
/// # Safety
///
/// The `out` rules of [`lg1xx_rs_map_texbuf_srd`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_sampler_srd(
    wrap_s: u32,
    wrap_t: u32,
    wrap_r: u32,
    filter: u32,
    mip_filter_bits: u32,
    out: *mut u32,
) {
    let words = srd::sampler_srd(wrap_s, wrap_t, wrap_r, filter, 0.0, 0.0, mip_filter_bits);
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, words) };
}

/// Encode an image SRD.
///
/// Mirrors the C `lg1xx_state_map_image_srd_ex` (`lg1xx_state_map.c:385`), without the
/// depth that it ignores. A NULL pointer writes nothing.
///
/// # Safety
///
/// `gates` is NULL or points to an initialized struct. `out` is NULL or aligned and
/// valid for writes of 8 dwords, which may be uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_image_srd_ex(
    base_va: u64,
    width: u32,
    height: u32,
    pitch_el: u32,
    data_format: u32,
    num_format: u32,
    last_level: u32,
    dst_sel: u32,
    tiled: u32,
    gates: *const PitchGatesC,
    out: *mut u32,
) {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return;
    };
    let words = srd::image_srd_ex(
        base_va,
        width,
        height,
        0,
        pitch_el,
        data_format,
        num_format,
        last_level,
        dst_sel,
        tiled,
        gates.to_hw(),
    );
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, words) };
}

/// Set or clear the `POW2_PAD` bit of an image SRD.
///
/// Mirrors the C `lg1xx_state_map_image_srd_pow2pad` (`lg1xx_state_map.c:470`). NULL
/// does nothing.
///
/// # Safety
///
/// `srd` is NULL or aligned and valid for reads and writes of 8 initialized dwords that
/// nothing else accesses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_image_srd_pow2pad(srd: *mut u32, pad: u32) {
    // SAFETY: srd is NULL or holds 8 initialized dwords that nothing else accesses.
    if let Some(words) = unsafe { srd.cast::<[u32; 8]>().as_mut() } {
        srd::image_srd_pow2pad(words, pad);
    }
}

/// Write the level range of an image SRD.
///
/// Mirrors the C `lg1xx_state_map_image_srd_level` (`lg1xx_state_map.c:486`).
/// `base_level` is the value of `LG1XX_SRD_BASE_LEVEL`. NULL does nothing.
///
/// # Safety
///
/// The `srd` rules of [`lg1xx_rs_map_image_srd_pow2pad`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_image_srd_level(
    srd: *mut u32,
    first_level: u32,
    last_level_abs: u32,
    base_level: bool,
) {
    // SAFETY: srd is NULL or holds 8 initialized dwords that nothing else accesses.
    if let Some(words) = unsafe { srd.cast::<[u32; 8]>().as_mut() } {
        srd::image_srd_level(words, first_level, last_level_abs, base_level);
    }
}

/// Map a Gallium wrap mode to the closed clamp code.
///
/// Mirrors the C `lg1xx_state_map_wrap_closed` (`lg1xx_state_map.c:546`).
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_wrap_closed(pipe_wrap: u32) -> u32 {
    srd::wrap_closed(pipe_wrap)
}

/// Pack a border color the closed way.
///
/// Mirrors the C `lg1xx_state_map_border_closed` (`lg1xx_state_map.c:576`).
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_border_closed(r: f32, g: f32, b: f32, a: f32) -> u32 {
    srd::border_closed(r, g, b, a)
}

/// Pack the four swizzle selectors the closed way.
///
/// Mirrors the C `lg1xx_state_map_dst_sel_closed` (`lg1xx_state_map.c:604`).
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_dst_sel_closed(
    sel_x: u32,
    sel_y: u32,
    sel_z: u32,
    sel_w: u32,
) -> u32 {
    srd::dst_sel_closed(sel_x, sel_y, sel_z, sel_w)
}

/// Encode an image SRD the closed way.
///
/// Mirrors the C `lg1xx_state_map_image_srd_closed` (`lg1xx_state_map.c:624`). A NULL
/// `out` writes nothing.
///
/// # Safety
///
/// `out` is NULL or aligned and valid for writes of 8 dwords, which may be
/// uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_image_srd_closed(
    base_va: u64,
    width: u32,
    height: u32,
    pitch_el: u32,
    dfmt: u32,
    nfmt: u32,
    closed_res11: u32,
    closed_res12: u32,
    closed_res0xbc: u32,
    base_level_in: u32,
    last_level_in: u32,
    sel_x: u32,
    sel_y: u32,
    sel_z: u32,
    sel_w: u32,
    mtype: u32,
    out: *mut u32,
) {
    let words = srd::image_srd_closed(
        base_va,
        width,
        height,
        pitch_el,
        dfmt,
        nfmt,
        closed_res11,
        closed_res12,
        closed_res0xbc,
        base_level_in,
        last_level_in,
        sel_x,
        sel_y,
        sel_z,
        sel_w,
        mtype,
    );
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, words) };
}

/// Encode a sampler SRD the closed way.
///
/// Mirrors the C `lg1xx_state_map_sampler_srd_closed` (`lg1xx_state_map.c:694`). A NULL
/// `out` writes nothing.
///
/// # Safety
///
/// The `out` rules of [`lg1xx_rs_map_texbuf_srd`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_sampler_srd_closed(
    wrap_s: u32,
    wrap_t: u32,
    wrap_r: u32,
    min_linear: u32,
    mag_linear: u32,
    mip_nonzero: u32,
    max_anisotropy: u32,
    depth_compare: u32,
    min_lod: f32,
    max_lod: f32,
    lod_bias: f32,
    border_r: f32,
    border_g: f32,
    border_b: f32,
    border_a: f32,
    out: *mut u32,
) {
    let words = srd::sampler_srd_closed(
        wrap_s,
        wrap_t,
        wrap_r,
        min_linear,
        mag_linear,
        mip_nonzero,
        max_anisotropy,
        depth_compare,
        min_lod,
        max_lod,
        lod_bias,
        border_r,
        border_g,
        border_b,
        border_a,
    );
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, words) };
}

/// Return the image SRD pitch of a width, in elements.
///
/// Mirrors the C `lg1xx_image_srd_pitch` (`lg1xx_state_map.c:168`). NULL returns 0.
///
/// # Safety
///
/// `gates` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_image_srd_pitch(
    width: u32,
    gates: *const PitchGatesC,
) -> u32 {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return 0;
    };
    pitch::image_srd_pitch(width, gates.to_hw())
}

/// Return the unified pitch of a surface, in elements.
///
/// Mirrors the C `lg1xx_pitch_uni_el` (`lg1xx_state_map.c:215`). `pitch_min64` is the
/// value of `LG1XX_PITCH_MIN64`.
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_pitch_uni_el(
    width: u32,
    stride_bytes: u32,
    pitch_min64: bool,
) -> u32 {
    pitch::pitch_uni_el(width, stride_bytes, pitch_min64)
}

/// Return the index of a pixel in its tile on the present path.
///
/// Mirrors the C `lg1xx_tile_perm` (`lg1xx_state_map.c:280`). NULL returns 0.
///
/// # Safety
///
/// `gates` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_tile_perm(x: u32, y: u32, gates: *const TileGatesC) -> u32 {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return 0;
    };
    tile::tile_perm(x, y, gates.to_hw())
}

/// Return the index of a pixel in its tile on the readback path.
///
/// Mirrors the C `lg1xx_tile_perm_linear` (`lg1xx_state_map.c:293`). NULL returns 0.
///
/// # Safety
///
/// `gates` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_tile_perm_linear(
    x: u32,
    y: u32,
    gates: *const TileGatesC,
) -> u32 {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return 0;
    };
    tile::tile_perm_linear(x, y, gates.to_hw())
}

/// Return the byte address of a pixel in a tiled surface.
///
/// Mirrors the C `lg1xx_tile_addr` (`lg1xx_state_map.c:306`). NULL returns 0.
///
/// # Safety
///
/// `gates` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_tile_addr(
    x: u32,
    y: u32,
    band_pitch: u32,
    linear_order: bool,
    gates: *const TileGatesC,
) -> u64 {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return 0;
    };
    tile::tile_addr(x, y, band_pitch, linear_order, gates.to_hw())
}

/// Copy a tiled RGBA8 surface to a linear buffer.
///
/// Mirrors the C `lg1xx_detile_rgba8_pitch` (`lg1xx_state_map.c:337`). A NULL pointer,
/// a geometry that C refuses, or a pixel that would come from past `src_bytes` returns
/// false and writes nothing. C reads past `src_bytes` in the last case.
///
/// # Safety
///
/// `src` is NULL or valid for reads of `src_bytes` initialized bytes for the whole call.
/// No CPU thread may write them during the call. The GPU may, so the entry reads each
/// pixel once with a volatile read and makes no reference to the buffer. `dst` is NULL
/// or valid for writes of `w * h * 4` bytes, which may be uninitialized and do not
/// overlap `src`. `gates` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_detile_rgba8_pitch(
    src: *const c_void,
    src_bytes: u64,
    w: u32,
    h: u32,
    pitch_el: u32,
    dst: *mut c_void,
    gates: *const TileGatesC,
) -> bool {
    // SAFETY: gates is NULL or points to an initialized struct.
    let Some(gates) = (unsafe { gates.as_ref() }) else {
        return false;
    };
    if src.is_null() || dst.is_null() {
        return false;
    }
    let src = src.cast::<[u8; 4]>();
    let dst = dst.cast::<[u8; 4]>();
    let copy = |dst_at: u64, src_at: u64| {
        // INFALLIBLE: usize has 64 bits on every target of this crate.
        let src_at = usize::try_from(src_at).unwrap_or(usize::MAX);
        let dst_at = usize::try_from(dst_at).unwrap_or(usize::MAX);
        // SAFETY: detile_rgba8_pitch_with keeps src_at + 4 within src_bytes, and src is
        // valid for src_bytes bytes.
        let source = unsafe { src.byte_add(src_at) };
        // SAFETY: source holds 4 initialized bytes and has no alignment. No CPU thread
        // writes them during this call. The GPU may, which the volatile read allows for.
        let pixel = unsafe { ptr::read_volatile(source) };
        // SAFETY: dst_at is the offset of a pixel of the w by h image that dst holds.
        let target = unsafe { dst.byte_add(dst_at) };
        // SAFETY: target is valid for writes of 4 bytes and has no alignment.
        unsafe { target.write(pixel) };
    };
    tile::detile_rgba8_pitch_with(src_bytes, w, h, pitch_el, gates.to_hw(), copy)
}

/// Compute the four viewport slots of a viewport.
///
/// Mirrors the C `lg1xx_state_map_viewport_floats` (`lg1xx_state_map.c:760`). A NULL
/// pointer writes nothing.
///
/// # Safety
///
/// `vp` is NULL or points to an initialized struct. `out` follows the rules of
/// [`lg1xx_rs_map_texbuf_srd`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_viewport_floats(vp: *const PipeViewport, out: *mut u32) {
    // SAFETY: vp is NULL or points to an initialized struct.
    let Some(vp) = (unsafe { vp.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives an out that fits this contract.
    unsafe { write_words(out, apply::viewport_floats(vp)) };
}

/// Write a GPU VA to the user data of a shader stage.
///
/// Mirrors the C `lg1xx_state_map_set_user_data` (`lg1xx_state_map.c:779`). NULL, or an
/// `i` that gives a slot above 126, does nothing. C writes past the state there.
///
/// # Safety
///
/// `slots` is NULL or aligned and valid for reads and writes of 128 initialized dwords
/// that nothing else accesses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_set_user_data(slots: *mut u32, shader: u32, i: u32, va: u64) {
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_user_data(s, shader, i, va)) };
}

/// Describe a constant buffer copy and return the number of bytes to copy.
///
/// Mirrors the end of the C `lg1xx_state_map_fill_const_stage`
/// (`lg1xx_state_map.c:795`). The C side copies the bytes. NULL returns 0.
///
/// # Safety
///
/// `out` is NULL or aligned and valid for writes of one struct, which may be
/// uninitialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_const_record(
    out: *mut PipeConst,
    dst_va: u64,
    buffer_size: u32,
    shader: u32,
) -> u32 {
    if out.is_null() {
        return 0;
    }
    let record = apply::const_record(dst_va, buffer_size, shader);
    // SAFETY: out is non-NULL, aligned and valid for writes of one struct.
    unsafe { out.write(record) };
    record.size
}

/// Fill a state with a geometry draw.
///
/// Mirrors the C `lg1xx_state_map_apply` (`lg1xx_state_map.c:978`). A NULL `slots`,
/// `input` or gate pointer does nothing.
///
/// # Safety
///
/// `slots` is NULL or aligned and valid for writes of 128 dwords, which may be
/// uninitialized. `input`, `cb` and `gates` are each NULL or point to an initialized
/// struct outside `slots`. Every pointer in `input` but `scissor`, `vbo` and `clear`,
/// which are not read, is NULL or points to an initialized struct outside `slots`.
/// `rt_cbufs` holds at least `min(rt_num, 8)` of them and `fs_inputs` at least
/// `min(num_fs_inputs, 32)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_apply(
    slots: *mut u32,
    input: *const MapInputC,
    cb: *const CbGatesC,
    gates: *const ApplyGatesC,
) {
    // SAFETY: input is NULL or points to an initialized struct.
    let input = unsafe { input.as_ref() };
    // SAFETY: cb is NULL or points to an initialized struct.
    let cb = unsafe { cb.as_ref() };
    // SAFETY: gates is NULL or points to an initialized struct.
    let gates = unsafe { gates.as_ref() };
    let (Some(input), Some(cb), Some(gates)) = (input, cb, gates) else {
        return;
    };
    // SAFETY: the caller gives an input whose pointers fit this contract.
    let input = unsafe { input.read_apply_input() };
    let build = |s: &mut _| apply::apply(s, &input, cb.to_hw(), gates.to_hw());
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, build) };
}

/// Fill a state with a fullscreen clear.
///
/// Mirrors the C `lg1xx_state_map_apply_clear` (`lg1xx_state_map.c:2240`).
/// `clear_ia_bit22` is the value of `LG1XX_TEST_CLEAR_IA_BIT22`. A NULL `slots`, `input`
/// or `cb` does nothing.
///
/// # Safety
///
/// `slots` is NULL or aligned and valid for writes of 128 dwords, which may be
/// uninitialized. `input` and `cb` are each NULL or point to an initialized struct
/// outside `slots`, and so do the `cbuf` and `clear` of `input`. Its other pointers are
/// not read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_apply_clear(
    slots: *mut u32,
    input: *const MapInputC,
    cb: *const CbGatesC,
    clear_ia_bit22: bool,
) {
    // SAFETY: input is NULL or points to an initialized struct.
    let input = unsafe { input.as_ref() };
    // SAFETY: cb is NULL or points to an initialized struct.
    let cb = unsafe { cb.as_ref() };
    let (Some(input), Some(cb)) = (input, cb) else {
        return;
    };
    // SAFETY: the caller gives an input whose cbuf and clear fit this contract.
    let input = unsafe { input.read_clear_input() };
    let build = |s: &mut _| apply::apply_clear(s, &input, cb.to_hw(), clear_ia_bit22);
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { fill_state(slots, build) };
}

/// Write the depth control word and the depth surface.
///
/// Mirrors the C `lg1xx_state_map_apply_dsa` (`lg1xx_state_map.c:1483`). A NULL `dsa`
/// still writes the depth surface. A NULL `slots` does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_map_set_user_data`]. `dsa` and `zbuf` are each NULL or
/// point to an initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_apply_dsa(
    slots: *mut u32,
    dsa: *const PipeDepthStencil,
    zbuf: *const PipeFbZbuf,
) {
    // SAFETY: dsa is NULL or points to an initialized struct.
    let dsa = unsafe { read_optional(dsa) }.unwrap_or_default();
    // SAFETY: zbuf is NULL or points to an initialized struct.
    let zbuf = unsafe { zbuf.as_ref() };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::apply_dsa(s, &dsa, zbuf)) };
}

/// Set the cull bits of a rasterizer state.
///
/// Mirrors the C `lg1xx_state_map_apply_rast` (`lg1xx_state_map.c:1520`). A NULL pointer
/// does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_map_set_user_data`]. `rast` is NULL or points to an
/// initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_apply_rast(slots: *mut u32, rast: *const PipeRasterizer) {
    // SAFETY: rast is NULL or points to an initialized struct.
    let Some(rast) = (unsafe { rast.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::apply_rast(s, rast)) };
}

/// Write the blend control word of a blend state.
///
/// Mirrors the C `lg1xx_state_map_apply_blend` (`lg1xx_state_map.c:1606`). A NULL
/// pointer does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_map_set_user_data`]. `blend` is NULL or points to an
/// initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_apply_blend(slots: *mut u32, blend: *const PipeBlend) {
    // SAFETY: blend is NULL or points to an initialized struct.
    let Some(blend) = (unsafe { blend.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::apply_blend(s, blend)) };
}

/// Write the clear color.
///
/// Mirrors the C `lg1xx_state_map_set_clear_color` (`lg1xx_state_map.c:2034`). A NULL
/// pointer does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_map_set_user_data`]. `clear` is NULL or points to an
/// initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_set_clear_color(slots: *mut u32, clear: *const PipeClear) {
    // SAFETY: clear is NULL or points to an initialized struct.
    let Some(clear) = (unsafe { clear.as_ref() }) else {
        return;
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::set_clear_color(s, clear)) };
}

/// Return whether a blend state writes the source unchanged.
///
/// Mirrors the C `lg1xx_blend_is_identity` (`lg1xx_state_map.c:1549`). NULL returns
/// true.
///
/// # Safety
///
/// `blend` is NULL or points to an initialized struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_blend_is_identity(blend: *const PipeBlend) -> bool {
    // SAFETY: blend is NULL or points to an initialized struct.
    unsafe { blend.as_ref() }.is_none_or(apply::blend_is_identity)
}

/// Pack the size of a color surface.
///
/// Mirrors the C `lg1xx_state_map_pack_wh` (`lg1xx_state_map.c:2048`). `legacy` is the
/// value of `LG1XX_PACK_WH_LEGACY` and `hw49` that of `LG1XX_CB_GEOM_HW49`.
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_pack_wh(width: u32, height: u32, legacy: bool, hw49: bool) -> u32 {
    apply::pack_wh(width, height, legacy, hw49)
}

/// Write the slots of a bound color surface.
///
/// Mirrors the C `lg1xx_state_map_cb_surface` (`lg1xx_state_map.c:2109`). A NULL pointer
/// does nothing.
///
/// # Safety
///
/// The `slots` rules of [`lg1xx_rs_map_set_user_data`]. `cbuf` and `gates` are each NULL
/// or point to an initialized struct outside `slots`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_rs_map_cb_surface(
    slots: *mut u32,
    cbuf: *const PipeFbCbuf,
    gates: *const CbGatesC,
) {
    // SAFETY: cbuf is NULL or points to an initialized struct.
    let cbuf = unsafe { cbuf.as_ref() };
    // SAFETY: gates is NULL or points to an initialized struct.
    let gates = unsafe { gates.as_ref() };
    let (Some(cbuf), Some(gates)) = (cbuf, gates) else {
        return;
    };
    // SAFETY: the caller gives slots that fit this contract.
    unsafe { edit_state(slots, |s| apply::cb_surface(s, cbuf, gates.to_hw())) };
}

/// Return the number of draw segments.
///
/// Mirrors the C `lg1xx_draw_segment_count` (`lg1xx_state_map.c:2294`).
#[unsafe(no_mangle)]
pub extern "C" fn lg1xx_rs_map_draw_segment_count(num_draws: u32, enabled: bool) -> u32 {
    apply::draw_segment_count(num_draws, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{CType, assert_layout_probe, layout_probe};
    use lg1xx_hw::types::{DrawState, MAX_FS_INPUTS, MAX_RT, MAX_VERTEX_ATTRS, PipeRtBlend};
    use std::mem::MaybeUninit;

    const MAP_INPUT: MapInputC = MapInputC {
        prim: 1,
        num_attrs: 2,
        vertex_count: 3,
        vertices_per_patch: 4,
        start: 5,
        textured: 6,
        arena_va: 0x7_0000_0000,
        vs_va: 0x8_0000_0000,
        vs_code_size: 9,
        vs_input_vgprs: 10,
        vs_vgpr_decl: 11,
        vs_sgpr_decl: 12,
        fs_code_size: 13,
        fs_va: 0xe_0000_0000,
        fs_sgpr_decl: 15,
        fs_vgpr_decl: 16,
        fs_input_ena: 17,
        fs_input_addr: 18,
        fs_input_vgprs: 19,
        vbo_srd_va: 0x14_0000_0000,
        viewport: ptr::null(),
        scissor: ptr::null(),
        blend: ptr::null(),
        dsa: ptr::null(),
        rast: ptr::null(),
        zbuf: ptr::null(),
        cbuf: ptr::null(),
        rt_cbufs: ptr::null(),
        rt_num: 21,
        vbo: ptr::null(),
        consts: [ptr::null(); 2],
        clear: ptr::null(),
        flags: 23,
        fs_vgpr_floor: 22,
        fs_inputs: ptr::null(),
        num_fs_inputs: 24,
    };

    /// The Rust form of [`MAP_INPUT`].
    fn map_input() -> MapInput {
        MapInput {
            prim: 1,
            num_attrs: 2,
            vertex_count: 3,
            vertices_per_patch: 4,
            start: 5,
            textured: 6,
            arena_va: 0x7_0000_0000,
            vs_va: 0x8_0000_0000,
            vs_code_size: 9,
            vs_input_vgprs: 10,
            vs_vgpr_decl: 11,
            vs_sgpr_decl: 12,
            fs_code_size: 13,
            fs_va: 0xe_0000_0000,
            fs_sgpr_decl: 15,
            fs_vgpr_decl: 16,
            fs_input_ena: 17,
            fs_input_addr: 18,
            fs_input_vgprs: 19,
            vbo_srd_va: 0x14_0000_0000,
            rt_num: 21,
            flags: 23,
            fs_vgpr_floor: 22,
            num_fs_inputs: 24,
            ..MapInput::default()
        }
    }

    const VIEWPORT: PipeViewport = PipeViewport {
        translate: [1.0, 2.0, 3.0],
        scale: [4.0, 5.0, 6.0],
    };

    const DSA: PipeDepthStencil = PipeDepthStencil {
        depth_enabled: 1,
        depth_writemask: 1,
        depth_func: 3,
        stencil_enabled: 0,
        stencil_func: 0,
        stencil_ref: 0,
        stencil_valuemask: 0,
        stencil_writemask: 0,
    };

    const RAST: PipeRasterizer = PipeRasterizer {
        front_ccw: 0,
        cull_face: 2,
        fill_front: 0,
        fill_back: 0,
        scissor: 0,
        depth_clip: 0,
    };

    const ZBUF: PipeFbZbuf = PipeFbZbuf {
        base_va: 0x1_3000_0000,
        width: 640,
        height: 480,
        pitch: 2560,
        srd_format: 0x2500_0000,
        size: 0x12_c000,
    };

    const CBUF: PipeFbCbuf = PipeFbCbuf {
        base_va: 0x1_2000_0000,
        width: 800,
        height: 600,
        pitch: 3200,
        srd_format: 0x00c6_0000,
        size: 0x1d_4c00,
        is_offscreen: 1,
    };

    const CLEAR: PipeClear = PipeClear {
        r: 0.25,
        g: 0.5,
        b: 0.75,
        a: 1.0,
    };

    const CB_GATES: CbGatesC = CbGatesC {
        pitch_unify: true,
        pitch_min64: false,
        size_derive: true,
        s23_const: false,
        slot_parity: false,
        stride_truth: false,
        pack_wh_legacy: false,
        cb_geom_hw49: false,
        pad_256: false,
        cb_geom_derive: false,
        viewport_derive: false,
        rb_swap_fix: 1,
    };

    const PITCH_GATES: PitchGatesC = PitchGatesC {
        srd_pitch_pow2: false,
        pitch_unify: false,
        pitch_min64: false,
        srd_pitch_align: true,
        pad_256: false,
    };

    const TILE_GATES: TileGatesC = TileGatesC {
        xy_swap: false,
        macro_swap: false,
        unify: 1,
    };

    fn blend() -> PipeBlend {
        PipeBlend {
            blend_enable: 1,
            rgb_src_factor: 1,
            rgb_dst_factor: 1,
            alpha_src_factor: 1,
            alpha_dst_factor: 1,
            colormask: 5,
            ..PipeBlend::default()
        }
    }

    /// Runs `write` on a value nobody has written and returns it.
    fn written<T>(write: impl FnOnce(*mut T)) -> T {
        let mut value = MaybeUninit::uninit();
        write(value.as_mut_ptr());
        // SAFETY: write wrote the whole value.
        unsafe { value.assume_init() }
    }

    /// Runs `edit` on a state of sevens and returns it.
    fn edited(edit: impl FnOnce(&mut DrawState)) -> DrawState {
        let mut state = DrawState { slots: [7; 128] };
        edit(&mut state);
        state
    }

    /// Negative control: a local that is read from `out` first fails in Miri.
    #[test]
    fn the_encoders_take_uninitialized_memory() {
        let vbo = PipeVbo {
            base_va: 0x1234_5678_9abc,
            stride: 8,
            num_records: 24,
            srd_format: 5,
            ..PipeVbo::default()
        };
        // SAFETY: written passes 4 writable dwords, and vbo is initialized.
        let got = written(|out: *mut [u32; 4]| unsafe {
            lg1xx_rs_map_vbo_srd(&raw const vbo, true, out.cast());
        });
        assert_eq!(got, srd::vbo_srd(&vbo, true));

        // SAFETY: written passes 2 writable dwords, and the struct is initialized.
        let got =
            written(|out: *mut [u32; 2]| unsafe { lg1xx_rs_map_cb_srd(&CBUF, 0, out.cast()) });
        assert_eq!(got, srd::cb_srd(&CBUF, 0));

        // SAFETY: written passes 2 writable dwords, and the struct is initialized.
        let got = written(|out: *mut [u32; 2]| unsafe { lg1xx_rs_map_zbuf_srd(&ZBUF, out.cast()) });
        assert_eq!(got, srd::zbuf_srd(&ZBUF));

        // SAFETY: written passes 4 writable dwords.
        let got = written(|out: *mut [u32; 4]| unsafe {
            lg1xx_rs_map_texbuf_srd(0x1234_5678_9abc, 2, 3, 4, true, out.cast());
        });
        assert_eq!(got, srd::texbuf_srd(0x1234_5678_9abc, 2, 3, 4, true));

        // SAFETY: written passes 4 writable dwords.
        let got = written(|out: *mut [u32; 4]| unsafe {
            lg1xx_rs_map_sampler_srd(1, 2, 3, 2, 0x0400_0000, out.cast());
        });
        assert_eq!(got, srd::sampler_srd(1, 2, 3, 2, 0.0, 0.0, 0x0400_0000));

        let gates = PITCH_GATES.to_hw();
        for (pitch, tiled) in [(0, 0), (5, 1)] {
            // SAFETY: written passes 8 writable dwords, and the gates are initialized.
            let got = written(|out: *mut [u32; 8]| unsafe {
                lg1xx_rs_map_image_srd_ex(
                    0x1_0000_0002,
                    300,
                    4,
                    pitch,
                    6,
                    7,
                    8,
                    9,
                    tiled,
                    &PITCH_GATES,
                    out.cast(),
                );
            });
            let want = srd::image_srd_ex(0x1_0000_0002, 300, 4, 0, pitch, 6, 7, 8, 9, tiled, gates);
            assert_eq!(got, want);
        }

        // SAFETY: written passes 4 writable dwords, and the struct is initialized.
        let got = written(|out: *mut [u32; 4]| unsafe {
            lg1xx_rs_map_viewport_floats(&VIEWPORT, out.cast());
        });
        assert_eq!(got, apply::viewport_floats(&VIEWPORT));
    }

    #[test]
    fn the_closed_encoders_take_uninitialized_memory() {
        // SAFETY: written passes 8 writable dwords.
        let got = written(|out: *mut [u32; 8]| unsafe {
            lg1xx_rs_map_image_srd_closed(
                0x1_0000_0002,
                3,
                4,
                5,
                6,
                7,
                8,
                0,
                1,
                9,
                10,
                1,
                2,
                3,
                4,
                2,
                out.cast(),
            );
        });
        let want =
            srd::image_srd_closed(0x1_0000_0002, 3, 4, 5, 6, 7, 8, 0, 1, 9, 10, 1, 2, 3, 4, 2);
        assert_eq!(got, want);

        // SAFETY: written passes 4 writable dwords.
        let got = written(|out: *mut [u32; 4]| unsafe {
            lg1xx_rs_map_sampler_srd_closed(
                1,
                2,
                3,
                0,
                1,
                1,
                4,
                5,
                1.0,
                2.0,
                3.0,
                0.1,
                0.2,
                0.3,
                0.4,
                out.cast(),
            );
        });
        let want =
            srd::sampler_srd_closed(1, 2, 3, 0, 1, 1, 4, 5, 1.0, 2.0, 3.0, 0.1, 0.2, 0.3, 0.4);
        assert_eq!(got, want);
    }

    #[test]
    fn the_value_entries_forward_every_argument() {
        assert_eq!(lg1xx_rs_map_wrap_closed(3), srd::wrap_closed(3));
        assert_eq!(
            lg1xx_rs_map_border_closed(0.1, 0.2, 0.3, 0.4),
            srd::border_closed(0.1, 0.2, 0.3, 0.4)
        );
        assert_eq!(
            lg1xx_rs_map_dst_sel_closed(1, 2, 3, 4),
            srd::dst_sel_closed(1, 2, 3, 4)
        );
        assert_eq!(lg1xx_rs_map_pitch_uni_el(4, 0, true), 64);
        assert_eq!(lg1xx_rs_map_pitch_uni_el(4, 512, true), 128);
        assert_eq!(lg1xx_rs_map_pack_wh(3, 4, true, false), 0x3_0004);
        assert_eq!(lg1xx_rs_map_pack_wh(3, 4, true, true), 0x4_0003);
        assert_eq!(lg1xx_rs_map_draw_segment_count(5, true), 5);
        assert_eq!(lg1xx_rs_map_draw_segment_count(5, false), 1);
        // SAFETY: the gates are initialized.
        let pitch = unsafe { lg1xx_rs_map_image_srd_pitch(300, &PITCH_GATES) };
        assert_eq!(pitch, 512);

        let gates = TileGatesC {
            macro_swap: true,
            unify: 3,
            ..TILE_GATES
        };
        // SAFETY: the gates are initialized.
        let present = unsafe { lg1xx_rs_map_tile_perm(4, 9, &raw const gates) };
        // SAFETY: the gates are initialized.
        let readback = unsafe { lg1xx_rs_map_tile_perm_linear(4, 9, &raw const gates) };
        assert_eq!((present, readback), (2, 4));
        for linear_order in [false, true] {
            // SAFETY: the gates are initialized.
            let addr =
                unsafe { lg1xx_rs_map_tile_addr(4, 9, 1000, linear_order, &raw const gates) };
            assert_eq!(
                addr,
                tile::tile_addr(4, 9, 1000, linear_order, gates.to_hw())
            );
        }
    }

    #[test]
    fn the_image_srd_edits_forward_every_argument() {
        let words = [u32::MAX; 8];
        let mut got = words;
        let mut want = words;
        // SAFETY: got holds 8 initialized dwords.
        unsafe { lg1xx_rs_map_image_srd_pow2pad(got.as_mut_ptr(), 0) };
        srd::image_srd_pow2pad(&mut want, 0);
        assert_eq!(got, want);
        // SAFETY: got holds 8 initialized dwords.
        unsafe { lg1xx_rs_map_image_srd_level(got.as_mut_ptr(), 1, 2, true) };
        srd::image_srd_level(&mut want, 1, 2, true);
        assert_eq!(got, want);
        assert_ne!(got, words);
    }

    #[test]
    fn the_const_record_takes_uninitialized_memory() {
        let mut size = 0;
        // SAFETY: written passes a writable struct.
        let record = written(|out| size = unsafe { lg1xx_rs_map_const_record(out, 1, 4097, 2) });
        assert_eq!(size, 4096);
        assert_eq!(record, apply::const_record(1, 4097, 2));
    }

    #[test]
    fn the_map_input_keeps_every_scalar() {
        assert_eq!(MAP_INPUT.scalars(), map_input());
        // SAFETY: every pointer is NULL.
        assert_eq!(unsafe { MAP_INPUT.read_apply_input() }, map_input());
        // SAFETY: every pointer is NULL.
        assert_eq!(unsafe { MAP_INPUT.read_clear_input() }, map_input());
    }

    /// Negative control: a read of `scissor`, `vbo` or `clear`, or of one element more
    /// than the count, fails in Miri.
    #[test]
    fn apply_reads_only_what_c_reads() {
        let blend = blend();
        let consts = [(0, 4), (1, 6)].map(|(shader, start_slot)| PipeConst {
            base_va: 0x5_0000_0006,
            size: 16,
            shader,
            start_slot,
        });
        let cbufs = [2, 3, 4].map(|high| PipeFbCbuf {
            base_va: high << 32,
            ..CBUF
        });
        let fs_inputs = [5, 6].map(|param_offset| FsInput {
            param_offset,
            ..FsInput::default()
        });
        let input = MapInputC {
            viewport: &VIEWPORT,
            scissor: ptr::dangling(),
            blend: &raw const blend,
            dsa: &DSA,
            rast: &RAST,
            zbuf: &ZBUF,
            cbuf: &CBUF,
            rt_cbufs: cbufs.as_ptr(),
            rt_num: 3,
            vbo: ptr::dangling(),
            consts: [&raw const consts[0], &raw const consts[1]],
            clear: ptr::dangling(),
            fs_inputs: fs_inputs.as_ptr(),
            num_fs_inputs: 2,
            ..MAP_INPUT
        };
        let mut want_cbufs = [PipeFbCbuf::default(); MAX_RT];
        want_cbufs[..3].copy_from_slice(&cbufs);
        let mut want_fs_inputs = [FsInput::default(); MAX_FS_INPUTS];
        want_fs_inputs[..2].copy_from_slice(&fs_inputs);
        let want_input = MapInput {
            viewport: Some(VIEWPORT),
            blend: Some(blend),
            dsa: Some(DSA),
            rast: Some(RAST),
            zbuf: Some(ZBUF),
            cbuf: Some(CBUF),
            rt_cbufs: Some(want_cbufs),
            rt_num: 3,
            consts: consts.map(Some),
            fs_inputs: Some(want_fs_inputs),
            num_fs_inputs: 2,
            ..map_input()
        };
        // SAFETY: the pointers that apply reads are valid, and the arrays hold the
        // counted elements.
        assert_eq!(unsafe { input.read_apply_input() }, want_input);

        let gates = ApplyGatesC {
            spi_input_map: true,
            rt_num_bits: true,
            rt_cb_srd_slots: true,
            ..ApplyGatesC::default()
        };
        let mut want = DrawState::default();
        apply::apply(&mut want, &want_input, CB_GATES.to_hw(), gates.to_hw());
        // SAFETY: written passes a writable state, the gates are initialized, and the
        // input is as above.
        let got = written(|state: *mut DrawState| unsafe {
            lg1xx_rs_map_apply(state.cast(), &raw const input, &CB_GATES, &raw const gates);
        });
        assert_eq!(got, want);
    }

    /// Negative control: a count without its limit reads past the arrays.
    #[test]
    fn apply_limits_the_counts_to_the_arrays() {
        let cbufs = [CBUF; MAX_RT];
        let fs_inputs = [FsInput {
            param_offset: 5,
            ..FsInput::default()
        }; MAX_FS_INPUTS];
        for count in [9, 33, u32::MAX] {
            let input = MapInputC {
                rt_cbufs: cbufs.as_ptr(),
                rt_num: count,
                fs_inputs: fs_inputs.as_ptr(),
                num_fs_inputs: count.max(33),
                ..MAP_INPUT
            };
            // SAFETY: the two arrays hold their maximum, and the other pointers are NULL.
            let got = unsafe { input.read_apply_input() };
            assert_eq!(got.rt_cbufs, Some(cbufs));
            assert_eq!(got.fs_inputs, Some(fs_inputs));
        }
    }

    /// Negative control: a read of any pointer but `cbuf` and `clear` fails in Miri.
    #[test]
    fn apply_clear_reads_only_the_cbuf_and_the_color() {
        let input = MapInputC {
            viewport: ptr::dangling(),
            scissor: ptr::dangling(),
            blend: ptr::dangling(),
            dsa: ptr::dangling(),
            rast: ptr::dangling(),
            zbuf: ptr::dangling(),
            cbuf: &CBUF,
            rt_cbufs: ptr::dangling(),
            vbo: ptr::dangling(),
            consts: [ptr::dangling(); 2],
            clear: &CLEAR,
            fs_inputs: ptr::dangling(),
            ..MAP_INPUT
        };
        let want_input = MapInput {
            cbuf: Some(CBUF),
            clear: Some(CLEAR),
            ..map_input()
        };
        let mut want = DrawState::default();
        apply::apply_clear(&mut want, &want_input, CB_GATES.to_hw(), false);
        // SAFETY: written passes a writable state, the gates are initialized, and the two
        // pointers that apply_clear reads are valid.
        let got = written(|state: *mut DrawState| unsafe {
            lg1xx_rs_map_apply_clear(state.cast(), &raw const input, &CB_GATES, false);
        });
        assert_eq!(got, want);
    }

    #[test]
    fn the_part_writers_edit_the_state() {
        // SAFETY: the slots are initialized and exclusive, and both structs are initialized.
        let got = edited(|s| unsafe { lg1xx_rs_map_apply_dsa(s.slots.as_mut_ptr(), &DSA, &ZBUF) });
        assert_eq!(got, edited(|s| apply::apply_dsa(s, &DSA, Some(&ZBUF))));

        // SAFETY: the slots are initialized and exclusive, and the struct is initialized.
        let got = edited(|s| unsafe { lg1xx_rs_map_apply_rast(s.slots.as_mut_ptr(), &RAST) });
        assert_eq!(got, edited(|s| apply::apply_rast(s, &RAST)));

        let blend = blend();
        // SAFETY: the slots are initialized and exclusive, and the struct is initialized.
        let got = edited(|s| unsafe {
            lg1xx_rs_map_apply_blend(s.slots.as_mut_ptr(), &raw const blend);
        });
        assert_eq!(got, edited(|s| apply::apply_blend(s, &blend)));
        // SAFETY: the struct is initialized.
        assert!(!unsafe { lg1xx_rs_map_blend_is_identity(&raw const blend) });

        // SAFETY: the slots are initialized and exclusive, and the struct is initialized.
        let got = edited(|s| unsafe { lg1xx_rs_map_set_clear_color(s.slots.as_mut_ptr(), &CLEAR) });
        assert_eq!(got, edited(|s| apply::set_clear_color(s, &CLEAR)));

        // SAFETY: the slots are initialized and exclusive, and both structs are initialized.
        let got = edited(|s| unsafe {
            lg1xx_rs_map_cb_surface(s.slots.as_mut_ptr(), &CBUF, &CB_GATES);
        });
        let want = edited(|s| apply::cb_surface(s, &CBUF, CB_GATES.to_hw()));
        assert_eq!(got, want);
    }

    #[test]
    fn a_null_dsa_still_writes_the_depth_surface() {
        // SAFETY: the slots are initialized and exclusive, the entry accepts a NULL dsa, and
        // the zbuf is initialized.
        let got = edited(|s| unsafe {
            lg1xx_rs_map_apply_dsa(s.slots.as_mut_ptr(), ptr::null(), &ZBUF);
        });
        let mut want = DrawState { slots: [7; 128] };
        want.slots[66] = 0x3000_0000;
        want.slots[67] = 0x2500_0001;
        assert_eq!(got, want);
    }

    /// Negative control: a guard at 128 panics for `i` 51.
    #[test]
    fn user_data_past_the_state_is_skipped() {
        let state = edited(|s| {
            for (shader, i) in [(0, 51), (0, 60), (1, 27)] {
                // SAFETY: the slots are initialized and exclusive.
                unsafe { lg1xx_rs_map_set_user_data(s.slots.as_mut_ptr(), shader, i, u64::MAX) };
            }
        });
        assert_eq!(state, edited(|_| ()));
        let state = edited(|s| {
            let slots = s.slots.as_mut_ptr();
            // SAFETY: the slots are initialized and exclusive.
            unsafe { lg1xx_rs_map_set_user_data(slots, 0, 50, 0x2_0000_0001) };
            // SAFETY: the slots are initialized and exclusive.
            unsafe { lg1xx_rs_map_set_user_data(slots, 0, u32::MAX, 0x4_0000_0003) };
        });
        assert_eq!(state.slots[126..], [1, 2]);
        assert_eq!(state.slots[75..77], [3, 4]);
    }

    #[test]
    fn apply_skips_a_constant_buffer_past_the_state() {
        let applied = |constant: *const PipeConst| {
            let input = MapInputC {
                consts: [constant, ptr::null()],
                ..MAP_INPUT
            };
            // SAFETY: written passes a writable state, the gates are initialized, and
            // constant is NULL or initialized.
            written(|state: *mut DrawState| unsafe {
                let gates = ApplyGatesC::default();
                lg1xx_rs_map_apply(state.cast(), &raw const input, &CB_GATES, &raw const gates);
            })
        };
        let constant = |shader, start_slot| PipeConst {
            base_va: 0x4_0000_0003,
            size: 16,
            shader,
            start_slot,
        };
        let mut want = applied(ptr::null());
        for (shader, start_slot) in [(0, 51), (0, 60), (1, 27)] {
            assert_eq!(applied(&constant(shader, start_slot)), want);
        }
        want.slots[75] = 3;
        want.slots[76] = 4;
        assert_eq!(applied(&constant(0, u32::MAX)), want);
    }

    /// Each geometry reads up to `end`, past the length that C asks for. Negative control:
    /// without the bound the short source returns true, and a bound on the last row alone
    /// misses `h` 5.
    #[test]
    fn the_detile_reads_to_the_true_end_and_not_past_it() {
        let macro_swap = TileGatesC {
            macro_swap: true,
            ..TILE_GATES
        };
        for (gates, w, h, pitch_el, end) in [
            (macro_swap, 8_u32, 1_u32, 16, 280_u64),
            (TILE_GATES, 4, 5, 1, 64),
            (TILE_GATES, 8, 4, 4, 128),
            (TILE_GATES, 4, 4, 0x1000_0000, 64),
        ] {
            let src: Vec<u8> = (0..end).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let len = usize::try_from(w * h * 4).unwrap();
            let detile = |src_bytes, dst: *mut u8| {
                // SAFETY: src holds at least src_bytes bytes, each caller passes len
                // writable bytes, and the gates are initialized.
                unsafe {
                    lg1xx_rs_map_detile_rgba8_pitch(
                        src.as_ptr().cast(),
                        src_bytes,
                        w,
                        h,
                        pitch_el,
                        dst.cast(),
                        &raw const gates,
                    )
                }
            };
            let mut got = Vec::with_capacity(len);
            assert!(detile(end, got.as_mut_ptr()), "w {w} h {h}");
            // SAFETY: the detile returned true, so it wrote every byte.
            unsafe { got.set_len(len) };
            let mut want = vec![0; len];
            assert!(tile::detile_rgba8_pitch(
                &src,
                w,
                h,
                pitch_el,
                &mut want,
                gates.to_hw()
            ));
            assert_eq!(got, want);

            let mut untouched = vec![7; len];
            assert!(!detile(end - 1, untouched.as_mut_ptr()), "w {w} h {h}");
            assert_eq!(untouched, vec![7; len]);
        }
    }

    #[test]
    fn null_inputs_write_nothing() {
        let mut state = DrawState { slots: [7; 128] };
        let slots = state.slots.as_mut_ptr();
        // SAFETY: the entry accepts NULL, and slots holds enough dwords.
        unsafe { lg1xx_rs_map_vbo_srd(ptr::null(), false, slots) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_cb_srd(ptr::null(), 1, slots) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_zbuf_srd(ptr::null(), slots) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_image_srd_ex(1, 2, 3, 4, 5, 6, 7, 8, 9, ptr::null(), slots) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_viewport_floats(ptr::null(), slots) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_dsa(slots, ptr::null(), ptr::null()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_rast(slots, ptr::null()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_blend(slots, ptr::null()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_set_clear_color(slots, ptr::null()) };
        // SAFETY: as above, and the gates are initialized.
        unsafe { lg1xx_rs_map_cb_surface(slots, ptr::null(), &CB_GATES) };
        // SAFETY: as above, and the cbuf is initialized.
        unsafe { lg1xx_rs_map_cb_surface(slots, &CBUF, ptr::null()) };

        let gates = ApplyGatesC::default();
        // SAFETY: as above, and the gates are initialized.
        unsafe { lg1xx_rs_map_apply(slots, ptr::null(), &CB_GATES, &raw const gates) };
        // SAFETY: as above, and every pointer of the input is NULL.
        unsafe { lg1xx_rs_map_apply(slots, &MAP_INPUT, ptr::null(), &raw const gates) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply(slots, &MAP_INPUT, &CB_GATES, ptr::null()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_clear(slots, ptr::null(), &CB_GATES, false) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_clear(slots, &MAP_INPUT, ptr::null(), false) };
        assert_eq!(state.slots, [7; 128]);
    }

    #[test]
    fn null_inputs_return_the_c_value_or_zero() {
        // SAFETY: the entry accepts NULL.
        assert!(unsafe { lg1xx_rs_map_blend_is_identity(ptr::null()) });
        // SAFETY: the entry accepts NULL.
        assert_eq!(unsafe { lg1xx_rs_map_image_srd_pitch(300, ptr::null()) }, 0);
        // SAFETY: the entry accepts NULL.
        assert_eq!(unsafe { lg1xx_rs_map_tile_perm(3, 3, ptr::null()) }, 0);
        // SAFETY: the entry accepts NULL.
        let linear = unsafe { lg1xx_rs_map_tile_perm_linear(3, 3, ptr::null()) };
        assert_eq!(linear, 0);
        // SAFETY: the entry accepts NULL.
        let addr = unsafe { lg1xx_rs_map_tile_addr(3, 3, 256, true, ptr::null()) };
        assert_eq!(addr, 0);
        // SAFETY: the entry accepts NULL.
        let size = unsafe { lg1xx_rs_map_const_record(ptr::null_mut(), 1, 2, 3) };
        assert_eq!(size, 0);

        let src = [1_u8; 256];
        let mut dst = [7_u8; 64];
        let from = src.as_ptr().cast();
        let to = dst.as_mut_ptr().cast();
        for (from, to, gates) in [
            (ptr::null(), to, ptr::from_ref(&TILE_GATES)),
            (from, ptr::null_mut(), ptr::from_ref(&TILE_GATES)),
            (from, to, ptr::null()),
        ] {
            // SAFETY: the entry accepts NULL, src holds 256 bytes and dst holds 64.
            let detiled =
                unsafe { lg1xx_rs_map_detile_rgba8_pitch(from, 256, 4, 4, 16, to, gates) };
            assert!(!detiled);
        }
        assert_eq!(dst, [7; 64]);
    }

    #[test]
    fn null_outputs_are_accepted() {
        let null = ptr::null_mut();
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_vbo_srd(&PipeVbo::default(), false, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_cb_srd(&CBUF, 1, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_zbuf_srd(&ZBUF, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_texbuf_srd(1, 2, 3, 4, false, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_sampler_srd(1, 2, 3, 4, 5, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_image_srd_ex(1, 2, 3, 4, 5, 6, 7, 8, 9, &PITCH_GATES, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_image_srd_pow2pad(null, 1) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_image_srd_level(null, 1, 2, true) };
        // SAFETY: the entry accepts NULL.
        unsafe {
            lg1xx_rs_map_image_srd_closed(
                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, null,
            );
        };
        // SAFETY: the entry accepts NULL.
        unsafe {
            lg1xx_rs_map_sampler_srd_closed(
                1, 2, 3, 4, 5, 6, 7, 8, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, null,
            );
        };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_viewport_floats(&VIEWPORT, null) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_set_user_data(null, 0, 4, 1) };
        // SAFETY: the entry accepts NULL, and every pointer of the input is NULL.
        unsafe { lg1xx_rs_map_apply(null, &MAP_INPUT, &CB_GATES, &ApplyGatesC::default()) };
        // SAFETY: as above.
        unsafe { lg1xx_rs_map_apply_clear(null, &MAP_INPUT, &CB_GATES, false) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_apply_dsa(null, &DSA, &ZBUF) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_apply_rast(null, &RAST) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_apply_blend(null, &blend()) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_set_clear_color(null, &CLEAR) };
        // SAFETY: the entry accepts NULL.
        unsafe { lg1xx_rs_map_cb_surface(null, &CBUF, &CB_GATES) };
    }

    /// Asserts that each gate alone turns on the gate of the same name and no other.
    macro_rules! assert_each_gate {
        ($c:ident, $hw:ident, $off:ident, $($field:ident)*) => {
            assert_eq!($c::default().to_hw(), $off);
            $(
                let gates = $c { $field: true, ..$c::default() };
                assert_eq!(gates.to_hw(), $hw { $field: true, ..$off }, stringify!($field));
            )*
        };
    }

    #[test]
    fn the_pitch_and_tile_gates_keep_every_field() {
        let off = SrdPitchGates {
            srd_pitch_pow2: false,
            pitch_unify: false,
            pitch_min64: false,
            srd_pitch_align: false,
            pad_256: false,
        };
        assert_each_gate!(PitchGatesC, SrdPitchGates, off,
            srd_pitch_pow2 pitch_unify pitch_min64 srd_pitch_align pad_256);

        let off = TileGates {
            xy_swap: false,
            macro_swap: false,
            unify: TileUnify::Present,
        };
        assert_each_gate!(TileGatesC, TileGates, off, xy_swap macro_swap);
        for (unify, want) in [
            (1, TileUnify::Present),
            (2, TileUnify::Readback),
            (3, TileUnify::Off),
            (4, TileUnify::Present),
        ] {
            let gates = TileGatesC {
                unify,
                ..TileGatesC::default()
            };
            assert_eq!(gates.to_hw().unify, want);
        }
    }

    #[test]
    fn the_cb_gates_keep_every_field() {
        let off = CbSurfaceGates {
            pitch_unify: false,
            size_derive: false,
            rb_swap_fix: 0,
            ..CbSurfaceGates::default()
        };
        assert_each_gate!(CbGatesC, CbSurfaceGates, off,
            pitch_unify pitch_min64 size_derive s23_const slot_parity stride_truth
            pack_wh_legacy cb_geom_hw49 pad_256 cb_geom_derive viewport_derive);
        let gates = CbGatesC {
            rb_swap_fix: 2,
            ..CbGatesC::default()
        };
        assert_eq!(gates.to_hw().rb_swap_fix, 2);
    }

    #[test]
    fn the_apply_gates_keep_every_field() {
        let off = ApplyGates {
            cb_offscreen_surf: false,
            rt_num_bits: false,
            ..ApplyGates::default()
        };
        assert_each_gate!(ApplyGatesC, ApplyGates, off,
            slot86_reset test_slot68_bit11 spi_input_map fs_head_legacy fs_head_raise_only
            fs_head_from_carriers slot96_from_attrs slot32_legacy cb_offscreen_surf
            present_linear_cb slot21_22_legacy test_ia_s45_arena rt_num_bits clear_ia_bit22
            rt_blend_slots rt_cb_srd_slots attr_table_on attr_table_retired);

        let values = ApplyGatesC {
            test_s10: 5,
            test_slot96_val: 6,
            ..ApplyGatesC::default()
        };
        assert_eq!(values.to_hw(), off);
        let s10 = ApplyGatesC {
            has_test_s10: true,
            ..values
        };
        let want = ApplyGates {
            test_s10: Some(5),
            ..off
        };
        assert_eq!(s10.to_hw(), want);
        let slot96 = ApplyGatesC {
            has_test_slot96_val: true,
            ..values
        };
        let want = ApplyGates {
            test_slot96_val: Some(6),
            ..off
        };
        assert_eq!(slot96.to_hw(), want);
        for (cb_display_linear, want) in [(0, None), (1, Some(false)), (2, Some(true))] {
            let gates = ApplyGatesC {
                cb_display_linear,
                ..ApplyGatesC::default()
            };
            assert_eq!(gates.to_hw().cb_display_linear, want);
        }
    }

    macro_rules! c_types {
        ($($rust:ty => $c:literal,)*) => {
            $(impl CType for $rust {
                const C_TYPE: &'static str = $c;
            })*
        };
    }

    c_types! {
        [f32; 3] => "float[3]",
        [u32; MAX_VERTEX_ATTRS] => "uint32_t[16]",
        [u64; MAX_VERTEX_ATTRS] => "uint64_t[16]",
        [PipeRtBlend; MAX_RT] => "struct lg1xx_pipe_rt_blend[8]",
        [*const PipeConst; 2] => "const struct lg1xx_pipe_const *[2]",
        *const PipeViewport => "const struct lg1xx_pipe_viewport *",
        *const PipeScissor => "const struct lg1xx_pipe_scissor *",
        *const PipeBlend => "const struct lg1xx_pipe_blend *",
        *const PipeDepthStencil => "const struct lg1xx_pipe_depth_stencil *",
        *const PipeRasterizer => "const struct lg1xx_pipe_rasterizer *",
        *const PipeFbZbuf => "const struct lg1xx_pipe_fb_zbuf *",
        *const PipeFbCbuf => "const struct lg1xx_pipe_fb_cbuf *",
        *const PipeVbo => "const struct lg1xx_pipe_vbo *",
        *const PipeClear => "const struct lg1xx_pipe_clear *",
        *const FsInput => "const struct lg1xx_fs_input *",
    }

    /// Negative control: swapping two header fields fails the `offsetof` asserts.
    #[test]
    #[cfg_attr(miri, ignore = "compiles a C layout probe")]
    fn the_gate_structs_match_the_header() {
        let pitch = layout_probe!("lg1xx_rs.h", "struct lg1xx_rs_pitch_gates", PitchGatesC,
            PitchGatesC::default(),
            srd_pitch_pow2 pitch_unify pitch_min64 srd_pitch_align pad_256);
        assert_layout_probe("lg1xx_capi_pitch_gates", &pitch);
        let tile = layout_probe!("lg1xx_rs.h", "struct lg1xx_rs_tile_gates", TileGatesC,
            TileGatesC::default(),
            xy_swap macro_swap unify);
        assert_layout_probe("lg1xx_capi_tile_gates", &tile);
        let cb = layout_probe!("lg1xx_rs.h", "struct lg1xx_rs_cb_gates", CbGatesC,
            CbGatesC::default(),
            pitch_unify pitch_min64 size_derive s23_const slot_parity stride_truth
            pack_wh_legacy cb_geom_hw49 pad_256 cb_geom_derive viewport_derive rb_swap_fix);
        assert_layout_probe("lg1xx_capi_cb_gates", &cb);
        let apply = layout_probe!("lg1xx_rs.h", "struct lg1xx_rs_apply_gates", ApplyGatesC,
            ApplyGatesC::default(),
            slot86_reset test_slot68_bit11 spi_input_map fs_head_legacy fs_head_raise_only
            fs_head_from_carriers slot96_from_attrs slot32_legacy cb_offscreen_surf
            present_linear_cb slot21_22_legacy test_ia_s45_arena rt_num_bits clear_ia_bit22
            rt_blend_slots rt_cb_srd_slots attr_table_on attr_table_retired has_test_s10
            has_test_slot96_val test_s10 test_slot96_val cb_display_linear);
        assert_layout_probe("lg1xx_capi_apply_gates", &apply);
    }

    /// Negative control: a field moved in `lg1xx_state_map.h` fails the `offsetof` asserts.
    #[test]
    #[cfg_attr(miri, ignore = "compiles a C layout probe")]
    fn the_map_input_matches_the_driver_header() {
        let input = layout_probe!("lg1xx_state_map.h", "struct lg1xx_map_input", MapInputC,
            MAP_INPUT,
            prim num_attrs vertex_count vertices_per_patch start textured arena_va vs_va
            vs_code_size vs_input_vgprs vs_vgpr_decl vs_sgpr_decl fs_code_size fs_va
            fs_sgpr_decl fs_vgpr_decl fs_input_ena fs_input_addr fs_input_vgprs vbo_srd_va
            viewport scissor blend dsa rast zbuf cbuf rt_cbufs rt_num vbo consts clear flags
            fs_vgpr_floor fs_inputs num_fs_inputs);
        assert_layout_probe("lg1xx_capi_map_input", &input);
        let fs_input = layout_probe!("lg1xx_state.h", "struct lg1xx_fs_input", FsInput,
            FsInput::default(),
            semantic_name semantic_index interpolate flags param_offset default_val);
        assert_layout_probe("lg1xx_capi_fs_input", &fs_input);
    }

    /// Negative control: a field moved in `lg1xx_state_map.h` fails the `offsetof` asserts.
    #[test]
    #[cfg_attr(miri, ignore = "compiles a C layout probe")]
    fn the_pipe_structs_match_the_driver_header() {
        let viewport = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_viewport",
            PipeViewport, VIEWPORT, translate scale);
        assert_layout_probe("lg1xx_capi_pipe_viewport", &viewport);
        let rt_blend = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_rt_blend",
            PipeRtBlend, PipeRtBlend::default(),
            blend_enable rgb_func rgb_src_factor rgb_dst_factor alpha_func alpha_src_factor
            alpha_dst_factor colormask);
        assert_layout_probe("lg1xx_capi_pipe_rt_blend", &rt_blend);
        let blend = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_blend", PipeBlend,
            blend(),
            blend_enable rgb_func rgb_src_factor rgb_dst_factor alpha_func alpha_src_factor
            alpha_dst_factor colormask logicop_enable logicop_func independent_blend_enable
            max_rt alpha_to_coverage alpha_to_one rt num_rts);
        assert_layout_probe("lg1xx_capi_pipe_blend", &blend);
        let dsa = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_depth_stencil",
            PipeDepthStencil, DSA,
            depth_enabled depth_writemask depth_func stencil_enabled stencil_func stencil_ref
            stencil_valuemask stencil_writemask);
        assert_layout_probe("lg1xx_capi_pipe_depth_stencil", &dsa);
        let rast = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_rasterizer",
            PipeRasterizer, RAST,
            front_ccw cull_face fill_front fill_back scissor depth_clip);
        assert_layout_probe("lg1xx_capi_pipe_rasterizer", &rast);
        let cbuf = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_fb_cbuf", PipeFbCbuf,
            CBUF,
            base_va width height pitch srd_format size is_offscreen);
        assert_layout_probe("lg1xx_capi_pipe_fb_cbuf", &cbuf);
        let zbuf = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_fb_zbuf", PipeFbZbuf,
            ZBUF,
            base_va width height pitch srd_format size);
        assert_layout_probe("lg1xx_capi_pipe_fb_zbuf", &zbuf);
        let vbo = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_vbo", PipeVbo,
            PipeVbo::default(),
            base_va stride num_records srd_format num_attrs attr_base_va attr_stride
            attr_format attr_num_records);
        assert_layout_probe("lg1xx_capi_pipe_vbo", &vbo);
        let constant = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_const", PipeConst,
            PipeConst::default(),
            base_va size shader start_slot);
        assert_layout_probe("lg1xx_capi_pipe_const", &constant);
        let clear = layout_probe!("lg1xx_state_map.h", "struct lg1xx_pipe_clear", PipeClear,
            CLEAR, r g b a);
        assert_layout_probe("lg1xx_capi_pipe_clear", &clear);
    }
}
