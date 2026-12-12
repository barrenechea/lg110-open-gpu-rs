//! The SRD encoders: pure functions that turn buffer, surface and sampler
//! state into the GCN resource descriptor dwords the LG110 packets carry.
//!
//! Each function ports a C encoder from `lg1xx_state_map.c`, cited by source
//! line, and mirrors its bit layout exactly. The C reads its environment gates
//! with `getenv`, which a `no_std` crate cannot do, so every gate is an
//! explicit parameter and the differential harness drives both sides from one
//! value. The u64 to u32 truncations follow the C `(uint32_t)` casts through
//! infallible `try_from` helpers, because the workspace denies `as` casts.
//!
//! The image SRD encoders, the pitch helpers they share and the closed SRD
//! constructors land here (`RUST_PORT.md` 6.3).

use crate::pitch::{SrdPitchGates, closed_pitch_el_arg, image_srd_pitch};
use crate::types::{PipeFbCbuf, PipeFbZbuf, PipeVbo};

/// The on-screen CB format code, the BGRA8 channel order of the window
/// surface and the DRAW#1 clear default. C: `lg1xx_state_map.h:163`
/// `LG1XX_CB_SRD_FORMAT_BGRA8 0x00c60000u`.
pub const CB_SRD_FORMAT_BGRA8: u32 = 0x00c6_0000;

/// The offscreen CB format code, the channel order switched for an FBO
/// attachment. C: `lg1xx_state_map.h:164` `LG1XX_CB_SRD_FORMAT_OFFSCREEN
/// 0x00e40000u`.
pub const CB_SRD_FORMAT_OFFSCREEN: u32 = 0x00e4_0000;

/// The CB SRD `base_hi` mask, the low 16 bits of the high VA word. C:
/// `lg1xx_state_map.h:171` `LG1XX_CB_SRD_BASEHI_MASK 0x0000ffffu`.
pub const CB_SRD_BASEHI_MASK: u32 = 0x0000_ffff;

/// The Z SRD `base_hi` mask, the low 16 bits of the high VA word. C:
/// `lg1xx_state.h:251` `LG1XX_ZBUF_SRD_BASEHI_MASK 0x0000ffffu`.
pub const ZBUF_SRD_BASEHI_MASK: u32 = 0x0000_ffff;

/// The 2D image resource type, the image SRD word3 type field. C:
/// `lg1xx_state_map.h:693` `LG1XX_IMG_TYPE_2D 0x09`, the
/// `V_008F1C_SQ_RSRC_IMG_2D` value.
pub const IMG_TYPE_2D: u32 = 0x09;

/// The identity RGBA `dst_sel` swizzle for a colour texture, the image SRD
/// word3 swizzle field. C: `lg1xx_state_map.h:694`
/// `LG1XX_IMG_DST_SEL_XYZW 0xFAC`.
pub const IMG_DST_SEL_XYZW: u32 = 0x0fac;

/// The low 32 bits of a GPU VA, the C `(uint32_t)(va & 0xffffffff)` truncation.
#[inline]
fn va_lo(va: u64) -> u32 {
    // INFALLIBLE: the masked value is below 2^32, so try_from never fails.
    u32::try_from(va & 0xffff_ffff).unwrap_or(u32::MAX)
}

/// The bits of a GPU VA above bit 32, the C `(uint32_t)(va >> 32)` truncation.
#[inline]
fn va_hi(va: u64) -> u32 {
    // INFALLIBLE: a u64 shifted right by 32 is below 2^32, so try_from never
    // fails.
    u32::try_from(va >> 32).unwrap_or(u32::MAX)
}

/// The SRD `base_hi` field, the high VA bits above bit 32. C:
/// `lg1xx_state_map.c:104` `lg1xx_srd_base_hi`. T-SRD-BASE-MASK: with `mask`
/// the field is masked to 8 bits, because the closed SRD keeps `base_hi` in
/// `word1[7:0]` and a dirty high bit would otherwise pollute `stride[31:16]`
/// and `base_hi[7:0]` together. Without the mask the raw high bits pass
/// through. The C warns once on a dirty high bit, which a `no_std` crate cannot
/// print, so the warning is dropped and only the returned field is mirrored.
#[must_use]
pub fn srd_base_hi(base_va: u64, mask: bool) -> u32 {
    let hi = va_hi(base_va);
    if mask { hi & 0x00ff } else { hi }
}

/// Encode the 4-dword GCN buffer SRD for a vertex buffer. C:
/// `lg1xx_state_map.c:123` `lg1xx_state_map_vbo_srd`. Byte-verified against a
/// capture: base 0x1020d0000, stride 8, `num_records` 24, format 0x0005f22c
/// gives {0x020d0000, 0x00080001, 0x18, 0x0005f22c} (`lg1xx_state_map.h:630`).
/// `mask` drives T-SRD-BASE-MASK, see [`srd_base_hi`].
#[must_use]
pub fn vbo_srd(vbo: &PipeVbo, mask: bool) -> [u32; 4] {
    [
        va_lo(vbo.base_va),
        srd_base_hi(vbo.base_va, mask) | (vbo.stride << 16),
        vbo.num_records,
        vbo.srd_format,
    ]
}

/// Encode the 2-dword CB render-surface SRD, slots 50 and 51. C:
/// `lg1xx_state_map.c:137` `lg1xx_state_map_cb_srd`. GOV-0200 and GOV-0467:
/// `rb_swap_fix` is the resolved `lg1xx_rb_swap_fix` value
/// (`LG1XX_RB_SWAP_FIX`, default 1), and the channel order follows the target
/// `pipe_format` when it is nonzero, otherwise an offscreen attachment takes
/// the 0x00e4 code. The C resolves the env inside `lg1xx_rb_swap_fix`, which a
/// `no_std` crate cannot read, so the value is a parameter.
#[must_use]
pub fn cb_srd(cb: &PipeFbCbuf, rb_swap_fix: u32) -> [u32; 2] {
    let fmt = if rb_swap_fix != 0 {
        cb.srd_format
    } else if cb.is_offscreen != 0 {
        CB_SRD_FORMAT_OFFSCREEN
    } else {
        cb.srd_format
    };
    [
        va_lo(cb.base_va),
        (va_hi(cb.base_va) & CB_SRD_BASEHI_MASK) | fmt,
    ]
}

/// Encode the 2-dword depth-surface inline SRD, slots 66 and 67, the same
/// layout as the CB SRD. C: `lg1xx_state_map.c:1472` `lg1xx_state_map_zbuf_srd`.
/// D24 carries `surface_info` 0x2500 in `srd_format`. The Z16 and Z32F codes
/// are pending capture.
#[must_use]
pub fn zbuf_srd(zb: &PipeFbZbuf) -> [u32; 2] {
    [
        va_lo(zb.base_va),
        (va_hi(zb.base_va) & ZBUF_SRD_BASEHI_MASK) | zb.srd_format,
    ]
}

/// Encode the 4-dword buffer SRD for a texture buffer, reusing the
/// byte-verified VBO layout. C: `lg1xx_state_map.c:748`
/// `lg1xx_state_map_texbuf_srd`. `mask` drives T-SRD-BASE-MASK, see
/// [`srd_base_hi`].
#[must_use]
pub fn texbuf_srd(
    base_va: u64,
    stride: u32,
    num_records: u32,
    srd_format: u32,
    mask: bool,
) -> [u32; 4] {
    [
        va_lo(base_va),
        srd_base_hi(base_va, mask) | (stride << 16),
        num_records,
        srd_format,
    ]
}

/// Encode the 4-dword sampler SRD. C: `lg1xx_state_map.c:500`
/// `lg1xx_state_map_sampler_srd`. The closed capture (point, `clamp_to_edge`)
/// is {0x00000012, 0x00f00000, 0x20000000, 0x00000000}
/// (`lg1xx_state_map.c:506`). `min_lod` and `max_lod` are carried for
/// signature fidelity, but the C ignores them and hardcodes `MAX_LOD` 15 and
/// `MIN_LOD` 0, so they are unused.
#[must_use]
pub fn sampler_srd(
    wrap_s: u32,
    wrap_t: u32,
    wrap_r: u32,
    filter: u32,
    _min_lod: f32,
    _max_lod: f32,
    mip_filter_bits: u32,
) -> [u32; 4] {
    let flt = filter & 0x3;
    [
        (wrap_s & 0x7) | ((wrap_t & 0x7) << 3) | ((wrap_r & 0x7) << 6) | (flt << 29),
        0x00f0_0000,
        0x2000_0000 | (mip_filter_bits & 0x0c00_0000),
        0,
    ]
}

/// Encode the 8-dword image resource descriptor, the explicit-pitch and
/// explicit-layout version. C: `lg1xx_state_map.c:385`
/// `lg1xx_state_map_image_srd_ex`. The byte-verified 256x256 RGBA8 capture
/// (base 0x1020d0000) is {0x020d0000, 0x80a00001, 0x40400100, 0x92080fac,
/// 0x00200001, 0, 0, 0} (`lg1xx_state_map.c:395`). SRD-ALIGN: `pitch_el` is the
/// BO real row pitch in elements, 0 falls back to the width-derived
/// [`image_srd_pitch`]. `gates.srd_pitch_pow2` selects the closed
/// `max(64, next_pow2(width))` anchor instead (P-SRD-FIELDS P2, default off).
/// `tiled` sets word1 bit31. QST-0304/QST-0307: the old encoders discarded the
/// caller pitch and derived it from the width, so an imported short-pitch BO
/// declared a pitch it did not have. This version takes the real pitch.
/// UNVERIFIED: word1 bit31 (`tiled`) is pending multi-size comparison (C
/// `lg1xx_state_map.c:400`), and the word2 width and height layout is a
/// single-size 256x256 hypothesis pending multi-size capture (C
/// `lg1xx_state_map.c:409`).
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the C encoder argument list plus the gate bundle"
)]
pub fn image_srd_ex(
    base_va: u64,
    width: u32,
    height: u32,
    _depth: u32,
    pitch_el: u32,
    data_format: u32,
    num_format: u32,
    last_level: u32,
    dst_sel: u32,
    tiled: u32,
    gates: SrdPitchGates,
) -> [u32; 8] {
    let pitch = if gates.srd_pitch_pow2 {
        closed_pitch_el_arg(width) & 0x3fff
    } else if pitch_el != 0 {
        pitch_el & 0x3fff
    } else {
        image_srd_pitch(width, gates)
    };
    [
        va_lo(base_va),
        (if tiled != 0 { 0x8000_0000 } else { 0 })
            | (va_hi(base_va) & 0x00ff)
            | ((data_format & 0x3f) << 20)
            | ((num_format & 0xf) << 26),
        0x4000_0000 | (width & 0x3fff) | ((height & 0x3fff) << 14),
        (IMG_TYPE_2D << 28) | 0x0200_0000 | ((last_level & 0xf) << 16) | (dst_sel & 0x0fff),
        (pitch << 13) | 1,
        0,
        0,
        0,
    ]
}

/// Encode the image SRD with an explicit `dst_sel` swizzle, the old semantics
/// where the pitch argument is discarded and word1 bit31 is always set. C:
/// `lg1xx_state_map.c:446` `lg1xx_state_map_image_srd_swz`. T-FMT: the swizzle
/// is `LG1XX_IMG_DST_SEL_XYZW` (colour) or `LG1XX_IMG_DST_SEL_DEPTH` (the
/// closed depth texture), so a unit test can compare the closed depth SRD
/// dword for dword. It forwards to [`image_srd_ex`] with `pitch_el` 0 and
/// `tiled` 1.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the C encoder argument list plus the gate bundle"
)]
pub fn image_srd_swz(
    base_va: u64,
    width: u32,
    height: u32,
    depth: u32,
    _pitch: u32,
    data_format: u32,
    num_format: u32,
    last_level: u32,
    dst_sel: u32,
    gates: SrdPitchGates,
) -> [u32; 8] {
    image_srd_ex(
        base_va,
        width,
        height,
        depth,
        0,
        data_format,
        num_format,
        last_level,
        dst_sel,
        1,
        gates,
    )
}

/// Encode the image SRD for a colour texture with the identity swizzle. C:
/// `lg1xx_state_map.c:459` `lg1xx_state_map_image_srd`. The `pitch` argument is
/// discarded and the pitch is derived from the width through
/// [`image_srd_pitch`], the QST-0304/QST-0307 behaviour. It forwards to
/// [`image_srd_swz`] with [`IMG_DST_SEL_XYZW`].
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the C encoder argument list plus the gate bundle"
)]
pub fn image_srd(
    base_va: u64,
    width: u32,
    height: u32,
    depth: u32,
    _pitch: u32,
    data_format: u32,
    num_format: u32,
    last_level: u32,
    gates: SrdPitchGates,
) -> [u32; 8] {
    image_srd_swz(
        base_va,
        width,
        height,
        depth,
        0,
        data_format,
        num_format,
        last_level,
        IMG_DST_SEL_XYZW,
        gates,
    )
}

/// Set the image SRD word3 bit25 `POW2_PAD` flag, which marks a resource with a
/// mip chain. C: `lg1xx_state_map.c:470` `lg1xx_state_map_image_srd_pow2pad`.
/// T-MIP: the closed samples with a full mip chain carry the bit (word3
/// 0x92080fac) and the single-level samples do not. `lg1xx_state_map_image_srd`
/// sets the bit itself through [`image_srd_ex`]. This rewrites it from a
/// caller-supplied flag.
pub fn image_srd_pow2pad(srd: &mut [u32; 8], pad: u32) {
    srd[3] = (srd[3] & !0x0200_0000) | if pad != 0 { 0x0200_0000 } else { 0 };
}

/// Set the image SRD word3 `BASE_LEVEL` and `LAST_LEVEL` to absolute values. C:
/// `lg1xx_state_map.c:486` `lg1xx_state_map_image_srd_level`. P-SRD-LEVEL
/// (env gate `LG1XX_SRD_BASE_LEVEL`, default off, on only when the value starts
/// with `1`): with the gate off the SRD is untouched, byte-identical. With it
/// on, `LAST_LEVEL[19:16]` becomes the absolute value and `BASE_LEVEL[15:12]`
/// becomes `first_level`. The closed corpus keeps `BASE_LEVEL` 0, so this is a
/// self-consistency fix modelled on radeonsi, not a claimed closed alignment.
pub fn image_srd_level(
    srd: &mut [u32; 8],
    first_level: u32,
    last_level_abs: u32,
    base_level: bool,
) {
    if !base_level {
        return;
    }
    srd[3] = (srd[3] & !0x000f_f000) | ((last_level_abs & 0xf) << 16) | ((first_level & 0xf) << 12);
}

// P-SRD: the closed SRD constructors, bit-faithful ports of the closed
// gsgpu_dri.so functions. The C block at lg1xx_state_map.c:527 cites the ELF
// addresses and the corpus constants. The tables and literals below are copied
// from the closed .rodata and the disassembly, not rewritten.

/// The closed clamp remap table, ELF 0x689490 `DAT_ram_00789490`. C:
/// `lg1xx_state_map.c:543` `lg1xx_closed_wrap_tab`, a `uint8_t[8]`. The closed
/// index is the 3-bit clamp value minus 1, only 1..7 look up the table, and
/// value 0 clears through `bstrins`. The values are the GCN `SQ_TEX_CLAMP_*`
/// codes (refs/mesa-18.3.6/src/amd/common/sid.h).
const CLOSED_WRAP_TAB: [u32; 8] = [4, 2, 6, 1, 5, 3, 7, 0];

/// Remap a Gallium pipe wrap value to the closed clamp code. C:
/// `lg1xx_state_map.c:546` `lg1xx_state_map_wrap_closed`. The closed index is
/// `pipe_wrap - 1` (asm 0x17809c), only `idx < 7` looks up the table (asm
/// 0x1780a8), and anything else returns 0 (asm 0x1780b8). The `& 7` mirrors the
/// closed `andi 0x7` at 0x178354.
#[must_use]
pub fn wrap_closed(pipe_wrap: u32) -> u32 {
    let idx = pipe_wrap.wrapping_sub(1);
    if idx < 7 {
        // INFALLIBLE: idx < 7 indexes the 8-entry table, so try_from holds.
        CLOSED_WRAP_TAB[usize::try_from(idx).unwrap_or(usize::MAX)] & 7
    } else {
        0
    }
}

/// The closed border channel packer, `FUN_ram_00277ee0` ELF 0x177ee0. C:
/// `lg1xx_state_map.c:563` `lg1xx_closed_border_chan`. `c <= 0` gives 0,
/// `c >= 1.0` gives 0xff, otherwise the low byte of `c * 0.99609375f +
/// 32768.0f`. The float literal form is the closed literal (asm 0x177f14 fmul,
/// 0x177f18 fadd, 0x177f1c movfr2gr, 0x177f20 bstrpick), copied as-is, not
/// replaced by integer multiplication. The C comment calls it equivalent to
/// `round(c * 255)` (`lg1xx_state_map.c:560`), but the f32 add rounds half to
/// even, so a tie with an even integer part gives one less, which
/// `border_closed_float_literal_mid_arm` pins.
fn border_chan(c: f32) -> u32 {
    // C: !(0.0f < c) returns 0, which also catches NaN. The positive comparison
    // keeps the same NaN arm without the negated-comparison lint.
    if 0.0_f32 < c {
        if 1.0_f32 <= c {
            return 0xff;
        }
        let v = c * 0.996_093_75_f32 + 32768.0_f32;
        return v.to_bits() & 0xff;
    }
    0
}

/// Pack the four border colour channels into one dword, r in bits 7..0 and so
/// on. C: `lg1xx_state_map.c:576` `lg1xx_state_map_border_closed`.
#[must_use]
pub fn border_closed(r: f32, g: f32, b: f32, a: f32) -> u32 {
    border_chan(r) | (border_chan(g) << 8) | (border_chan(b) << 16) | (border_chan(a) << 24)
}

/// The closed image SRD `DST_SEL` swizzle table, ELF 0x689630
/// `DAT_ram_00789630`. C: `lg1xx_state_map.c:592` `lg1xx_closed_swz_tab`, a
/// `uint8_t[5]`. The first five entries are `{5,6,7,0,1}`, the index is
/// `sel - 1`, only `sel` in 1..5 looks up the table, and anything else defaults
/// to 4 (asm 0x17a490). The four selector bytes come from the closed format
/// swizzle and are not recoverable offline, so the port substitutes the two
/// corpus-derived `dst_sel` values (C `lg1xx_state_map.c:588`).
const CLOSED_SWZ_TAB: [u32; 5] = [5, 6, 7, 0, 1];

/// Map one `DST_SEL` selector byte to the closed swizzle component. C:
/// `lg1xx_state_map.c:595` `lg1xx_closed_swz_comp`. The index is `sel - 1`
/// (asm 0x17a494), `idx <= 4` looks up the table (asm 0x17a49c), and anything
/// else returns 4 (asm 0x17a490). The `& 7` mirrors the closed `andi 0x7`.
fn swz_comp(sel: u32) -> u32 {
    let idx = sel.wrapping_sub(1);
    if idx <= 4 {
        // INFALLIBLE: idx <= 4 indexes the 5-entry table, so try_from holds.
        CLOSED_SWZ_TAB[usize::try_from(idx).unwrap_or(usize::MAX)] & 7
    } else {
        4
    }
}

/// Pack the four `DST_SEL` selector bytes into the image SRD word3 swizzle field.
/// C: `lg1xx_state_map.c:604` `lg1xx_state_map_dst_sel_closed`.
#[must_use]
pub fn dst_sel_closed(sel_x: u32, sel_y: u32, sel_z: u32, sel_w: u32) -> u32 {
    swz_comp(sel_x) | (swz_comp(sel_y) << 3) | (swz_comp(sel_z) << 6) | (swz_comp(sel_w) << 9)
}

/// Encode the 8-dword closed image SRD. C: `lg1xx_state_map.c:624`
/// `lg1xx_state_map_image_srd_closed`, a bit-faithful port of
/// `FUN_ram_0027a040` ELF 0x17a040. The closed callers pass `closed_res11` as
/// the mip-chain flag, `closed_res12` and `closed_res0xbc` with semantics not
/// located (U-2b), and `mtype` whose setter is not located (U-1). The closed
/// constructor does not write `MTYPE`, but this port takes it as a parameter and
/// writes `mtype << 30` into `word1[31:30]`, mirroring the C code at
/// `lg1xx_state_map.c:643`.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the C closed image SRD constructor argument list"
)]
pub fn image_srd_closed(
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
) -> [u32; 8] {
    let mut p6 = base_level_in & 0xf;
    let mut p7 = last_level_in & 0xf;

    // C: w1_dfmt_mtype = ((dfmt & 0x3f) << 20) | (mtype << 30), zeroed when
    // (closed_res0xbc & 3) is 2 or 3 (asm 0x17a42c..0x17a44c). UNVERIFIED U-2b:
    // the res+0xbc semantics are not located, the C caller passes the corpus
    // path value 1 (lg1xx_context.c:2606). UNVERIFIED U-1: the MTYPE setter is
    // not located, the C caller pins the mtype argument to 2 when tiled else 0
    // (lg1xx_context.c:2610).
    let w1_dfmt_mtype = if matches!(closed_res0xbc & 3, 2 | 3) {
        0
    } else {
        (dfmt & 0x3f) << 20 | mtype << 30
    };

    let mut srd = [0_u32; 8];
    srd[1] = (nfmt & 0xf) << 26 | w1_dfmt_mtype | (va_hi(base_va) & 0xff);
    srd[0] = va_lo(base_va);
    srd[2] = 0x4000_0000 | (width & 0x3fff) | ((height & 0x3fff) << 14);

    // C: res+0x12 > 1 branch (asm 0x17a578..0x17a590): p6 = 0 and
    // p7 = floor(log2((closed_res12 & 0xff) | 1)).
    if 1 < (closed_res12 & 0xff) {
        let mut lv = (closed_res12 & 0xff) | 1;
        p6 = 0;
        p7 = 0;
        while lv > 1 {
            p7 += 1;
            lv >>= 1;
        }
    }

    srd[3] = (IMG_TYPE_2D << 28)
        | (u32::from(closed_res11 != 0) << 25)
        | ((p7 & 0xf) << 16)
        | ((p6 & 0xf) << 12)
        | (dst_sel_closed(sel_x, sel_y, sel_z, sel_w) & 0xfff);
    srd[4] = ((pitch_el & 0x1fff) << 13) | 1;
    srd
}

/// The C `(int32_t)(v)` float-to-int truncation toward zero, the LOD step the
/// closed sampler SRD uses (asm `ftintrz.w.s`). f32 to i32 has no `From` or
/// `TryFrom` impl, so the `as` cast is the C truncation. The two infinity arms
/// are absorbed by the cap comparisons, so only a NaN `lod_bias` reaches this
/// step with a result the C leaves indefinite, and the `& mask` there makes the
/// C indefinite and the Rust saturating results agree on the hosts the harness
/// runs on, since `INT_MIN` and 0 both mask to 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "f32 to i32 has no From or TryFrom impl, the as cast is the C (int32_t) truncation toward zero"
)]
fn f32_trunc_i32(v: f32) -> i32 {
    v as i32
}

/// Encode the 4-dword closed sampler SRD. C: `lg1xx_state_map.c:694`
/// `lg1xx_state_map_sampler_srd_closed`, a bit-faithful port of
/// `FUN_ram_00278050` ELF 0x178050. `word0[30:29]` `FILTER_MODE` is not written by
/// the closed constructor, so it stays 0. The min, max and bias LOD fields use
/// the C `(int32_t)` truncation of `v * 256.0f` with the caps the C records.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the C closed sampler SRD constructor argument list"
)]
pub fn sampler_srd_closed(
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
) -> [u32; 4] {
    let mag = u32::from(mag_linear != 0) + if max_anisotropy > 1 { 2 } else { 0 };
    let min = u32::from(min_linear != 0) + if max_anisotropy > 1 { 2 } else { 0 };
    let mip = u32::from(mip_nonzero != 0);

    // C: MIN_LOD (asm 0x1780e8..0x178114): <= 0 gives 0, > 15 gives 0xf00,
    // else (int32_t)(min_lod * 256.0f) & 0xfff. The positive comparison keeps
    // the C NaN arm (0.0 < NaN is false, so NaN gives 0) without the lint.
    let minf = if 0.0_f32 < min_lod {
        if 15.0_f32 < min_lod {
            0xf00
        } else {
            // INFALLIBLE: the mask clears bit 31, so the result is non-negative.
            u32::try_from(f32_trunc_i32(min_lod * 256.0_f32) & 0xfff).unwrap_or(u32::MAX)
        }
    } else {
        0
    };

    // C: MAX_LOD (asm 0x17812c..0x178188): same shape, cap 0xf00.
    let maxf = if 0.0_f32 < max_lod {
        if 15.0_f32 < max_lod {
            0xf00
        } else {
            // INFALLIBLE: the mask clears bit 31, so the result is non-negative.
            u32::try_from(f32_trunc_i32(max_lod * 256.0_f32) & 0xfff).unwrap_or(u32::MAX)
        }
    } else {
        0
    };

    // C: LOD_BIAS (asm 0x178174..0x1781c4): <= -16 gives 0x3000, > 16 gives
    // 0x1000, else (int32_t)(lod_bias * 256.0f) & 0x3fff.
    let bias = if lod_bias <= -16.0_f32 {
        0x3000
    } else if 16.0_f32 < lod_bias {
        0x1000
    } else {
        // INFALLIBLE: the mask clears bit 31, so the result is non-negative.
        u32::try_from(f32_trunc_i32(lod_bias * 256.0_f32) & 0x3fff).unwrap_or(u32::MAX)
    };

    [
        wrap_closed(wrap_s & 7)
            | (wrap_closed(wrap_t & 7) << 3)
            | (wrap_closed(wrap_r & 7) << 6)
            | ((depth_compare & 7) << 12),
        minf | (maxf << 12),
        bias | (mag << 20) | (min << 22) | (mip << 26) | 0x2000_0000,
        border_closed(border_r, border_g, border_b, border_a),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The VBO SRD reproduces the byte-verified capture.
    #[test]
    fn vbo_srd_matches_the_capture() {
        let vbo = PipeVbo {
            base_va: 0x0001_020d_0000,
            stride: 8,
            num_records: 24,
            srd_format: 0x0005_f22c,
            ..PipeVbo::default()
        };
        assert_eq!(
            vbo_srd(&vbo, false),
            [0x020d_0000, 0x0008_0001, 0x0000_0018, 0x0005_f22c]
        );
    }

    /// The CB SRD reproduces the byte-verified capture, `base_hi` 1 with BGRA8.
    #[test]
    fn cb_srd_matches_the_capture() {
        let cb = PipeFbCbuf {
            base_va: 0x0001_020d_0000,
            srd_format: 0x00c6_0000,
            ..PipeFbCbuf::default()
        };
        assert_eq!(cb_srd(&cb, 1), [0x020d_0000, 0x00c6_0001]);
    }

    /// The Z SRD reproduces the depth capture, D24 with `base_hi` 1.
    #[test]
    fn zbuf_srd_matches_the_capture() {
        let zb = PipeFbZbuf {
            base_va: 0x0001_0211_0000,
            srd_format: 0x2500_0000,
            ..PipeFbZbuf::default()
        };
        assert_eq!(zbuf_srd(&zb), [0x0211_0000, 0x2500_0001]);
    }

    /// The sampler SRD reproduces the closed point `clamp_to_edge` capture.
    #[test]
    fn sampler_srd_matches_the_capture() {
        assert_eq!(
            sampler_srd(2, 2, 0, 0, 0.0, 0.0, 0),
            [0x0000_0012, 0x00f0_0000, 0x2000_0000, 0x0000_0000]
        );
    }

    /// T-SRD-BASE-MASK: with the mask on a dirty high bit is masked to 8 bits,
    /// with it off the raw high bits pass through.
    #[test]
    fn srd_base_hi_masks_the_high_bits_when_on() {
        let va = 0x0000_0101_0000_0000u64;
        assert_eq!(srd_base_hi(va, true), 0x01);
        assert_eq!(srd_base_hi(va, false), 0x0101);
    }

    /// The SRD constants reproduce the C macro values.
    #[test]
    fn srd_constants_match_the_c_macros() {
        assert_eq!(CB_SRD_FORMAT_BGRA8, 0x00c6_0000);
        assert_eq!(CB_SRD_FORMAT_OFFSCREEN, 0x00e4_0000);
        assert_eq!(CB_SRD_BASEHI_MASK, 0x0000_ffff);
        assert_eq!(ZBUF_SRD_BASEHI_MASK, 0x0000_ffff);
        assert_eq!(IMG_TYPE_2D, 0x09);
        assert_eq!(IMG_DST_SEL_XYZW, 0x0fac);
    }

    /// The CB SRD offscreen arm switches the format code when `rb_swap_fix` is 0.
    #[test]
    fn cb_srd_offscreen_uses_the_offscreen_format() {
        let cb = PipeFbCbuf {
            base_va: 0x0001_0211_0000,
            srd_format: 0x00c6_0000,
            is_offscreen: 1,
            ..PipeFbCbuf::default()
        };
        assert_eq!(cb_srd(&cb, 0), [0x0211_0000, 0x00e4_0001]);
    }

    /// The sampler SRD pins the filter shift and the mip mask bits.
    #[test]
    fn sampler_srd_pins_the_filter_and_mip_bits() {
        assert_eq!(
            sampler_srd(0, 0, 0, 3, 0.0, 0.0, 0x0c00_0000),
            [0x6000_0000, 0x00f0_0000, 0x2c00_0000, 0x0000_0000]
        );
    }

    /// The VBO SRD forwards the mask to `srd_base_hi` with a dirty high bit.
    #[test]
    fn vbo_srd_forwards_the_mask_with_a_dirty_high_bit() {
        let vbo = PipeVbo {
            base_va: 0x0000_0101_020d_0000,
            stride: 8,
            num_records: 24,
            srd_format: 0x0005_f22c,
            ..PipeVbo::default()
        };
        assert_eq!(
            vbo_srd(&vbo, true),
            [0x020d_0000, 0x0008_0001, 0x0000_0018, 0x0005_f22c]
        );
    }

    /// The texture-buffer SRD reproduces the VBO capture layout.
    #[test]
    fn texbuf_srd_matches_the_vbo_capture() {
        assert_eq!(
            texbuf_srd(0x0001_020d_0000, 8, 24, 0x0005_f22c, false),
            [0x020d_0000, 0x0008_0001, 0x0000_0018, 0x0005_f22c]
        );
    }

    /// The image SRD reproduces the byte-verified 256x256 RGBA8 capture.
    #[test]
    fn image_srd_matches_the_capture() {
        let gates = SrdPitchGates {
            pitch_unify: true,
            ..SrdPitchGates::default()
        };
        assert_eq!(
            image_srd(0x0001_020d_0000, 256, 256, 1, 0, 0x0a, 0, 8, gates),
            [
                0x020d_0000,
                0x80a0_0001,
                0x4040_0100,
                0x9208_0fac,
                0x0020_0001,
                0,
                0,
                0,
            ]
        );
    }

    /// The explicit-pitch arm of the image SRD uses `pitch_el`, not the width.
    #[test]
    fn image_srd_ex_uses_the_explicit_pitch_el() {
        let gates = SrdPitchGates {
            pitch_unify: true,
            ..SrdPitchGates::default()
        };
        let srd = image_srd_ex(
            0x0001_020d_0000,
            256,
            256,
            1,
            0x400,
            0x0a,
            0,
            8,
            0x0fac,
            1,
            gates,
        );
        assert_eq!(srd[4], 0x0080_0001);
    }

    /// The `srd_pitch_pow2` gate selects the closed `max(64, next_pow2)` anchor.
    #[test]
    fn image_srd_ex_pow2_gate_uses_the_closed_anchor() {
        let gates = SrdPitchGates {
            srd_pitch_pow2: true,
            ..SrdPitchGates::default()
        };
        // width 4: the closed anchor floors at 64, so word4 = 64 << 13 | 1.
        let srd = image_srd_ex(0x0001_020d_0000, 4, 4, 1, 0, 0x0a, 0, 0, 0x0fac, 0, gates);
        assert_eq!(srd[4], 0x0008_0001);
    }

    /// The `POW2_PAD` helper sets and clears word3 bit25.
    #[test]
    fn image_srd_pow2pad_sets_and_clears_the_bit() {
        let mut srd = [0, 0, 0, 0x9208_0fac, 0, 0, 0, 0];
        image_srd_pow2pad(&mut srd, 0);
        assert_eq!(srd[3], 0x9008_0fac);
        image_srd_pow2pad(&mut srd, 1);
        assert_eq!(srd[3], 0x9208_0fac);
    }

    /// The level gate leaves the SRD untouched when off and writes absolute
    /// levels when on. The on-write uses `last_level_abs` 2 against a stored
    /// `LAST_LEVEL[19:16]` of 8, so the clear mask must drop the old 8.
    #[test]
    fn image_srd_level_gate_writes_absolute_levels() {
        let mut srd = [0, 0, 0, 0x9208_0fac, 0, 0, 0, 0];
        image_srd_level(&mut srd, 3, 8, false);
        assert_eq!(srd[3], 0x9208_0fac);
        image_srd_level(&mut srd, 3, 2, true);
        assert_eq!(srd[3], 0x9202_3fac);
    }

    /// The closed wrap table maps 1..7 through `lg1xx_closed_wrap_tab` and
    /// returns 0 for the wrap-around 0 and for 8 and above.
    #[test]
    fn wrap_closed_maps_the_table() {
        assert_eq!(wrap_closed(0), 0);
        assert_eq!(wrap_closed(1), 4);
        assert_eq!(wrap_closed(2), 2);
        assert_eq!(wrap_closed(3), 6);
        assert_eq!(wrap_closed(4), 1);
        assert_eq!(wrap_closed(5), 5);
        assert_eq!(wrap_closed(6), 3);
        assert_eq!(wrap_closed(7), 7);
        assert_eq!(wrap_closed(8), 0);
        assert_eq!(wrap_closed(9), 0);
    }

    /// The closed swizzle table reproduces the two corpus-derived `dst_sel`
    /// values, RGBA8 `{0,1,2,3}` gives 0xfac and Z16 `{0,0,0,5}` gives 0x324,
    /// and sel 4 pins table entry 3, which neither corpus vector reaches.
    #[test]
    fn dst_sel_closed_matches_the_corpus_values() {
        assert_eq!(dst_sel_closed(0, 1, 2, 3), 0x0fac);
        assert_eq!(dst_sel_closed(0, 0, 0, 5), 0x0324);
        assert_eq!(dst_sel_closed(4, 4, 4, 4), 0x0000);
    }

    /// The border packer clamps `c <= 0` to 0 and `c >= 1` to 0xff, packs the
    /// four channels, and uses the closed float literal for the mid range.
    #[test]
    fn border_closed_clamps_and_packs() {
        assert_eq!(border_closed(0.0, 0.0, 0.0, 0.0), 0x0000_0000);
        assert_eq!(border_closed(1.0, 1.0, 1.0, 1.0), 0xffff_ffff);
        assert_eq!(border_closed(0.0, 1.0, 0.0, 1.0), 0xff00_ff00);
        assert_eq!(border_closed(0.5, 0.5, 0.5, 0.5), 0x8080_8080);
    }

    /// The closed border mid arm keeps the float literal form, so `c` 0.3 packs
    /// to 0x4c per channel from `c * 0.99609375f + 32768.0f`, while an integer
    /// `round(c * 255)` would give 0x4d. C: `lg1xx_state_map.c:560` records the
    /// float low-byte form as the closed literal and warns against replacing it.
    #[test]
    fn border_closed_float_literal_mid_arm() {
        assert_eq!(border_closed(0.3, 0.3, 0.3, 0.3), 0x4c4c_4c4c);
    }

    /// The closed image SRD constructor output on the byte-verified 256x256
    /// RGBA8 geometry, no mip chain and no MTYPE: {0x020d0000, 0x00a00001,
    /// 0x40400100, 0x90000fac, 0x00200001, 0, 0, 0}. The real closed capture is
    /// 2x2 (`lg1xx_context.c:2756`). Its word1 and word3 match this output.
    #[test]
    fn image_srd_closed_matches_the_capture() {
        assert_eq!(
            image_srd_closed(
                0x0001_020d_0000,
                256,
                256,
                256,
                0x0a,
                0,
                0,
                0,
                1,
                0,
                0,
                0,
                1,
                2,
                3,
                0
            ),
            [
                0x020d_0000,
                0x00a0_0001,
                0x4040_0100,
                0x9000_0fac,
                0x0020_0001,
                0,
                0,
                0,
            ]
        );
    }

    /// The closed image SRD mip-chain flag sets word3 bit25 and `mtype` 2 sets
    /// word1 bit31, the tiled layout the closed caller produces.
    #[test]
    fn image_srd_closed_mip_and_tiled_arms() {
        let srd = image_srd_closed(
            0x0001_020d_0000,
            256,
            256,
            256,
            0x0a,
            0,
            1,
            0,
            1,
            0,
            0,
            0,
            1,
            2,
            3,
            2,
        );
        assert_eq!(srd[1], 0x80a0_0001);
        assert_eq!(srd[3], 0x9200_0fac);
    }

    /// The closed image SRD `closed_res12` above 1 derives `LAST_LEVEL` as
    /// `floor(log2((res12 & 0xff) | 1))`, here `res12` 4 gives `LAST_LEVEL` 2,
    /// and the non-zero `base_level_in` 3 and `last_level_in` 5 pin the `p6 = 0`
    /// and `p7 = 0` resets the branch performs.
    #[test]
    fn image_srd_closed_res12_derives_last_level() {
        let srd = image_srd_closed(
            0x0001_020d_0000,
            256,
            256,
            256,
            0x0a,
            0,
            0,
            4,
            1,
            3,
            5,
            0,
            1,
            2,
            3,
            0,
        );
        assert_eq!(srd[3], 0x9002_0fac);
    }

    /// The closed image SRD `closed_res0xbc` in {2, 3} zeroes the `DATA_FORMAT`
    /// and `MTYPE` field of word1, keeping `NUM_FORMAT` and `base_hi`. The
    /// non-zero `nfmt` 2 and `mtype` 2 make every word1 field observable.
    #[test]
    fn image_srd_closed_res0xbc_zeroes_word1() {
        let srd = image_srd_closed(
            0x0001_020d_0000,
            256,
            256,
            256,
            0x0a,
            2,
            0,
            0,
            2,
            0,
            0,
            0,
            1,
            2,
            3,
            2,
        );
        assert_eq!(srd[1], 0x0800_0001);
    }

    /// The closed sampler SRD reproduces the closed point `clamp_to_edge`
    /// capture: wrap 2/2/0, point filters, `max_lod` 15, zero border, giving
    /// {0x00000012, 0x00f00000, 0x20000000, 0x00000000}.
    #[test]
    fn sampler_srd_closed_matches_the_capture() {
        assert_eq!(
            sampler_srd_closed(2, 2, 0, 0, 0, 0, 1, 0, 0.0, 15.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            [0x0000_0012, 0x00f0_0000, 0x2000_0000, 0x0000_0000]
        );
    }

    /// The closed sampler SRD rich case exercises the wrap table, the linear
    /// and anisotropy filter bits, the mip bit, the depth compare, the LOD
    /// truncation arms and the border float packing together.
    #[test]
    fn sampler_srd_closed_rich_exercises_the_lod_and_border_arms() {
        assert_eq!(
            sampler_srd_closed(1, 1, 1, 1, 1, 1, 2, 3, 1.0, 2.0, -1.0, 0.5, 0.5, 0.5, 0.5),
            [0x0000_3124, 0x0020_0100, 0x24f0_3f00, 0x8080_8080]
        );
    }

    /// The closed sampler SRD LOD cap arms: min and max above 15 clamp to 0xf00,
    /// `lod_bias` at or below -16 clamps to 0x3000 and above 16 clamps to 0x1000,
    /// and a NaN `lod_bias` reaches the truncation step but masks to 0.
    #[test]
    fn sampler_srd_closed_lod_caps_and_nan() {
        // min_lod and max_lod above 15 take the cap arm 0xf00, and lod_bias at
        // or below -16 takes the low cap arm 0x3000.
        assert_eq!(
            sampler_srd_closed(
                0, 0, 0, 0, 0, 0, 1, 0, 16.0, 16.0, -20.0, 0.0, 0.0, 0.0, 0.0
            ),
            [0x0000_0000, 0x00f0_0f00, 0x2000_3000, 0x0000_0000]
        );
        // lod_bias above 16 takes the high cap arm 0x1000.
        assert_eq!(
            sampler_srd_closed(0, 0, 0, 0, 0, 0, 1, 0, 0.0, 0.0, 20.0, 0.0, 0.0, 0.0, 0.0),
            [0x0000_0000, 0x0000_0000, 0x2000_1000, 0x0000_0000]
        );
        // A NaN min_lod takes the <= 0 arm and gives 0, a NaN lod_bias reaches
        // the truncation step and masks to 0, and max_lod 5 truncates to 0x500.
        assert_eq!(
            sampler_srd_closed(
                0,
                0,
                0,
                0,
                0,
                0,
                1,
                0,
                f32::NAN,
                5.0,
                f32::NAN,
                0.0,
                0.0,
                0.0,
                0.0
            ),
            [0x0000_0000, 0x0050_0000, 0x2000_0000, 0x0000_0000]
        );
    }
}
