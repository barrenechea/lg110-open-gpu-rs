//! The LG110 texture and sampler format mapping.
//!
//! This module ports `lg1xx_texture.c` block for block, the texture/sampler
//! format mapping behind the textured-draw path. It carries the format spec
//! table and the pure mappings from a Gallium format or sampler state onto the
//! image-SRD and sampler-SRD field values the context writes. C:
//! `lg1xx_texture.c:43` to `:246`, declarations at `lg1xx_texture.h:38` to
//! `:88` and `lg1xx_state.h:530` to `:531`. The functions are called from
//! `lg1xx_context.c` across the texture bind and SRD supply paths: the format
//! gate and its trace note (`:2281`, `:2284`), the draw-time sampler and image
//! SRD fields (`:2327`, `:2331`, `:2345`), the image-SRD format and mip level
//! (`:2524`, `:2608`), the sampler-SRD wrap and mip filter (`:2675`, `:2681`)
//! and the buffer-SRD format (`:3019`).
//!
//! # Mirror design
//!
//! The mappings read a `pipe_format`, a `pipe_sampler_state`, a
//! `pipe_sampler_view` and a `pipe_resource`. `lg1xx-hw` is a pure logic crate,
//! `no_std` with `forbid(unsafe_code)` and depends only on the workspace parse
//! crate `lg1xx-knobs`, so by design it does not link Gallium. The types are
//! carried as subset mirrors:
//!
//! - [`crate::surface::PipeResource`], the resource mirror the surface helpers
//!   already own, extended with `last_level` for [`last_level`] and [`pow2_pad`].
//! - [`PipeSamplerState`], reduced to the one field [`filter`] reads,
//!   `min_img_filter`. C: `pipe/p_state.h:470` `struct pipe_sampler_state`, the
//!   `unsigned min_img_filter:1` bitfield at `:475`. The C `unsigned` bitfields
//!   are carried here as `u32` enum values, matching [`crate::surface`].
//! - [`PipeSamplerView`], reduced to the fields [`last_level`] reads,
//!   `u.tex.first_level`, `u.tex.last_level` and the `texture` pointer. C:
//!   `pipe/p_state.h:503` `struct pipe_sampler_view`, the `texture` pointer at
//!   `:516` and the `unsigned first_level:8` and `last_level:8` bitfields at
//!   `:522` and `:523`. The `texture` pointer is nullable, so it mirrors as
//!   `Option`, `None` being the C NULL the [`last_level`] clamp skips.
//!
//! The `pipe_tex_wrap`, `pipe_tex_mipfilter` and `pipe_tex_filter` enums are
//! carried as `u32` constants, the same way [`crate::surface`] carries
//! `pipe_format`. The C `default` arms of [`wrap`] and [`mip_filter_word2`] catch
//! values outside the named cases, so the enums are not closed Rust types here.
//!
//! The spec table keeps the C's group labels at `lg1xx_texture.c:44`, `:53`,
//! `:56` and `:64`, the verified-versus-spec-only section markers. They are a
//! deliberate fidelity mirror of the C comments. Each row's `note` and
//! `verified` fields already carry the evidence, so the labels are a category
//! summary kept for structural parity with the C.
//!
//! The `lg1xx_sampler_state` CSO wrapper (C: `lg1xx_texture.h:31`) and the
//! `LG1XX_HAVE_SRD_FILTER_POW2PAD` build macro (C: `lg1xx_texture.h:92`) are not
//! ported. The wrapper is a context-side allocation type, the context slice
//! ports it, and the macro is a C preprocessor gate with no Rust counterpart.

use crate::surface::PipeResource;
use crate::surface::{
    PIPE_FORMAT_B8G8R8A8_SRGB, PIPE_FORMAT_B8G8R8A8_UNORM, PIPE_FORMAT_B8G8R8X8_UNORM,
    PIPE_FORMAT_R8_UNORM, PIPE_FORMAT_R8G8_UNORM, PIPE_FORMAT_R8G8B8_UNORM,
    PIPE_FORMAT_R8G8B8A8_SNORM, PIPE_FORMAT_R8G8B8A8_SRGB, PIPE_FORMAT_R8G8B8A8_UNORM,
    PIPE_FORMAT_R8G8B8X8_UNORM, PIPE_FORMAT_R16_FLOAT, PIPE_FORMAT_R16G16_FLOAT,
    PIPE_FORMAT_R16G16B16A16_FLOAT, PIPE_FORMAT_R32_FLOAT, PIPE_FORMAT_R32G32_FLOAT,
    PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32B32A32_FLOAT, PIPE_FORMAT_S8_UINT_Z24_UNORM,
    PIPE_FORMAT_Z16_UNORM, PIPE_FORMAT_Z32_FLOAT,
};

/// An `enum pipe_tex_wrap` value. C: `pipe/p_defines.h:128`
/// `enum pipe_tex_wrap`, `PIPE_TEX_WRAP_REPEAT = 0` (`:129`) through
/// `PIPE_TEX_WRAP_MIRROR_CLAMP_TO_BORDER = 7` (`:136`).
pub const PIPE_TEX_WRAP_REPEAT: u32 = 0;
pub const PIPE_TEX_WRAP_CLAMP: u32 = 1;
pub const PIPE_TEX_WRAP_CLAMP_TO_EDGE: u32 = 2;
pub const PIPE_TEX_WRAP_CLAMP_TO_BORDER: u32 = 3;
pub const PIPE_TEX_WRAP_MIRROR_REPEAT: u32 = 4;
pub const PIPE_TEX_WRAP_MIRROR_CLAMP: u32 = 5;
pub const PIPE_TEX_WRAP_MIRROR_CLAMP_TO_EDGE: u32 = 6;
pub const PIPE_TEX_WRAP_MIRROR_CLAMP_TO_BORDER: u32 = 7;

/// An `enum pipe_tex_mipfilter` value. C: `pipe/p_defines.h:140`
/// `enum pipe_tex_mipfilter`, `PIPE_TEX_MIPFILTER_NEAREST = 0` (`:141`),
/// `PIPE_TEX_MIPFILTER_LINEAR = 1` (`:142`), `PIPE_TEX_MIPFILTER_NONE = 2`
/// (`:143`).
pub const PIPE_TEX_MIPFILTER_NEAREST: u32 = 0;
pub const PIPE_TEX_MIPFILTER_LINEAR: u32 = 1;
pub const PIPE_TEX_MIPFILTER_NONE: u32 = 2;

/// An `enum pipe_tex_filter` value. C: `pipe/p_defines.h:147`
/// `enum pipe_tex_filter`, `PIPE_TEX_FILTER_NEAREST = 0` (`:148`),
/// `PIPE_TEX_FILTER_LINEAR = 1` (`:149`).
pub const PIPE_TEX_FILTER_NEAREST: u32 = 0;
pub const PIPE_TEX_FILTER_LINEAR: u32 = 1;

/// The GCN SI/VI image data-format and num-format enum values. C:
/// `lg1xx_state_map.h:681` to `:685`, the `V_008F14_*` values from `sid.h`. The
/// K closure (2026-09-08) fixed `8_8_8_8` to `0x0A`, `32_32` to `0x0B`, UNORM to
/// `0x00` and FLOAT to `0x07`.
pub const LG1XX_TEX_DFMT_8_8_8_8: u32 = 0x0a;
pub const LG1XX_TEX_DFMT_32_32: u32 = 0x0b;
pub const LG1XX_TEX_DFMT_Z16: u32 = 0x15;
pub const LG1XX_TEX_NFMT_UNORM: u32 = 0x00;
pub const LG1XX_TEX_NFMT_FLOAT: u32 = 0x07;

/// The spec table's "no sample" marker for both `dfmt` and `nfmt`. C:
/// `lg1xx_texture.c:33` `LG1XX_TEX_FMT_DFMT_UNKNOWN 0xffffffffu`. A format with
/// this marker has no capture sample, so [`image_format`] leaves the out
/// parameters at the caller default.
const TEX_FMT_DFMT_UNKNOWN: u32 = 0xffff_ffff;

/// One row of the format spec table. C: `lg1xx_texture.c:35`
/// `struct lg1xx_tex_format_spec`. A row is `verified` only when it has a
/// capture sample, and only verified rows write the SRD fields.
#[derive(Debug)]
struct TexFormatSpec {
    /// An `enum pipe_format` value, carried as `u32`. C: `lg1xx_texture.c:36`.
    pipe_fmt: u32,
    /// The image-SRD `dfmt`, `word1[25:20]`. C: `lg1xx_texture.c:37`.
    dfmt: u32,
    /// The image-SRD `nfmt`, `word1[29:26]`. C: `lg1xx_texture.c:38`.
    nfmt: u32,
    /// `true` when a capture sample exists and the row may write the SRD. C:
    /// `lg1xx_texture.c:39`.
    verified: bool,
    /// The evidence or gap note. C: `lg1xx_texture.c:40`.
    note: &'static str,
}

/// The format spec table, the single source of the texture format mapping. C:
/// `lg1xx_texture.c:43` `lg1xx_tex_format_specs`. Only the `8_8_8_8` and
/// `32_32/FLOAT` and `Z16` rows are verified by capture. The rest have no sample
/// and keep `TEX_FMT_DFMT_UNKNOWN` rather than an invented value.
static TEX_FORMAT_SPECS: [TexFormatSpec; 20] = [
    // verified: closed image SRD byte for byte (8_8_8_8 / UNORM).
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8B8A8_UNORM,
        dfmt: LG1XX_TEX_DFMT_8_8_8_8,
        nfmt: LG1XX_TEX_NFMT_UNORM,
        verified: true,
        note: "capture: 8_8_8_8 UNORM (arena+0x3400 golden)",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_B8G8R8A8_UNORM,
        dfmt: LG1XX_TEX_DFMT_8_8_8_8,
        nfmt: LG1XX_TEX_NFMT_UNORM,
        verified: true,
        note: "dfmt 同 8_8_8_8；通道序靠 dst_sel，BGRA 恒等 swizzle 未定谳",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8B8X8_UNORM,
        dfmt: LG1XX_TEX_DFMT_8_8_8_8,
        nfmt: LG1XX_TEX_NFMT_UNORM,
        verified: true,
        note: "X8 按 8_8_8_8 采样（alpha 未定义，与闭源 RGBA8 同编码）",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_B8G8R8X8_UNORM,
        dfmt: LG1XX_TEX_DFMT_8_8_8_8,
        nfmt: LG1XX_TEX_NFMT_UNORM,
        verified: true,
        note: "dfmt 同 8_8_8_8；BGRA/X8 swizzle 未定谳",
    },
    // verified: R32G32_FLOAT, VBO buffer-SRD on real hardware plus the same
    // image encoding.
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R32G32_FLOAT,
        dfmt: LG1XX_TEX_DFMT_32_32,
        nfmt: LG1XX_TEX_NFMT_FLOAT,
        verified: true,
        note: "32_32 FLOAT（§15.3 VBO-validated 0x0005f22c 同 dfmt/nfmt）",
    },
    // verified: samplable depth texture Z16, the phase9 closed_depthtex_dt_z16
    // closure. The closed pass-B sample image SRD word1 0x81500001 gives
    // dfmt = (>>20)&0x3f = 0x15 and nfmt = (>>26)&0xf = 0. As an FBO depth
    // attachment it instead uses the slot66/67 D24 code 0x2500, a different
    // use. Z24S8 and Z32F as samplable textures are not captured and stay
    // UNKNOWN.
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_Z16_UNORM,
        dfmt: LG1XX_TEX_DFMT_Z16,
        nfmt: LG1XX_TEX_NFMT_UNORM,
        verified: true,
        note: "capture: 深度纹理 dfmt=0x15/nfmt=0（closed_depthtex_dt_z16）",
    },
    // spec-only: no sample, dfmt and nfmt unknown, no invention allowed.
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8B8_UNORM,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: crate-base.png RGB8；GCN 图像枚举无 8_8_8 → 需定向捕获（见上方设计）",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8_UNORM,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: 单通道纹理未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8_UNORM,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: 双通道纹理未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R16_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: half 格式未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R16G16_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: half 格式未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R16G16B16A16_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: half4 格式未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R32_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: 单通道 float 纹理未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R32G32B32_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: float3 纹理未出现在语料（32_32_32 仅 VBO SRD 见过）",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R32G32B32A32_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: float4 纹理未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8B8A8_SRGB,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: SRGB nfmt 未出现在语料（nfmt 值待捕获）",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_B8G8R8A8_SRGB,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: SRGB nfmt 未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_R8G8B8A8_SNORM,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: SNORM nfmt 未出现在语料",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_S8_UINT_Z24_UNORM,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: shadow 用 depth texture 采样格式未捕获",
    },
    TexFormatSpec {
        pipe_fmt: PIPE_FORMAT_Z32_FLOAT,
        dfmt: TEX_FMT_DFMT_UNKNOWN,
        nfmt: TEX_FMT_DFMT_UNKNOWN,
        verified: false,
        note: "NO SAMPLE: depth float 采样格式未捕获",
    },
];

/// Linear scan of the spec table for one `pipe_format`. C: `lg1xx_texture.c:96`
/// `lg1xx_tex_format_lookup`, `static`, so private. Returns `None` for a format
/// outside the table.
fn tex_format_lookup(pipe_fmt: u32) -> Option<&'static TexFormatSpec> {
    TEX_FORMAT_SPECS
        .iter()
        .find(|spec| spec.pipe_fmt == pipe_fmt)
}

/// Whether a `pipe_format` has a verified mapping. C: `lg1xx_texture.c:109`
/// `lg1xx_texture_format_mapped`, declared `lg1xx_state.h:530`. True only for a
/// table row that is present and verified.
#[must_use]
pub fn format_mapped(pipe_fmt: u32) -> bool {
    tex_format_lookup(pipe_fmt).is_some_and(|spec| spec.verified)
}

/// The evidence or gap note for a `pipe_format`, never null. C:
/// `lg1xx_texture.c:117` `lg1xx_texture_format_spec_note`, declared
/// `lg1xx_state.h:531`. A format outside the table gets the fixed "UNKNOWN
/// FORMAT" note.
#[must_use]
pub fn format_spec_note(pipe_fmt: u32) -> &'static str {
    match tex_format_lookup(pipe_fmt) {
        Some(spec) => spec.note,
        None => "UNKNOWN FORMAT: not in spec table; caller default kept",
    }
}

/// Map a texture format to the image-SRD data/num-format pair. C:
/// `lg1xx_texture.c:125` `lg1xx_texture_image_format`, declared
/// `lg1xx_texture.h:38`. Only a verified row rewrites the out parameters. An
/// unmapped format leaves them at the caller default (`8_8_8_8/UNORM`). The
/// 8888 variants are verified rows whose written value equals that default, so
/// their net effect is unchanged.
#[expect(
    clippy::similar_names,
    reason = "the C parameters are out_dfmt and out_nfmt"
)]
pub fn image_format(fmt: u32, out_dfmt: &mut u32, out_nfmt: &mut u32) {
    if let Some(spec) = tex_format_lookup(fmt) {
        if spec.verified {
            *out_dfmt = spec.dfmt;
            *out_nfmt = spec.nfmt;
        }
    }
}

/// Map a texture format to the MUBUF-format buffer-SRD dword3, the `dst_sel` plus
/// `data_format` plus `num_format` field. C: `lg1xx_texture.c:140`
/// `lg1xx_texture_srd_format`, declared `lg1xx_texture.h:44`. `R32G32_FLOAT`
/// returns the VBO-validated `0x0005f22c`. The four RGBA8/BGRA8 UNORM variants
/// return the best-effort `0x00050fac` derived from the GCN V# layout. Any other
/// format falls back to the validated `0x0005f22c`.
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "the C lists R32G32_FLOAT and the default as separate arms, both returning 0x0005f22c"
)]
pub fn srd_format(fmt: u32) -> u32 {
    match fmt {
        PIPE_FORMAT_R32G32_FLOAT => 0x0005_f22c,
        PIPE_FORMAT_R8G8B8A8_UNORM
        | PIPE_FORMAT_B8G8R8A8_UNORM
        | PIPE_FORMAT_R8G8B8X8_UNORM
        | PIPE_FORMAT_B8G8R8X8_UNORM => 0x0005_0fac,
        _ => 0x0005_f22c,
    }
}

/// Map a `pipe_tex_wrap` value to the GCN 3-bit clamp enum. C: `lg1xx_texture.c:162`
/// `lg1xx_texture_wrap`, declared `lg1xx_texture.h:48`. `REPEAT` is 0 through
/// `CLAMP_TO_EDGE` is 2, the mirror modes continue to 6, and the default arm
/// catches `MIRROR_CLAMP_TO_BORDER` and any other value as 0. The LG110 encoding
/// is pending real hardware.
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "the C maps REPEAT and the default to 0"
)]
pub fn wrap(w: u32) -> u32 {
    match w {
        PIPE_TEX_WRAP_REPEAT => 0,
        PIPE_TEX_WRAP_CLAMP => 1,
        PIPE_TEX_WRAP_CLAMP_TO_EDGE => 2,
        PIPE_TEX_WRAP_CLAMP_TO_BORDER => 3,
        PIPE_TEX_WRAP_MIRROR_REPEAT => 4,
        PIPE_TEX_WRAP_MIRROR_CLAMP => 5,
        PIPE_TEX_WRAP_MIRROR_CLAMP_TO_EDGE => 6,
        _ => 0,
    }
}

/// Mirror of the gallium `pipe_sampler_state` subset, reduced to the field
/// [`filter`] reads. C: `pipe/p_state.h:470` `struct pipe_sampler_state`. The
/// `unsigned min_img_filter:1` bitfield (C: `:475`) is carried as a `u32` enum
/// value, matching [`crate::surface`].
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PipeSamplerState {
    /// The `unsigned min_img_filter:1` bitfield, carried as a `u32` value.
    /// C: `pipe/p_state.h:475`.
    pub min_img_filter: u32,
}

/// Map a sampler state's minification filter to the GCN filter enum. C:
/// `lg1xx_texture.c:178` `lg1xx_texture_filter`, declared `lg1xx_texture.h:51`.
/// A null sampler state is 0. Otherwise point is 0 and linear is 1. The LG110
/// encoding is pending.
#[must_use]
pub fn filter(sampler: Option<PipeSamplerState>) -> u32 {
    match sampler {
        None => 0,
        Some(sampler) => u32::from(sampler.min_img_filter == PIPE_TEX_FILTER_LINEAR),
    }
}

/// Mirror of the gallium `pipe_sampler_view` subset, reduced to the fields
/// [`last_level`] reads. C: `pipe/p_state.h:503` `struct pipe_sampler_view`. The
/// `texture` pointer (C: `:516`) mirrors as `Option`, `None` being the C NULL,
/// and the `unsigned first_level:8` and `last_level:8` bitfields (C: `:522` and
/// `:523`) mirror as `u8`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PipeSamplerView<'a> {
    /// The `unsigned u.tex.first_level:8` bitfield. C: `pipe/p_state.h:522`.
    pub first_level: u8,
    /// The `unsigned u.tex.last_level:8` bitfield. C: `pipe/p_state.h:523`.
    pub last_level: u8,
    /// The `struct pipe_resource *texture`, `None` for the C NULL. C:
    /// `pipe/p_state.h:516`.
    pub texture: Option<&'a PipeResource>,
}

/// Derive the `LAST_LEVEL` field, image-SRD `word3[19:16]`. C: `lg1xx_texture.c:188`
/// `lg1xx_texture_last_level`, declared `lg1xx_texture.h:58`. A null view is 0.
/// The view may not claim more mip levels than the resource allocated, so `last`
/// is clamped to the resource `last_level` when a texture is present. When
/// `last` is below `first` the result is 0, otherwise it is `last - first`
/// capped to the 4-bit field maximum of 15.
#[must_use]
pub fn last_level(view: Option<PipeSamplerView<'_>>) -> u32 {
    let Some(view) = view else {
        return 0;
    };

    let first = u32::from(view.first_level);
    let mut last = u32::from(view.last_level);

    // The view must not claim levels past the resource, or hardware may read an
    // unallocated level.
    if let Some(texture) = view.texture {
        let resource_last = u32::from(texture.last_level);
        if last > resource_last {
            last = resource_last;
        }
    }

    if last < first {
        return 0;
    }

    last -= first;
    // word3[19:16] is only 4 bits.
    if last > 15 {
        last = 15;
    }
    last
}

/// Encode the `MIP_FILTER` field, sampler `word2[27:26]`. C: `lg1xx_texture.c:213`
/// `lg1xx_texture_mip_filter_word2`, declared `lg1xx_texture.h:68`. NEAREST is
/// bit 1, LINEAR is bit 2, NONE and any other value are 0, then shifted to bit
/// 26. The LINEAR value comes from the gfx7 enum. The LG110 direct evidence is
/// still missing, so the trilinear case is not settled until real hardware.
#[must_use]
pub fn mip_filter_word2(mf: u32) -> u32 {
    let bits = match mf {
        PIPE_TEX_MIPFILTER_NEAREST => 1,
        PIPE_TEX_MIPFILTER_LINEAR => 2,
        _ => 0,
    };
    bits << 26
}

/// Encode the `XY_MAG` and `XY_MIN` filter bits, sampler `word2[21:20]` and
/// `[23:22]`. C: `lg1xx_texture.c:232` `lg1xx_texture_xy_filter_word2`, declared
/// `lg1xx_texture.h:78`. Only LINEAR maps to 1. NEAREST and any other value,
/// including anisotropic which has no sample, map to 0 with no invented 2 or 3.
/// The closed corpus fixed MAG and MIN as BILINEAR against a NEAREST baseline.
#[must_use]
pub fn xy_filter_word2(mag: u32, min: u32) -> u32 {
    let m = u32::from(mag == PIPE_TEX_FILTER_LINEAR);
    let n = u32::from(min == PIPE_TEX_FILTER_LINEAR);
    (m << 20) | (n << 22)
}

/// Encode the image-SRD `word3[25]` `POW2_PAD` bit, set when the resource has a
/// mip chain. C: `lg1xx_texture.c:243` `lg1xx_texture_pow2_pad`, declared
/// `lg1xx_texture.h:88`. A null resource or a `last_level` of 0 is 0, otherwise
/// 1. The same formula as the GCN SI and modern AMD descriptors.
#[must_use]
pub fn pow2_pad(tex: Option<&PipeResource>) -> u32 {
    match tex {
        Some(tex) if tex.last_level > 0 => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a resource mirror for the texture functions, which read only
    /// `last_level`. The other fields are zero, the surface helpers do not run
    /// here.
    fn resource(last_level: u8) -> PipeResource {
        PipeResource {
            width0: 0,
            height0: 0,
            depth0: 0,
            array_size: 0,
            format: 0,
            target: 0,
            last_level,
        }
    }

    /// The tex enums and the image format constants pin the C values. Negative
    /// control: a wrong constant value fails.
    #[test]
    fn constants_pin_the_c_values() {
        assert_eq!(PIPE_TEX_WRAP_REPEAT, 0);
        assert_eq!(PIPE_TEX_WRAP_CLAMP, 1);
        assert_eq!(PIPE_TEX_WRAP_CLAMP_TO_EDGE, 2);
        assert_eq!(PIPE_TEX_WRAP_CLAMP_TO_BORDER, 3);
        assert_eq!(PIPE_TEX_WRAP_MIRROR_REPEAT, 4);
        assert_eq!(PIPE_TEX_WRAP_MIRROR_CLAMP, 5);
        assert_eq!(PIPE_TEX_WRAP_MIRROR_CLAMP_TO_EDGE, 6);
        assert_eq!(PIPE_TEX_WRAP_MIRROR_CLAMP_TO_BORDER, 7);
        assert_eq!(PIPE_TEX_MIPFILTER_NEAREST, 0);
        assert_eq!(PIPE_TEX_MIPFILTER_LINEAR, 1);
        assert_eq!(PIPE_TEX_MIPFILTER_NONE, 2);
        assert_eq!(PIPE_TEX_FILTER_NEAREST, 0);
        assert_eq!(PIPE_TEX_FILTER_LINEAR, 1);
        assert_eq!(LG1XX_TEX_DFMT_8_8_8_8, 0x0a);
        assert_eq!(LG1XX_TEX_DFMT_32_32, 0x0b);
        assert_eq!(LG1XX_TEX_DFMT_Z16, 0x15);
        assert_eq!(LG1XX_TEX_NFMT_UNORM, 0x00);
        assert_eq!(LG1XX_TEX_NFMT_FLOAT, 0x07);
        assert_eq!(TEX_FMT_DFMT_UNKNOWN, 0xffff_ffff);
    }

    /// The spec table has 20 rows, six verified with real formats and fourteen
    /// unverified with the unknown marker. Negative control: flipping one
    /// `verified` flag or one `dfmt` fails.
    #[test]
    fn spec_table_shape_and_markers() {
        assert_eq!(TEX_FORMAT_SPECS.len(), 20);
        assert_eq!(TEX_FORMAT_SPECS.iter().filter(|s| s.verified).count(), 6);
        for spec in TEX_FORMAT_SPECS.iter().filter(|s| s.verified) {
            assert_ne!(spec.dfmt, TEX_FMT_DFMT_UNKNOWN);
            assert_ne!(spec.nfmt, TEX_FMT_DFMT_UNKNOWN);
        }
        for spec in TEX_FORMAT_SPECS.iter().filter(|s| !s.verified) {
            assert_eq!(spec.dfmt, TEX_FMT_DFMT_UNKNOWN);
            assert_eq!(spec.nfmt, TEX_FMT_DFMT_UNKNOWN);
        }
    }

    /// The verified rows carry the captured formats. Negative control: a wrong
    /// `dfmt` or `nfmt` on any verified row fails.
    #[test]
    fn verified_rows_carry_the_captured_formats() {
        for fmt in [
            PIPE_FORMAT_R8G8B8A8_UNORM,
            PIPE_FORMAT_B8G8R8A8_UNORM,
            PIPE_FORMAT_R8G8B8X8_UNORM,
            PIPE_FORMAT_B8G8R8X8_UNORM,
        ] {
            let spec = tex_format_lookup(fmt).expect("format is in the table");
            assert_eq!(spec.dfmt, LG1XX_TEX_DFMT_8_8_8_8);
            assert_eq!(spec.nfmt, LG1XX_TEX_NFMT_UNORM);
        }
        let spec = tex_format_lookup(PIPE_FORMAT_R32G32_FLOAT).expect("in table");
        assert_eq!(spec.dfmt, LG1XX_TEX_DFMT_32_32);
        assert_eq!(spec.nfmt, LG1XX_TEX_NFMT_FLOAT);
        let spec = tex_format_lookup(PIPE_FORMAT_Z16_UNORM).expect("in table");
        assert_eq!(spec.dfmt, LG1XX_TEX_DFMT_Z16);
        assert_eq!(spec.nfmt, LG1XX_TEX_NFMT_UNORM);
    }

    /// `format_mapped` is true only for a present verified row. Negative
    /// control: dropping the `verified` check makes an unverified format true.
    #[test]
    fn format_mapped_only_verified() {
        assert!(format_mapped(PIPE_FORMAT_R8G8B8A8_UNORM));
        assert!(format_mapped(PIPE_FORMAT_B8G8R8A8_UNORM));
        assert!(format_mapped(PIPE_FORMAT_R8G8B8X8_UNORM));
        assert!(format_mapped(PIPE_FORMAT_B8G8R8X8_UNORM));
        assert!(format_mapped(PIPE_FORMAT_R32G32_FLOAT));
        assert!(format_mapped(PIPE_FORMAT_Z16_UNORM));
        // Present but unverified.
        assert!(!format_mapped(PIPE_FORMAT_R8G8B8_UNORM));
        assert!(!format_mapped(PIPE_FORMAT_R8_UNORM));
        assert!(!format_mapped(PIPE_FORMAT_Z32_FLOAT));
        // Absent from the table.
        assert!(!format_mapped(0));
        assert!(!format_mapped(999));
    }

    /// The C macro name a dfmt value carries in the C source, so the test can
    /// pin each C row's dfmt macro against the Rust value. The unknown marker
    /// maps to the C's `LG1XX_TEX_FMT_DFMT_UNKNOWN` name.
    fn c_dfmt_macro(dfmt: u32) -> &'static str {
        match dfmt {
            LG1XX_TEX_DFMT_8_8_8_8 => "LG1XX_TEX_DFMT_8_8_8_8",
            LG1XX_TEX_DFMT_32_32 => "LG1XX_TEX_DFMT_32_32",
            LG1XX_TEX_DFMT_Z16 => "LG1XX_TEX_DFMT_Z16",
            TEX_FMT_DFMT_UNKNOWN => "LG1XX_TEX_FMT_DFMT_UNKNOWN",
            _ => "",
        }
    }

    /// The C macro name an nfmt value carries in the C source. The unknown
    /// marker maps to the C's `LG1XX_TEX_FMT_DFMT_UNKNOWN` name.
    fn c_nfmt_macro(nfmt: u32) -> &'static str {
        match nfmt {
            LG1XX_TEX_NFMT_UNORM => "LG1XX_TEX_NFMT_UNORM",
            LG1XX_TEX_NFMT_FLOAT => "LG1XX_TEX_NFMT_FLOAT",
            TEX_FMT_DFMT_UNKNOWN => "LG1XX_TEX_FMT_DFMT_UNKNOWN",
            _ => "",
        }
    }

    /// Every table row pins its `pipe_fmt`, dfmt macro, nfmt macro, verified
    /// literal and note against the C source, byte for byte. `format_spec_note`
    /// returns the row note or the fixed unknown note. Negative control: a wrong
    /// macro, verified literal, truncated or misplaced note, a missing unknown
    /// arm, or a row added to or removed from the C table fails.
    #[test]
    fn format_spec_note_matches_the_table() {
        // The C source owns the note strings and their pipe_fmt rows, read at
        // compile time so a C-side edit fails this test.
        const C_SOURCE: &str = include_str!(
            "../../../../src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx/lg1xx_texture.c"
        );
        // The pipe_fmt names in table order, so each row binds to the C row that
        // carries the same pipe_fmt. A row swapped onto another pipe_fmt fails.
        const PIPE_FMT_NAMES: [&str; 20] = [
            "PIPE_FORMAT_R8G8B8A8_UNORM",
            "PIPE_FORMAT_B8G8R8A8_UNORM",
            "PIPE_FORMAT_R8G8B8X8_UNORM",
            "PIPE_FORMAT_B8G8R8X8_UNORM",
            "PIPE_FORMAT_R32G32_FLOAT",
            "PIPE_FORMAT_Z16_UNORM",
            "PIPE_FORMAT_R8G8B8_UNORM",
            "PIPE_FORMAT_R8_UNORM",
            "PIPE_FORMAT_R8G8_UNORM",
            "PIPE_FORMAT_R16_FLOAT",
            "PIPE_FORMAT_R16G16_FLOAT",
            "PIPE_FORMAT_R16G16B16A16_FLOAT",
            "PIPE_FORMAT_R32_FLOAT",
            "PIPE_FORMAT_R32G32B32_FLOAT",
            "PIPE_FORMAT_R32G32B32A32_FLOAT",
            "PIPE_FORMAT_R8G8B8A8_SRGB",
            "PIPE_FORMAT_B8G8R8A8_SRGB",
            "PIPE_FORMAT_R8G8B8A8_SNORM",
            "PIPE_FORMAT_S8_UINT_Z24_UNORM",
            "PIPE_FORMAT_Z32_FLOAT",
        ];
        for (i, spec) in TEX_FORMAT_SPECS.iter().enumerate() {
            let name = PIPE_FMT_NAMES[i];
            let start = C_SOURCE.find(name).expect("pipe_fmt is in the C table");
            // The row runs from this pipe_fmt to the next pipe_fmt, so the note
            // must sit between them, which binds the note to this pipe_fmt.
            let after = &C_SOURCE[start + name.len()..];
            let row_end = after.find("PIPE_FORMAT_").unwrap_or(after.len());
            let row = &after[..row_end];
            // The dfmt and nfmt macros are the first two `LG1XX_TEX_` tokens
            // after the pipe_fmt name, each followed by a comma. Pin them to the
            // C names the spec values map to, so a C-side macro swap or a wrong
            // Rust value fails.
            let dfmt_start = after.find("LG1XX_TEX_").expect("dfmt macro on the row");
            let dfmt_comma = dfmt_start
                + after[dfmt_start..]
                    .find(',')
                    .expect("dfmt macro ends at a comma");
            let dfmt_macro = &after[dfmt_start..dfmt_comma];
            let nfmt_rel = after[dfmt_comma + 1..]
                .find("LG1XX_TEX_")
                .expect("nfmt macro on the row");
            let nfmt_start = dfmt_comma + 1 + nfmt_rel;
            let nfmt_comma = nfmt_start
                + after[nfmt_start..]
                    .find(',')
                    .expect("nfmt macro ends at a comma");
            let nfmt_macro = &after[nfmt_start..nfmt_comma];
            assert_eq!(dfmt_macro, c_dfmt_macro(spec.dfmt));
            assert_eq!(nfmt_macro, c_nfmt_macro(spec.nfmt));
            // The C stores each note as a quoted string, so the byte before the
            // note and the byte after it are both quotes. This pins the note to
            // the C text exactly, so a truncated or extended note fails.
            let note_start = row.find(spec.note).expect("note is on the C row");
            assert_eq!(row.as_bytes()[note_start - 1], b'"');
            assert_eq!(row.as_bytes()[note_start + spec.note.len()], b'"');
            // The verified literal sits right before the note's opening quote,
            // so a flipped verified flag fails.
            assert!(
                row[..note_start - 1].ends_with(if spec.verified { "true, " } else { "false, " }),
                "verified literal mismatch on {name}"
            );
            assert_eq!(format_spec_note(spec.pipe_fmt), spec.note);
        }
        // The C table has exactly 20 rows, so a row added to or removed from it
        // fails.
        assert_eq!(C_SOURCE.matches("{ PIPE_FORMAT_").count(), 20);
        assert_eq!(
            format_spec_note(999),
            "UNKNOWN FORMAT: not in spec table; caller default kept"
        );
        assert!(C_SOURCE.contains("UNKNOWN FORMAT: not in spec table; caller default kept"));
    }

    /// `image_format` rewrites only a verified row and leaves an unmapped format
    /// at the caller default. Negative control: a wrong verified write or a write
    /// on an unverified row fails.
    #[test]
    fn image_format_verified_writes_unverified_keeps() {
        // All four RGBA8/BGRA8 UNORM variants write 8_8_8_8/UNORM.
        for fmt in [
            PIPE_FORMAT_R8G8B8A8_UNORM,
            PIPE_FORMAT_B8G8R8A8_UNORM,
            PIPE_FORMAT_R8G8B8X8_UNORM,
            PIPE_FORMAT_B8G8R8X8_UNORM,
        ] {
            let mut dfmt = 0xdead_beef;
            let mut nfmt = 0xdead_beef;
            image_format(fmt, &mut dfmt, &mut nfmt);
            assert_eq!(dfmt, LG1XX_TEX_DFMT_8_8_8_8);
            assert_eq!(nfmt, LG1XX_TEX_NFMT_UNORM);
        }

        let mut dfmt = 0xdead_beef;
        let mut nfmt = 0xdead_beef;
        image_format(PIPE_FORMAT_R32G32_FLOAT, &mut dfmt, &mut nfmt);
        assert_eq!(dfmt, LG1XX_TEX_DFMT_32_32);
        assert_eq!(nfmt, LG1XX_TEX_NFMT_FLOAT);

        image_format(PIPE_FORMAT_Z16_UNORM, &mut dfmt, &mut nfmt);
        assert_eq!(dfmt, LG1XX_TEX_DFMT_Z16);
        assert_eq!(nfmt, LG1XX_TEX_NFMT_UNORM);

        // Unverified row keeps the caller default.
        dfmt = 0xdead_beef;
        nfmt = 0xdead_beef;
        image_format(PIPE_FORMAT_R8G8B8_UNORM, &mut dfmt, &mut nfmt);
        assert_eq!(dfmt, 0xdead_beef);
        assert_eq!(nfmt, 0xdead_beef);

        // Absent format keeps the caller default.
        image_format(999, &mut dfmt, &mut nfmt);
        assert_eq!(dfmt, 0xdead_beef);
        assert_eq!(nfmt, 0xdead_beef);
    }

    /// `srd_format` matches the C switch. Negative control: a wrong return value
    /// fails.
    #[test]
    fn srd_format_matches_the_c_switch() {
        assert_eq!(srd_format(PIPE_FORMAT_R32G32_FLOAT), 0x0005_f22c);
        assert_eq!(srd_format(PIPE_FORMAT_R8G8B8A8_UNORM), 0x0005_0fac);
        assert_eq!(srd_format(PIPE_FORMAT_B8G8R8A8_UNORM), 0x0005_0fac);
        assert_eq!(srd_format(PIPE_FORMAT_R8G8B8X8_UNORM), 0x0005_0fac);
        assert_eq!(srd_format(PIPE_FORMAT_B8G8R8X8_UNORM), 0x0005_0fac);
        // Default falls back to the validated R32G32_FLOAT.
        assert_eq!(srd_format(PIPE_FORMAT_R8_UNORM), 0x0005_f22c);
        assert_eq!(srd_format(0), 0x0005_f22c);
        assert_eq!(srd_format(999), 0x0005_f22c);
    }

    /// `wrap` maps each mode and the default arm catches the rest. Negative
    /// control: a wrong mapping or a missing default fails.
    #[test]
    fn wrap_maps_each_mode() {
        assert_eq!(wrap(PIPE_TEX_WRAP_REPEAT), 0);
        assert_eq!(wrap(PIPE_TEX_WRAP_CLAMP), 1);
        assert_eq!(wrap(PIPE_TEX_WRAP_CLAMP_TO_EDGE), 2);
        assert_eq!(wrap(PIPE_TEX_WRAP_CLAMP_TO_BORDER), 3);
        assert_eq!(wrap(PIPE_TEX_WRAP_MIRROR_REPEAT), 4);
        assert_eq!(wrap(PIPE_TEX_WRAP_MIRROR_CLAMP), 5);
        assert_eq!(wrap(PIPE_TEX_WRAP_MIRROR_CLAMP_TO_EDGE), 6);
        // MIRROR_CLAMP_TO_BORDER and out-of-range values hit the default 0.
        assert_eq!(wrap(PIPE_TEX_WRAP_MIRROR_CLAMP_TO_BORDER), 0);
        assert_eq!(wrap(8), 0);
        assert_eq!(wrap(99), 0);
    }

    /// `filter` is 0 for a null sampler, 1 for linear, 0 otherwise. Negative
    /// control: an inverted comparison fails.
    #[test]
    fn filter_null_and_linear() {
        assert_eq!(filter(None), 0);
        assert_eq!(
            filter(Some(PipeSamplerState {
                min_img_filter: PIPE_TEX_FILTER_LINEAR,
            })),
            1
        );
        assert_eq!(
            filter(Some(PipeSamplerState {
                min_img_filter: PIPE_TEX_FILTER_NEAREST,
            })),
            0
        );
        // Any other value is not linear, so 0.
        assert_eq!(filter(Some(PipeSamplerState { min_img_filter: 7 })), 0);
    }

    /// `last_level` derives the mip count with the resource clamp and the 4-bit
    /// cap. Negative control: a missing clamp or a missing cap fails.
    #[test]
    fn last_level_clamp_and_cap() {
        // Null view.
        assert_eq!(last_level(None), 0);

        // Basic last - first, no texture so no clamp.
        let view = PipeSamplerView {
            first_level: 2,
            last_level: 8,
            texture: None,
        };
        assert_eq!(last_level(Some(view)), 6);

        // Clamp to the resource last_level.
        let res = resource(3);
        let view = PipeSamplerView {
            first_level: 0,
            last_level: 8,
            texture: Some(&res),
        };
        assert_eq!(last_level(Some(view)), 3);

        // No clamp when last is already within the resource.
        let res = resource(8);
        let view = PipeSamplerView {
            first_level: 0,
            last_level: 3,
            texture: Some(&res),
        };
        assert_eq!(last_level(Some(view)), 3);

        // last below first is 0.
        let view = PipeSamplerView {
            first_level: 5,
            last_level: 2,
            texture: None,
        };
        assert_eq!(last_level(Some(view)), 0);

        // 4-bit cap at 15, no texture so no clamp.
        let view = PipeSamplerView {
            first_level: 0,
            last_level: 20,
            texture: None,
        };
        assert_eq!(last_level(Some(view)), 15);

        // Clamp before compare: a resource below first clamps last under first,
        // so the result is 0, not last - first.
        let res = resource(2);
        let view = PipeSamplerView {
            first_level: 5,
            last_level: 8,
            texture: Some(&res),
        };
        assert_eq!(last_level(Some(view)), 0);

        // Subtract before cap: last - first is 10, under the cap, so the cap
        // does not run.
        let view = PipeSamplerView {
            first_level: 10,
            last_level: 20,
            texture: None,
        };
        assert_eq!(last_level(Some(view)), 10);
    }

    /// `mip_filter_word2` shifts the filter bit to word2[27:26]. Negative
    /// control: a wrong bit value or a missing shift fails.
    #[test]
    fn mip_filter_word2_shifts() {
        assert_eq!(mip_filter_word2(PIPE_TEX_MIPFILTER_NEAREST), 1 << 26);
        assert_eq!(mip_filter_word2(PIPE_TEX_MIPFILTER_LINEAR), 2 << 26);
        assert_eq!(mip_filter_word2(PIPE_TEX_MIPFILTER_NONE), 0);
        assert_eq!(mip_filter_word2(99), 0);
    }

    /// `xy_filter_word2` packs MAG at bit 20 and MIN at bit 22. Negative
    /// control: a swapped bit position fails.
    #[test]
    fn xy_filter_word2_bits() {
        assert_eq!(
            xy_filter_word2(PIPE_TEX_FILTER_LINEAR, PIPE_TEX_FILTER_LINEAR),
            (1 << 20) | (1 << 22)
        );
        assert_eq!(
            xy_filter_word2(PIPE_TEX_FILTER_LINEAR, PIPE_TEX_FILTER_NEAREST),
            1 << 20
        );
        assert_eq!(
            xy_filter_word2(PIPE_TEX_FILTER_NEAREST, PIPE_TEX_FILTER_LINEAR),
            1 << 22
        );
        assert_eq!(
            xy_filter_word2(PIPE_TEX_FILTER_NEAREST, PIPE_TEX_FILTER_NEAREST),
            0
        );
        // Anisotropic and other values are not linear, so 0.
        assert_eq!(xy_filter_word2(3, 3), 0);
    }

    /// `pow2_pad` is 1 only when the resource has a mip chain. Negative control:
    /// an inverted condition fails.
    #[test]
    fn pow2_pad_mip_chain() {
        assert_eq!(pow2_pad(None), 0);
        let single = resource(0);
        assert_eq!(pow2_pad(Some(&single)), 0);
        let chained = resource(8);
        assert_eq!(pow2_pad(Some(&chained)), 1);
    }
}
