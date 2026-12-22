//! The LG110 surface and texture CPU-path helpers.
//!
//! This module ports the five `lg1xx_surface.h` helpers block for block:
//! `lg1xx_resource_level_offset`, `lg1xx_resource_level_layer_stride`,
//! `lg1xx_mip_generate_layer`, `lg1xx_clear_zs_region_strided` and
//! `lg1xx_clear_zs_region`. C: `lg1xx_surface.h:34`, `:62`, `:76`, `:125` and
//! `:285`. They are the CPU path behind resource mip layout, the 2x2 box mipmap
//! downscale and the depth/stencil region clear. In `lg1xx_context.c` the first
//! four serve `lg1xx_clear_depth_stencil`, `lg1xx_generate_mipmap`, the CPU
//! copies, blits, uploads and maps, and the texture descriptor functions.
//!
//! # Mirror design
//!
//! The C helpers read a `pipe_resource` and a `pipe_format` and call the Mesa
//! `util_format_*`, `util_pack*_z*` and `u_minify` families. `lg1xx-hw` is
//! `no_std` with `forbid(unsafe_code)` and depends only on the workspace parse
//! crate `lg1xx-knobs`, so it cannot link the C util library.
//! Every util function the helpers reach is re-implemented
//! here over a subset mirror. The mip layout and clear helpers take a
//! [`ResourceLayout`], whose block values Mesa fills for any format through
//! `lg1xx-capi`. The driver's mip downscale takes its texel conversion from Mesa
//! too. Two mirrors carry the rest of the data:
//!
//! - [`PipeResource`], a subset of the gallium `pipe_resource` reduced to the
//!   fields the texture functions and [`ResourceLayout`] need: `width0`,
//!   `height0`, `depth0`, `target`, `array_size`, `format` and `last_level`. C:
//!   `pipe/p_state.h:569` `struct pipe_resource`. The field types follow the C:
//!   `width0`/`height0` are `uint32_t` (`u32`), `depth0`/`array_size` are
//!   `uint16_t` (`u16`), `format`/`target` are bitfields (`format:16`,
//!   `target:8`) carried here as `u32` enum values, and `last_level` is the
//!   `uint8_t` the texture functions read. It never crosses the C ABI, and
//!   [`PipeResource::layout`] turns it into a [`ResourceLayout`].
//! - A format description mirror, `FormatDesc`, reduced to the fields the
//!   helpers and their format conversions read: `block.width`, `block.height`,
//!   `block.bits`, `colorspace`, `swizzle[0..3]` and the per-channel `type`,
//!   `size` and `shift`. C: `util/format/u_format.h:154` `struct
//!   util_format_description`. The C bitfields `type:5`, `size:9` and `shift:16`
//!   are carried as plain fields. The mirrored channels are whole bytes, so there
//!   is no bit packing. The C `normalized` and `pure_integer` channel flags
//!   are not read by any helper and are omitted, as are the description's
//!   `layout`, `nr_channels`, `is_array`, `block.depth` and the function pointers
//!   of `util_format_pack_description` and `util_format_unpack_description`.
//!
//! # Scope of the format mirror
//!
//! The C `util_format_description` indexes a 480-entry table for every valid
//! format. C: `util/format/u_format_table.c:54129`. This mirror covers the
//! union of the texture format spec table (C: `lg1xx_texture.c:43`, 20 formats)
//! and the depth/stencil clear whitelist (C: `lg1xx_surface.h:140`, 9 formats),
//! 26 distinct formats. The C driver accepts more: `lg1xx_is_format_supported`
//! (C: `lg1xx_screen.c:332`) allows a sampler view of any format.
//! A format outside this set is approximated with the C's NULL-description
//! defaults (block size 1, block 1x1). The C util family applies those defaults
//! only when its description is NULL (C: `util/format/u_format.h:901`
//! `util_format_get_blocksizebits`), but the C `util_format_description` returns
//! a real description for every in-range format, so the two can differ there and
//! a caller must not pass a format outside this set. The general 480-format
//! table is out of scope. The resource of the mip layout and clear helpers has no
//! such limit, because a [`ResourceLayout`] carries the block values instead of a
//! format.
//!
//! The driver's mip downscale, [`mip_generate_layer_in_map`], gets its texel
//! conversion from Mesa through `lg1xx-capi`, so it takes any one-pixel block. The
//! slice version [`mip_generate_layer`] uses `util_format_read_4ub` and
//! `util_format_write_4ub`, re-implemented here as a generic
//! channel-driven unpack and pack over `FormatDesc`, reproducing the emitted
//! per-format functions of `u_format_table.c` for the mirrored set. Every
//! mirrored format is a PLAIN 1x1 block, so the compressed block-rect path of
//! `util_format_unpack_rgba_8unorm_rect` (C: `util/format/u_format.c:436`) is
//! never reached and is out of scope. The conversions they need
//! (`float_to_ubyte`, `ubyte_to_float`, the half-float pair, the signed and
//! unsigned normalized rescales and the sRGB tables) are ported from
//! `util/u_math.h`, `util/format/format_utils.h` and `util/format_srgb.h`.

use core::cmp::Ordering;

/// A `pipe_format` value. C: the generated `util/format/u_format_gen.h:40`
/// `enum pipe_format`, implicit from `PIPE_FORMAT_NONE = 0`. The values below
/// are the mirrored format set.
///
/// The texture format spec table. C: `lg1xx_texture.c:43`.
pub const PIPE_FORMAT_R32_FLOAT: u32 = 21;
pub const PIPE_FORMAT_R32G32_FLOAT: u32 = 22;
pub const PIPE_FORMAT_R32G32B32_FLOAT: u32 = 23;
pub const PIPE_FORMAT_R32G32B32A32_FLOAT: u32 = 24;
pub const PIPE_FORMAT_R16_FLOAT: u32 = 53;
pub const PIPE_FORMAT_R16G16_FLOAT: u32 = 54;
pub const PIPE_FORMAT_R16G16B16A16_FLOAT: u32 = 56;
pub const PIPE_FORMAT_R8_UNORM: u32 = 81;
pub const PIPE_FORMAT_R8G8_UNORM: u32 = 82;
pub const PIPE_FORMAT_R8G8B8_UNORM: u32 = 83;
pub const PIPE_FORMAT_R8G8B8A8_UNORM: u32 = 84;
pub const PIPE_FORMAT_R8G8B8A8_SNORM: u32 = 88;
pub const PIPE_FORMAT_B8G8R8A8_UNORM: u32 = 105;
pub const PIPE_FORMAT_B8G8R8X8_UNORM: u32 = 282;
pub const PIPE_FORMAT_R8G8B8X8_UNORM: u32 = 293;
pub const PIPE_FORMAT_R8G8B8A8_SRGB: u32 = 346;
pub const PIPE_FORMAT_B8G8R8A8_SRGB: u32 = 349;
/// The depth/stencil formats, overlapping the texture set at `Z16_UNORM`,
/// `S8_UINT_Z24_UNORM` and `Z32_FLOAT`. C: `lg1xx_surface.h:140`.
pub const PIPE_FORMAT_S8_UINT: u32 = 268;
pub const PIPE_FORMAT_Z16_UNORM: u32 = 269;
pub const PIPE_FORMAT_Z32_UNORM: u32 = 271;
pub const PIPE_FORMAT_Z32_FLOAT: u32 = 272;
pub const PIPE_FORMAT_Z24_UNORM_S8_UINT: u32 = 273;
pub const PIPE_FORMAT_S8_UINT_Z24_UNORM: u32 = 274;
pub const PIPE_FORMAT_Z24X8_UNORM: u32 = 277;
pub const PIPE_FORMAT_X8Z24_UNORM: u32 = 278;
pub const PIPE_FORMAT_Z32_FLOAT_S8X24_UINT: u32 = 280;

/// A `pipe_texture_target` value. C: `pipe/p_defines.h:104`
/// `enum pipe_texture_target`. The level-offset helper branches on cube and 3D.
const PIPE_TEXTURE_3D: u32 = 3;
const PIPE_TEXTURE_CUBE: u32 = 4;

/// A `pipe_clear` flag. C: `pipe/p_defines.h:166` `PIPE_CLEAR_DEPTH`, `:167`
/// `PIPE_CLEAR_STENCIL`, `:182` `PIPE_CLEAR_DEPTHSTENCIL`.
const PIPE_CLEAR_DEPTH: u32 = 1;
const PIPE_CLEAR_STENCIL: u32 = 2;
const PIPE_CLEAR_DEPTHSTENCIL: u32 = 3;

/// A `pipe_swizzle` value, the `swizzle` field of a format description. C:
/// `util/format/u_formats.h:42` `enum pipe_swizzle`, `X = 0` through `NONE = 6`. The
/// depth/stencil predicates test `swizzle[0]` and `swizzle[1]` against `NONE`.
const SWIZZLE_X: u8 = 0;
const SWIZZLE_Y: u8 = 1;
const SWIZZLE_Z: u8 = 2;
const SWIZZLE_W: u8 = 3;
const SWIZZLE_ZERO: u8 = 4;
const SWIZZLE_ONE: u8 = 5;
const SWIZZLE_NONE: u8 = 6;

/// Mirror of the gallium `pipe_resource` subset, reduced to the fields the
/// texture functions and [`ResourceLayout`] need. C: `pipe/p_state.h:569`
/// `struct pipe_resource`. The field types follow the C: `width0`/`height0`
/// `uint32_t`, `depth0`/`array_size` `uint16_t`, and the `format:16` and
/// `target:8` bitfields carried as `u32` enum values. The helpers widen
/// `depth0` and `array_size` to `u32` exactly as the C assigns them to
/// `unsigned`. `last_level` is the `uint8_t` the texture functions read.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PipeResource {
    /// `uint32_t width0`. C: `pipe/p_state.h:574`.
    pub width0: u32,
    /// `uint32_t height0`. C: `pipe/p_state.h:575`.
    pub height0: u32,
    /// `uint16_t depth0`. C: `pipe/p_state.h:576`.
    pub depth0: u16,
    /// `uint16_t array_size`. C: `pipe/p_state.h:577`.
    pub array_size: u16,
    /// The `enum pipe_format format:16` bitfield, carried as a `u32` value.
    /// C: `pipe/p_state.h:579`.
    pub format: u32,
    /// The `enum pipe_texture_target target:8` bitfield, carried as a `u32`
    /// value. C: `pipe/p_state.h:580`.
    pub target: u32,
    /// `uint8_t last_level`. C: `pipe/p_state.h:581`. The texture functions read
    /// it, [`ResourceLayout`] leaves it out.
    pub last_level: u8,
}

impl PipeResource {
    /// Builds the surface helper input from the mirrored format table.
    #[must_use]
    pub fn layout(&self) -> ResourceLayout {
        ResourceLayout {
            width0: self.width0,
            height0: self.height0,
            depth0: self.depth0,
            array_size: self.array_size,
            target: self.target,
            block_width: get_blockwidth(self.format),
            block_height: get_blockheight(self.format),
            block_size: get_blocksize(self.format),
        }
    }
}

/// The resource input of the mip layout and clear helpers: the `struct
/// pipe_resource` size fields and the block values of its format. The C mirror is
/// `struct lg1xx_rs_resource_layout` (`lg1xx_rs.h`).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ResourceLayout {
    /// `uint32_t width0`. C: `pipe/p_state.h:574`.
    pub width0: u32,
    /// `uint32_t height0`. C: `pipe/p_state.h:575`.
    pub height0: u32,
    /// `uint16_t depth0`. C: `pipe/p_state.h:576`.
    pub depth0: u16,
    /// `uint16_t array_size`. C: `pipe/p_state.h:577`.
    pub array_size: u16,
    /// The `enum pipe_texture_target` value. C: `pipe/p_state.h:580`.
    pub target: u32,
    /// The block width in texels. C: `util_format_get_blockwidth`.
    pub block_width: u32,
    /// The block height in texels. C: `util_format_get_blockheight`.
    pub block_height: u32,
    /// The block size in bytes. C: `util_format_get_blocksize`.
    pub block_size: u32,
}

/// A `util_format_type` value, one channel's data type. C:
/// `util/format/u_format.h:117` `enum util_format_type`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ChannelType {
    Void,
    Unsigned,
    Signed,
    #[expect(
        dead_code,
        reason = "the FIXED variant mirrors the C util_format_type enum, no mirrored format uses it"
    )]
    Fixed,
    Float,
}

/// A `util_format_colorspace` value. C: `util/format/u_format.h:126`
/// `enum util_format_colorspace`. Only the sRGB and ZS colorspaces the mirrored
/// format set uses are represented. The RGB default covers the rest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Colorspace {
    Rgb,
    Srgb,
    Zs,
}

/// Mirror of `struct util_format_channel_description`, one channel of a format
/// description. C: `util/format/u_format.h:134`. Only the `type`, `size` and
/// `shift` fields are read by the helpers' conversions. `normalized` and
/// `pure_integer` are omitted (see the module doc).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Channel {
    pub(crate) ty: ChannelType,
    pub(crate) size: u32,
    pub(crate) shift: u32,
}

/// Mirror of `struct util_format_description`, reduced to the fields the
/// surface helpers read. C: `util/format/u_format.h:154`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct FormatDesc {
    pub(crate) block_width: u32,
    pub(crate) block_height: u32,
    pub(crate) block_bits: u32,
    pub(crate) colorspace: Colorspace,
    pub(crate) swizzle: [u8; 4],
    pub(crate) channel: [Channel; 4],
}

/// Build a [`Channel`]. A convenience for the description table below.
const fn ch(ty: ChannelType, size: u32, shift: u32) -> Channel {
    Channel { ty, size, shift }
}

/// The empty channel, filling the unused slots of a description whose format
/// has fewer than four channels.
const CH_VOID: Channel = ch(ChannelType::Void, 0, 0);

/// Mirror of the `util_format_descriptions[]` entries for the mirrored format
/// set. C: `util/format/u_format_table.c`. The little-endian swizzle and channel
/// values are the `#else` arm of each entry's `#if UTIL_ARCH_BIG_ENDIAN`, and
/// the host is little-endian. Each entry cites its format constant.
static DESC_R32_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [ch(ChannelType::Float, 32, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_R32G32_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 64,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Float, 32, 0),
        ch(ChannelType::Float, 32, 32),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_R32G32B32_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 96,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Float, 32, 0),
        ch(ChannelType::Float, 32, 32),
        ch(ChannelType::Float, 32, 64),
        CH_VOID,
    ],
};
static DESC_R32G32B32A32_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 128,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
    channel: [
        ch(ChannelType::Float, 32, 0),
        ch(ChannelType::Float, 32, 32),
        ch(ChannelType::Float, 32, 64),
        ch(ChannelType::Float, 32, 96),
    ],
};
static DESC_R16_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 16,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [ch(ChannelType::Float, 16, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_R16G16_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Float, 16, 0),
        ch(ChannelType::Float, 16, 16),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_R16G16B16A16_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 64,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
    channel: [
        ch(ChannelType::Float, 16, 0),
        ch(ChannelType::Float, 16, 16),
        ch(ChannelType::Float, 16, 32),
        ch(ChannelType::Float, 16, 48),
    ],
};
static DESC_R8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 8,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [ch(ChannelType::Unsigned, 8, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_R8G8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 16,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_R8G8B8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 24,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        CH_VOID,
    ],
};
static DESC_R8G8B8A8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Unsigned, 8, 24),
    ],
};
static DESC_R8G8B8A8_SNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
    channel: [
        ch(ChannelType::Signed, 8, 0),
        ch(ChannelType::Signed, 8, 8),
        ch(ChannelType::Signed, 8, 16),
        ch(ChannelType::Signed, 8, 24),
    ],
};
static DESC_B8G8R8A8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_W],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Unsigned, 8, 24),
    ],
};
static DESC_B8G8R8X8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Void, 8, 24),
    ],
};
static DESC_R8G8B8X8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Rgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Void, 8, 24),
    ],
};
static DESC_R8G8B8A8_SRGB: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Srgb,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Unsigned, 8, 24),
    ],
};
static DESC_B8G8R8A8_SRGB: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Srgb,
    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_W],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 8, 8),
        ch(ChannelType::Unsigned, 8, 16),
        ch(ChannelType::Unsigned, 8, 24),
    ],
};
static DESC_S8_UINT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 8,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_NONE, SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [ch(ChannelType::Unsigned, 8, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_Z16_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 16,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [ch(ChannelType::Unsigned, 16, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_Z32_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [ch(ChannelType::Unsigned, 32, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_Z32_FLOAT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [ch(ChannelType::Float, 32, 0), CH_VOID, CH_VOID, CH_VOID],
};
static DESC_Z24_UNORM_S8_UINT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [
        ch(ChannelType::Unsigned, 24, 0),
        ch(ChannelType::Unsigned, 8, 24),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_S8_UINT_Z24_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_Y, SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [
        ch(ChannelType::Unsigned, 8, 0),
        ch(ChannelType::Unsigned, 24, 8),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_Z24X8_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [
        ch(ChannelType::Unsigned, 24, 0),
        ch(ChannelType::Void, 8, 24),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_X8Z24_UNORM: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 32,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [
        ch(ChannelType::Void, 8, 0),
        ch(ChannelType::Unsigned, 24, 8),
        CH_VOID,
        CH_VOID,
    ],
};
static DESC_Z32_FLOAT_S8X24_UINT: FormatDesc = FormatDesc {
    block_width: 1,
    block_height: 1,
    block_bits: 64,
    colorspace: Colorspace::Zs,
    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE],
    channel: [
        ch(ChannelType::Float, 32, 0),
        ch(ChannelType::Unsigned, 8, 32),
        ch(ChannelType::Void, 24, 40),
        CH_VOID,
    ],
};

/// The mirror of `util_format_description`. C: `util/format/u_format_table.c:54129`
/// `util_format_description`, which asserts the format is in range and returns
/// `&util_format_descriptions[format]`. This returns the mirrored description
/// for the mirrored format set and `None` otherwise, the C no-description case
/// the util family guards with `if (!desc)`.
#[must_use]
pub(crate) fn description(format: u32) -> Option<&'static FormatDesc> {
    let desc = match format {
        PIPE_FORMAT_R32_FLOAT => &DESC_R32_FLOAT,
        PIPE_FORMAT_R32G32_FLOAT => &DESC_R32G32_FLOAT,
        PIPE_FORMAT_R32G32B32_FLOAT => &DESC_R32G32B32_FLOAT,
        PIPE_FORMAT_R32G32B32A32_FLOAT => &DESC_R32G32B32A32_FLOAT,
        PIPE_FORMAT_R16_FLOAT => &DESC_R16_FLOAT,
        PIPE_FORMAT_R16G16_FLOAT => &DESC_R16G16_FLOAT,
        PIPE_FORMAT_R16G16B16A16_FLOAT => &DESC_R16G16B16A16_FLOAT,
        PIPE_FORMAT_R8_UNORM => &DESC_R8_UNORM,
        PIPE_FORMAT_R8G8_UNORM => &DESC_R8G8_UNORM,
        PIPE_FORMAT_R8G8B8_UNORM => &DESC_R8G8B8_UNORM,
        PIPE_FORMAT_R8G8B8A8_UNORM => &DESC_R8G8B8A8_UNORM,
        PIPE_FORMAT_R8G8B8A8_SNORM => &DESC_R8G8B8A8_SNORM,
        PIPE_FORMAT_B8G8R8A8_UNORM => &DESC_B8G8R8A8_UNORM,
        PIPE_FORMAT_B8G8R8X8_UNORM => &DESC_B8G8R8X8_UNORM,
        PIPE_FORMAT_R8G8B8X8_UNORM => &DESC_R8G8B8X8_UNORM,
        PIPE_FORMAT_R8G8B8A8_SRGB => &DESC_R8G8B8A8_SRGB,
        PIPE_FORMAT_B8G8R8A8_SRGB => &DESC_B8G8R8A8_SRGB,
        PIPE_FORMAT_S8_UINT => &DESC_S8_UINT,
        PIPE_FORMAT_Z16_UNORM => &DESC_Z16_UNORM,
        PIPE_FORMAT_Z32_UNORM => &DESC_Z32_UNORM,
        PIPE_FORMAT_Z32_FLOAT => &DESC_Z32_FLOAT,
        PIPE_FORMAT_Z24_UNORM_S8_UINT => &DESC_Z24_UNORM_S8_UINT,
        PIPE_FORMAT_S8_UINT_Z24_UNORM => &DESC_S8_UINT_Z24_UNORM,
        PIPE_FORMAT_Z24X8_UNORM => &DESC_Z24X8_UNORM,
        PIPE_FORMAT_X8Z24_UNORM => &DESC_X8Z24_UNORM,
        PIPE_FORMAT_Z32_FLOAT_S8X24_UINT => &DESC_Z32_FLOAT_S8X24_UINT,
        _ => return None,
    };
    Some(desc)
}

// --------------------------------------------------------------------------
// util_format block-size family
// --------------------------------------------------------------------------

/// C: `util/format/u_format.h:901` `util_format_get_blocksizebits`, the C
/// returns `desc->block.bits` or 0 when the description is NULL.
#[must_use]
pub(crate) fn get_blocksizebits(format: u32) -> u32 {
    match description(format) {
        Some(desc) => desc.block_bits,
        None => 0,
    }
}

/// C: `util/format/u_format.h:917` `util_format_get_blocksize`, `bits / 8`
/// defaulting to 1 when the bits are 0.
#[must_use]
pub(crate) fn get_blocksize(format: u32) -> u32 {
    // The C computes `bytes = bits / 8` and then asserts `bits % 8 == 0` (C:
    // `util/format/u_format.h:920`, `:922`). The port checks it before the
    // divide. Every mirrored block_bits is a multiple of 8, and a NULL
    // description gives 0, so the check never fires.
    debug_assert_eq!(get_blocksizebits(format) % 8, 0);
    let bytes = get_blocksizebits(format) / 8;
    if bytes == 0 { 1 } else { bytes }
}

/// C: `util/format/u_format.h:932` `util_format_get_blockwidth`, `desc->block.width`
/// or 1 when the description is NULL.
#[must_use]
pub(crate) fn get_blockwidth(format: u32) -> u32 {
    match description(format) {
        Some(desc) => desc.block_width,
        None => 1,
    }
}

/// C: `util/format/u_format.h:945` `util_format_get_blockheight`, `desc->block.height`
/// or 1 when the description is NULL.
#[must_use]
pub(crate) fn get_blockheight(format: u32) -> u32 {
    match description(format) {
        Some(desc) => desc.block_height,
        None => 1,
    }
}

/// C: `util/format/u_format.h:971` `util_format_get_nblocksx`, the ceiling
/// division of `x` by the block width. A width of 0 counts as 1.
#[must_use]
pub(crate) fn get_nblocksx(block_width: u32, x: u32) -> u32 {
    let block = block_width.max(1);
    x.wrapping_add(block - 1) / block
}

/// C: `util/format/u_format.h:979` `util_format_get_nblocksy`, the ceiling
/// division of `y` by the block height. A height of 0 counts as 1.
#[must_use]
pub(crate) fn get_nblocksy(block_height: u32, y: u32) -> u32 {
    let block = block_height.max(1);
    y.wrapping_add(block - 1) / block
}

/// C: `util/format/u_format.h:1005` `util_format_get_stride`, `nblocksx *
/// blocksize`, returned as `unsigned`.
#[must_use]
pub(crate) fn get_stride(block_width: u32, block_size: u32, width: u32) -> u32 {
    get_nblocksx(block_width, width).wrapping_mul(block_size)
}

/// C: `util/format/u_format.h:1012` `util_format_get_2d_size`, `nblocksy *
/// stride`, returned as `uint64_t`.
#[must_use]
pub(crate) fn get_2d_size(block_height: u32, stride: u32, height: u32) -> u64 {
    u64::from(get_nblocksy(block_height, height)) * u64::from(stride)
}

/// C: `util/format/u_format.h:615` `util_format_has_depth`, the ZS colorspace
/// with a non-NONE `swizzle[0]`.
#[must_use]
pub(crate) fn has_depth(desc: &FormatDesc) -> bool {
    desc.colorspace == Colorspace::Zs && desc.swizzle[0] != SWIZZLE_NONE
}

/// C: `util/format/u_format.h:622` `util_format_has_stencil`, the ZS colorspace
/// with a non-NONE `swizzle[1]`.
#[must_use]
pub(crate) fn has_stencil(desc: &FormatDesc) -> bool {
    desc.colorspace == Colorspace::Zs && desc.swizzle[1] != SWIZZLE_NONE
}

/// C: `util/format/u_format.h:643` `util_format_is_depth_and_stencil`, both
/// `has_depth` and `has_stencil`, false when the description is NULL.
#[must_use]
pub(crate) fn is_depth_and_stencil(format: u32) -> bool {
    match description(format) {
        Some(desc) => has_depth(desc) && has_stencil(desc),
        None => false,
    }
}

/// C: `util/u_math.h:765` `u_minify`, `MAX2(1, value >> levels)`, returned as
/// `unsigned`.
#[must_use]
pub(crate) fn u_minify(value: u32, levels: u32) -> u32 {
    // INFALLIBLE: the C shifts an unsigned by `levels`. Clamping the shift to
    // 31 matches the C logical shift for every level the driver uses (below 32),
    // and keeps the result deterministic for larger levels, where the C is
    // undefined and Rust would panic in a debug build or mask the shift mod the
    // width in release.
    let shifted = value >> levels.min(31);
    shifted.max(1)
}

// --------------------------------------------------------------------------
// util_pack_z family
// --------------------------------------------------------------------------

/// C: `math.h` `lrint`, round to nearest with ties to even under the default
/// hardware rounding mode, the rounding `util_pack_z` applies to the fixed-point
/// depth. `no_std` on stable has no float rounding method, so this uses the
/// 2^52 magic-number trick: adding 2^52 lands the sum on the integer grid, where
/// the IEEE addition itself rounds to nearest with ties to even, and subtracting
/// 2^52 yields the rounded integer.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "no stable float to int conversion, the magic trick yields a non-negative integer below 2^52 so the as cast is exact"
)]
fn lrint_ties_even(x: f64) -> i64 {
    const MAGIC: f64 = 4_503_599_627_370_496.0; // 2^52
    let rounded = (x + MAGIC) - MAGIC;
    // INFALLIBLE: the driver's depth products are below 2^52, so the magic
    // addition lands on the integer grid and the value is a non-negative integer
    // below 2^52, which the as cast represents exactly.
    rounded as i64
}

/// C: `util/u_pack_color.h:551` `util_pack_z`. The `Z32_FLOAT` case bit-casts
/// `(float)z`. The fixed-point cases clamp at the ends and round the interior
/// with `lrint` or `llrint`, both of which round to nearest with ties to even.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "f64 to f32 has no From impl, the as cast is the C (float)z rounding and may exceed the f32 range"
)]
pub(crate) fn pack_z(format: u32, z: f64) -> u32 {
    if format == PIPE_FORMAT_Z32_FLOAT {
        let f = z as f32;
        return f.to_bits();
    }

    if z <= 0.0 {
        return 0;
    }

    match format {
        PIPE_FORMAT_Z16_UNORM => {
            if z >= 1.0 {
                0xffff
            } else {
                // INFALLIBLE: z * 0xffff for z in (0, 1) is below 2^16.
                u32::try_from(lrint_ties_even(z * f64::from(0xffff))).unwrap_or(u32::MAX)
            }
        }
        PIPE_FORMAT_Z32_UNORM => {
            if z >= 1.0 {
                0xffff_ffff
            } else {
                // INFALLIBLE: z * 0xffffffff for z in (0, 1) is below 2^32.
                u32::try_from(lrint_ties_even(z * f64::from(0xffff_ffff_u32))).unwrap_or(u32::MAX)
            }
        }
        PIPE_FORMAT_Z24_UNORM_S8_UINT | PIPE_FORMAT_Z24X8_UNORM => {
            if z >= 1.0 {
                0x00ff_ffff
            } else {
                // INFALLIBLE: z * 0xffffff for z in (0, 1) is below 2^24.
                u32::try_from(lrint_ties_even(z * f64::from(0x00ff_ffff))).unwrap_or(u32::MAX)
            }
        }
        PIPE_FORMAT_S8_UINT_Z24_UNORM | PIPE_FORMAT_X8Z24_UNORM => {
            if z >= 1.0 {
                0xffff_ff00
            } else {
                // INFALLIBLE: the lrint result is below 2^24, the shift by 8 keeps
                // it below 2^32.
                u32::try_from(lrint_ties_even(z * f64::from(0x00ff_ffff)))
                    .unwrap_or(u32::MAX)
                    .wrapping_shl(8)
            }
        }
        // C: PIPE_FORMAT_S8_UINT returns 0, its stencil is OR'd in
        // util_pack_z_stencil, and the default arm asserts then returns 0, so
        // both return 0 here and the wildcard is the unreachable default.
        _ => 0,
    }
}

/// C: `util/u_pack_color.h:596` `util_pack64_z`. The `Z32_FLOAT_S8X24_UINT` case
/// bit-casts `(float)z` and zero-extends the `uint32_t` to `uint64_t`. Every
/// other format falls through to `util_pack_z`.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "f64 to f32 has no From impl, the as cast is the C (float)z rounding and may exceed the f32 range"
)]
pub(crate) fn pack64_z(format: u32, z: f64) -> u64 {
    if z == 0.0 {
        return 0;
    }
    if format == PIPE_FORMAT_Z32_FLOAT_S8X24_UINT {
        let f = z as f32;
        return u64::from(f.to_bits());
    }
    u64::from(pack_z(format, z))
}

/// C: `util/u_pack_color.h:618` `util_pack_z_stencil`, `util_pack_z` plus the
/// stencil OR for the three formats that carry one.
#[must_use]
pub(crate) fn pack_z_stencil(format: u32, z: f64, s: u8) -> u32 {
    let mut packed = pack_z(format, z);
    match format {
        PIPE_FORMAT_Z24_UNORM_S8_UINT => packed |= u32::from(s) << 24,
        PIPE_FORMAT_S8_UINT_Z24_UNORM | PIPE_FORMAT_S8_UINT => packed |= u32::from(s),
        _ => {}
    }
    packed
}

/// C: `util/u_pack_color.h:641` `util_pack64_z_stencil`. The
/// `Z32_FLOAT_S8X24_UINT` case is little-endian, `pack64_z` then the stencil in
/// the high 32 bits. Every other format falls through to `util_pack_z_stencil`.
#[must_use]
pub(crate) fn pack64_z_stencil(format: u32, z: f64, s: u8) -> u64 {
    if format == PIPE_FORMAT_Z32_FLOAT_S8X24_UINT {
        let packed = pack64_z(format, z);
        return packed | (u64::from(s) << 32);
    }
    u64::from(pack_z_stencil(format, z, s))
}

// --------------------------------------------------------------------------
// channel conversions
// --------------------------------------------------------------------------

/// C: `util/u_math.h:388` `float_to_ubyte`, clamping at 0 and 1 and using the
/// 32768 magic add so the low byte of the reinterpreted integer is the scaled
/// value. The C guards with `!(f > 0.0)`, which is true for `f <= 0` and NaN.
#[must_use]
pub(crate) fn float_to_ubyte(f: f32) -> u8 {
    if f <= 0.0 || f.is_nan() {
        return 0;
    }
    if f >= 1.0 {
        return 255;
    }
    let g = f * (255.0f32 / 256.0f32) + 32768.0f32;
    // INFALLIBLE: the low byte of the bit pattern is below 256.
    u8::try_from(g.to_bits() & 0xff).unwrap_or(0)
}

/// C: `util/u_math.h:378` `ubyte_to_float`, `(float)ub * (1.0f/255.0f)`.
#[must_use]
pub(crate) fn ubyte_to_float(ub: u8) -> f32 {
    f32::from(ub) * (1.0f32 / 255.0f32)
}

/// C: `util/half_float.c:147` `_mesa_half_to_float_slow`, the IEEE half to
/// float conversion. The result is exact: a half always fits a float. Denormals
/// are normalised by shifting the mantissa so its top bit reaches bit 10, which
/// fixes the float exponent at `113 - shift`.
#[must_use]
pub(crate) fn half_to_float(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = (u32::from(h) >> 10) & 0x1f;
    let mant = u32::from(h) & 0x3ff;
    if exp == 0x1f {
        return f32::from_bits(sign | 0x7f80_0000 | (mant << 13));
    }
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Denormal: normalise the mantissa into [0x400, 0x7ff].
        let mut m = mant;
        let mut shift = 0u32;
        while (m & 0x400) == 0 {
            m <<= 1;
            shift += 1;
        }
        let f_mant = m & 0x3ff;
        // INFALLIBLE: a 10-bit denormal mantissa needs at most 10 shifts, so
        // 113 - shift stays in [103, 112].
        let f_exp = 113 - shift;
        return f32::from_bits(sign | (f_exp << 23) | (f_mant << 13));
    }
    let f_exp = exp + (127 - 15);
    f32::from_bits(sign | (f_exp << 23) | (mant << 13))
}

/// C: `util/softfloat.c:1424` `_mesa_float_to_half_rtz_slow`, the float to
/// half conversion rounding toward zero. The mantissa is truncated, never
/// rounded up. A value past the half range saturates to the max normal half
/// 0x7bff. A float denormal underflows to zero because every float denormal is
/// below the smallest half denormal.
#[must_use]
pub(crate) fn float_to_half_rtz(f: f32) -> u16 {
    let bits = f.to_bits();
    let sign = bits & 0x8000_0000;
    let exp = (bits >> 23) & 0xff;
    let mant = bits & 0x007f_ffff;
    // INFALLIBLE: the sign bit sits at bit 31, so shifting by 16 leaves 0 or
    // 0x8000, which fits a u16.
    let s16 = u16::try_from(sign >> 16).unwrap_or(0);

    if exp == 0xff {
        if mant == 0 {
            return s16 | 0x7c00;
        }
        let m = mant >> 13;
        let m = if m == 0 { 1 } else { m };
        // INFALLIBLE: mant >> 13 is below 2^10.
        return s16 | 0x7c00 | u16::try_from(m).unwrap_or(0);
    }

    if exp == 0 && mant == 0 {
        return s16;
    }

    // INFALLIBLE: exp is below 0xff here, so it fits an i32.
    let e = i32::try_from(exp).unwrap_or(0) - 127;
    if e >= 16 {
        // C: `_mesa_roundtozero_f16` overflows to `(s << 15) + (0x1f << 10) + 0 - 1`,
        // the max normal half 0x7bff, not infinity. RTZ truncates toward zero and
        // saturates at the largest finite half.
        return s16 | 0x7bff;
    }
    if e >= -14 {
        // INFALLIBLE: mant >> 13 is below 2^10 and e + 15 is in [1, 30].
        let m = u16::try_from(mant >> 13).unwrap_or(0);
        let half_exp = u16::try_from(e + 15).unwrap_or(0);
        return s16 | (half_exp << 10) | m;
    }
    // Denormal or zero half: shift the significand (implicit bit at 2^23) right,
    // which truncates toward zero. A shift past the significand width yields
    // zero, the underflow case.
    let significand = 0x0080_0000u32 | mant;
    let shift = u32::try_from(-e - 1).unwrap_or(32);
    let m = if shift >= 32 {
        0u32
    } else {
        significand >> shift
    };
    // INFALLIBLE: the shifted significand is below 2^10 for e in [-127, -15].
    s16 | u16::try_from(m).unwrap_or(0)
}

/// C: `util/macros.h:443` `u_uintN_max`, `(1 << n) - 1`.
#[must_use]
const fn uint_n_max(n: u32) -> u64 {
    (1u64 << n) - 1
}

/// C: `util/format/format_utils.h` `EXTEND_NORMALIZED_INT`, the linear extend
/// of an integer from `src_bits` to `dst_bits`.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the C casts u_uintN_max to unsigned and divides; for the mirrored channel widths the u64 ratio fits a u32"
)]
const fn extend_normalized_int(x: u32, src_bits: u32, dst_bits: u32) -> u32 {
    let scale = (uint_n_max(dst_bits) / uint_n_max(src_bits)) as u32;
    let rem = dst_bits % src_bits;
    let extra = if rem != 0 { x >> (src_bits - rem) } else { 0 };
    x.wrapping_mul(scale).wrapping_add(extra)
}

/// C: `util/format/format_utils.h` `_mesa_unorm_to_unorm`, the normalized
/// unsigned rescale. Wider to narrower rounds with the `src_half` bias, narrower
/// to wider extends linearly.
#[must_use]
pub(crate) fn unorm_to_unorm(x: u32, src_bits: u32, dst_bits: u32) -> u32 {
    match src_bits.cmp(&dst_bits) {
        Ordering::Less => extend_normalized_int(x, src_bits, dst_bits),
        Ordering::Greater => {
            let src_half = (1u64 << (src_bits - 1)) - 1;
            let max_dst = uint_n_max(dst_bits);
            let max_src = uint_n_max(src_bits);
            let result = (u64::from(x) * max_dst + src_half) / max_src;
            // INFALLIBLE: the rescale of an in-range unsigned is at most `max_dst`,
            // which fits a u32.
            u32::try_from(result).unwrap_or(u32::MAX)
        }
        Ordering::Equal => x,
    }
}

/// C: `util/format/format_utils.h` `_mesa_snorm_to_unorm`, a negative signed
/// value clamps to 0, otherwise the unsigned rescale over `src_bits - 1`.
#[must_use]
pub(crate) fn snorm_to_unorm(x: i32, src_bits: u32, dst_bits: u32) -> u32 {
    if x < 0 {
        0
    } else {
        // INFALLIBLE: a non-negative i32 fits a u32.
        unorm_to_unorm(u32::try_from(x).unwrap_or(u32::MAX), src_bits - 1, dst_bits)
    }
}

/// C: `util/format/format_utils.h` `_mesa_unorm_to_snorm`, the unsigned rescale
/// over `dst_bits - 1`.
#[must_use]
pub(crate) fn unorm_to_snorm(x: u32, src_bits: u32, dst_bits: u32) -> i32 {
    let r = unorm_to_unorm(x, src_bits, dst_bits - 1);
    // INFALLIBLE: the rescale of an in-range unsigned fits an i32 for the
    // mirrored channel widths.
    i32::try_from(r).unwrap_or(i32::MAX)
}

/// The sRGB to linear 8-bit table. C: `util/format_srgb.h`
/// `util_format_srgb_to_linear_8unorm_table[256]`, generated by
/// `util/format_srgb.py` as `int(srgb_to_linear(i / 255.0) * 255.0 + 0.5)`.
static SRGB_TO_LINEAR_8UNORM: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3,
    4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 11, 11, 12,
    12, 12, 13, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 17, 18, 18, 19, 19, 20, 20, 21, 22, 22, 23,
    23, 24, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 30, 31, 32, 32, 33, 34, 35, 35, 36, 37, 37, 38,
    39, 40, 41, 41, 42, 43, 44, 45, 45, 46, 47, 48, 49, 50, 51, 51, 52, 53, 54, 55, 56, 57, 58, 59,
    60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 76, 77, 78, 79, 80, 81, 82, 84, 85,
    86, 87, 88, 90, 91, 92, 93, 95, 96, 97, 99, 100, 101, 103, 104, 105, 107, 108, 109, 111, 112,
    114, 115, 116, 118, 119, 121, 122, 124, 125, 127, 128, 130, 131, 133, 134, 136, 138, 139, 141,
    142, 144, 146, 147, 149, 151, 152, 154, 156, 157, 159, 161, 163, 164, 166, 168, 170, 171, 173,
    175, 177, 179, 181, 183, 184, 186, 188, 190, 192, 194, 196, 198, 200, 202, 204, 206, 208, 210,
    212, 214, 216, 218, 220, 222, 224, 226, 229, 231, 233, 235, 237, 239, 242, 244, 246, 248, 250,
    253, 255,
];

/// The linear to sRGB 8-bit table. C: `util/format_srgb.h`
/// `util_format_linear_to_srgb_8unorm_table[256]`, generated as
/// `int(linear_to_srgb(i / 255.0) * 255.0 + 0.5)`.
static LINEAR_TO_SRGB_8UNORM: [u8; 256] = [
    0, 13, 22, 28, 34, 38, 42, 46, 50, 53, 56, 59, 61, 64, 66, 69, 71, 73, 75, 77, 79, 81, 83, 85,
    86, 88, 90, 92, 93, 95, 96, 98, 99, 101, 102, 104, 105, 106, 108, 109, 110, 112, 113, 114, 115,
    117, 118, 119, 120, 121, 122, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136,
    137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148, 148, 149, 150, 151, 152, 153, 154,
    155, 155, 156, 157, 158, 159, 159, 160, 161, 162, 163, 163, 164, 165, 166, 167, 167, 168, 169,
    170, 170, 171, 172, 173, 173, 174, 175, 175, 176, 177, 178, 178, 179, 180, 180, 181, 182, 182,
    183, 184, 185, 185, 186, 187, 187, 188, 189, 189, 190, 190, 191, 192, 192, 193, 194, 194, 195,
    196, 196, 197, 197, 198, 199, 199, 200, 200, 201, 202, 202, 203, 203, 204, 205, 205, 206, 206,
    207, 208, 208, 209, 209, 210, 210, 211, 212, 212, 213, 213, 214, 214, 215, 215, 216, 216, 217,
    218, 218, 219, 219, 220, 220, 221, 221, 222, 222, 223, 223, 224, 224, 225, 226, 226, 227, 227,
    228, 228, 229, 229, 230, 230, 231, 231, 232, 232, 233, 233, 234, 234, 235, 235, 236, 236, 237,
    237, 238, 238, 238, 239, 239, 240, 240, 241, 241, 242, 242, 243, 243, 244, 244, 245, 245, 246,
    246, 246, 247, 247, 248, 248, 249, 249, 250, 250, 251, 251, 251, 252, 252, 253, 253, 254, 254,
    255, 255,
];

/// C: `util/format_srgb.h:160` `util_format_srgb_to_linear_8unorm`, the table
/// lookup.
#[must_use]
pub(crate) fn srgb_to_linear_8unorm(x: u8) -> u8 {
    SRGB_TO_LINEAR_8UNORM[usize::from(x)]
}

/// C: `util/format_srgb.h` `util_format_linear_to_srgb_8unorm`, the table
/// lookup.
#[must_use]
pub(crate) fn linear_to_srgb_8unorm(x: u8) -> u8 {
    LINEAR_TO_SRGB_8UNORM[usize::from(x)]
}

// --------------------------------------------------------------------------
// generic unpack and pack over the format description
// --------------------------------------------------------------------------

/// Read one channel of a pixel as the raw integer bits. The mirrored channels
/// are whole bytes at byte-aligned shifts, so the read is a byte slice
/// assembled little-endian, matching the C `memcpy` of the pixel and the
/// per-byte extraction of the emitted functions.
#[must_use]
fn read_channel_bits(px: &[u8], channel: &Channel) -> u32 {
    let start = usize::try_from(channel.shift / 8).unwrap_or(usize::MAX);
    let len = usize::try_from(channel.size / 8).unwrap_or(usize::MAX);
    // INFALLIBLE: the channel fits the pixel and the slice is at least the
    // pixel size, so the range is in bounds.
    let bytes = &px[start..start + len];
    let mut value = 0u32;
    for (i, b) in bytes.iter().enumerate() {
        value |= u32::from(*b) << (8 * u32::try_from(i).unwrap_or(0));
    }
    value
}

/// Read one float channel of a pixel, 16-bit as a half and 32-bit as a float.
#[must_use]
fn read_channel_float(px: &[u8], channel: &Channel) -> f32 {
    let start = usize::try_from(channel.shift / 8).unwrap_or(usize::MAX);
    if channel.size == 16 {
        half_to_float(u16::from_le_bytes([px[start], px[start + 1]]))
    } else {
        f32::from_le_bytes([px[start], px[start + 1], px[start + 2], px[start + 3]])
    }
}

/// Convert one source channel to an 8-bit unorm value, the unpack direction.
/// C: the emitted per-format `unpack_rgba_8unorm` functions of `u_format_table.c`,
/// which map unsigned channels through the unorm rescale, floats through
/// `float_to_ubyte` (halves through `_mesa_half_to_float` first) and signed
/// channels through `_mesa_snorm_to_unorm(MAX2(v, 0), size, 8)`.
#[must_use]
fn channel_to_u8(px: &[u8], channel: &Channel) -> u8 {
    match channel.ty {
        ChannelType::Unsigned => {
            let bits = read_channel_bits(px, channel);
            u8::try_from(unorm_to_unorm(bits, channel.size, 8)).unwrap_or(0)
        }
        ChannelType::Signed => {
            let bits = read_channel_bits(px, channel);
            // INFALLIBLE: an 8-bit signed channel sign-extends from its low byte.
            let raw = bits & 0xff;
            let signed = i32::try_from(raw).unwrap_or(0);
            let signed = if raw >= 128 { signed - 256 } else { signed };
            let clamped = signed.max(0);
            u8::try_from(snorm_to_unorm(clamped, channel.size, 8)).unwrap_or(0)
        }
        ChannelType::Float => {
            let f = read_channel_float(px, channel);
            float_to_ubyte(f)
        }
        ChannelType::Void | ChannelType::Fixed => 0,
    }
}

/// Convert one 8-bit unorm value to a source channel and return its bytes, the
/// pack direction. C: the emitted per-format `pack_rgba_8unorm` functions, which
/// map unsigned channels through the unorm rescale, floats through
/// `ubyte_to_float` (halves through `_mesa_float_to_float16_rtz` of
/// `v * (1.0f/0xff)`) and signed channels through `_mesa_unorm_to_snorm(v, 8,
/// size)`.
#[must_use]
fn u8_to_channel_bytes(value: u8, channel: &Channel) -> [u8; 4] {
    let mut out = [0u8; 4];
    let len = usize::try_from(channel.size / 8).unwrap_or(usize::MAX);
    match channel.ty {
        ChannelType::Unsigned => {
            let bits = unorm_to_unorm(u32::from(value), 8, channel.size);
            out[..len].copy_from_slice(&bits.to_le_bytes()[..len]);
        }
        ChannelType::Signed => {
            let s = unorm_to_snorm(u32::from(value), 8, channel.size);
            out[..len].copy_from_slice(&s.to_le_bytes()[..len]);
        }
        ChannelType::Float => {
            let f = ubyte_to_float(value);
            if channel.size == 16 {
                let h = float_to_half_rtz(f);
                out[..2].copy_from_slice(&h.to_le_bytes());
            } else {
                out[..4].copy_from_slice(&f.to_le_bytes());
            }
        }
        ChannelType::Void | ChannelType::Fixed => {}
    }
    out
}

/// The generic `unpack_rgba_8unorm` row, reproducing the emitted per-format
/// functions for the mirrored set. C: `util/format/u_format.c:436`
/// `util_format_unpack_rgba_8unorm_rect`, the non-rect arm which loops the
/// per-format `unpack_rgba_8unorm` row function. For an sRGB source the RGB
/// components go through `util_format_srgb_to_linear_8unorm` and the alpha
/// through unchanged, matching the emitted sRGB unpack.
fn unpack_rgba_8unorm_row(desc: &FormatDesc, dst: &mut [u8], src: &[u8], width: u32) {
    let pixel_bytes = usize::try_from(desc.block_bits / 8).unwrap_or(usize::MAX);
    for x in 0..usize::try_from(width).unwrap_or(usize::MAX) {
        // INFALLIBLE: the caller sizes src for `width` pixels of `pixel_bytes`.
        let px = &src[x * pixel_bytes..(x + 1) * pixel_bytes];
        let base = x * 4;
        for c in 0..4usize {
            let mut value = match desc.swizzle[c] {
                SWIZZLE_X => channel_to_u8(px, &desc.channel[0]),
                SWIZZLE_Y => channel_to_u8(px, &desc.channel[1]),
                SWIZZLE_Z => channel_to_u8(px, &desc.channel[2]),
                SWIZZLE_W => channel_to_u8(px, &desc.channel[3]),
                SWIZZLE_ZERO => 0,
                _ => 255,
            };
            if desc.colorspace == Colorspace::Srgb && c < 3 {
                value = srgb_to_linear_8unorm(value);
            }
            dst[base + c] = value;
        }
    }
}

/// The generic `pack_rgba_8unorm`, reproducing the emitted per-format functions
/// for the mirrored set. C: `util/format/u_format.c:521` `util_format_write_4ub`
/// offsets `dst` by `y * dst_stride + x * (block.bits / 8)` and calls the pack
/// description's `pack_rgba_8unorm`, which loops rows by `dst_stride` and texels
/// by the block size. For an sRGB target the RGB components of the linear source
/// go through `util_format_linear_to_srgb_8unorm` before the channel write,
/// matching the emitted sRGB pack.
fn pack_rgba_8unorm(
    desc: &FormatDesc,
    dst: &mut [u8],
    dst_stride: u32,
    src: &[u8],
    src_stride: u32,
    width: u32,
    height: u32,
) {
    let pixel_bytes = usize::try_from(desc.block_bits / 8).unwrap_or(usize::MAX);
    for y in 0..usize::try_from(height).unwrap_or(usize::MAX) {
        for x in 0..usize::try_from(width).unwrap_or(usize::MAX) {
            let src_base = y * usize::try_from(src_stride).unwrap_or(usize::MAX) + x * 4;
            let dst_base = y * usize::try_from(dst_stride).unwrap_or(usize::MAX) + x * pixel_bytes;
            // INFALLIBLE: the caller sizes src and dst for the full rect.
            let rgba = [
                src[src_base],
                src[src_base + 1],
                src[src_base + 2],
                src[src_base + 3],
            ];
            let mut pixel = [0u8; 16];
            for c in 0..4usize {
                let sw = desc.swizzle[c];
                if sw == SWIZZLE_ZERO || sw == SWIZZLE_ONE {
                    continue;
                }
                // INFALLIBLE: NONE appears only in the nine depth/stencil
                // formats, and the mip downscale that drives this pack skips
                // every depth/stencil format, so the pack never sees NONE.
                debug_assert_ne!(sw, SWIZZLE_NONE);
                let channel = &desc.channel[usize::from(sw)];
                let mut value = rgba[c];
                if desc.colorspace == Colorspace::Srgb && c < 3 {
                    value = linear_to_srgb_8unorm(value);
                }
                let bytes = u8_to_channel_bytes(value, channel);
                let start = usize::try_from(channel.shift / 8).unwrap_or(usize::MAX);
                let len = usize::try_from(channel.size / 8).unwrap_or(usize::MAX);
                pixel[start..start + len].copy_from_slice(&bytes[..len]);
            }
            dst[dst_base..dst_base + pixel_bytes].copy_from_slice(&pixel[..pixel_bytes]);
        }
    }
}

/// C: `util/format/u_format.c:504` `util_format_read_4ub`. It asserts the
/// coordinates are block aligned, computes the source row offset
/// `y * src_stride + x * (block.bits / 8)` and calls
/// `util_format_unpack_rgba_8unorm_rect`. The mip path passes one texel
/// (`w = h = 1`) and every mirrored format has a 1x1 block, so the alignment holds.
#[expect(
    clippy::too_many_arguments,
    reason = "the C util_format_read_4ub signature has these nine parameters"
)]
pub(crate) fn read_4ub(
    format: u32,
    dst: &mut [u8],
    dst_stride: u32,
    src: &[u8],
    src_stride: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    let Some(desc) = description(format) else {
        return;
    };
    // INFALLIBLE: every mirrored format has a 1x1 block, so both modulos are zero
    // as the C assert requires.
    debug_assert_eq!(x % get_blockwidth(format), 0);
    debug_assert_eq!(y % get_blockheight(format), 0);
    let bits_per_texel = usize::try_from(desc.block_bits / 8).unwrap_or(usize::MAX);
    let src_off = usize::try_from(y).unwrap_or(usize::MAX)
        * usize::try_from(src_stride).unwrap_or(usize::MAX)
        + usize::try_from(x).unwrap_or(usize::MAX) * bits_per_texel;
    unpack_rgba_8unorm_rect(desc, dst, dst_stride, &src[src_off..], src_stride, w, h);
}

/// C: `util/format/u_format.c:436` `util_format_unpack_rgba_8unorm_rect`. The
/// mirrored set has no block-compressed format, so the unpack description never
/// carries a rect function and the row loop runs, matching the C `else` arm.
fn unpack_rgba_8unorm_rect(
    desc: &FormatDesc,
    dst: &mut [u8],
    dst_stride: u32,
    src: &[u8],
    src_stride: u32,
    w: u32,
    h: u32,
) {
    for y in 0..usize::try_from(h).unwrap_or(usize::MAX) {
        let src_row = y * usize::try_from(src_stride).unwrap_or(usize::MAX);
        let dst_row = y * usize::try_from(dst_stride).unwrap_or(usize::MAX);
        unpack_rgba_8unorm_row(desc, &mut dst[dst_row..], &src[src_row..], w);
    }
}

/// C: `util/format/u_format.c:521` `util_format_write_4ub`. It asserts the
/// coordinates are block aligned, computes the destination row offset
/// `y * dst_stride + x * (block.bits / 8)` and calls the pack description's
/// `pack_rgba_8unorm`.
#[expect(
    clippy::too_many_arguments,
    reason = "the C util_format_write_4ub signature has these nine parameters"
)]
pub(crate) fn write_4ub(
    format: u32,
    src: &[u8],
    src_stride: u32,
    dst: &mut [u8],
    dst_stride: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    let Some(desc) = description(format) else {
        return;
    };
    // INFALLIBLE: every mirrored format has a 1x1 block, so both modulos are zero
    // as the C assert requires.
    debug_assert_eq!(x % get_blockwidth(format), 0);
    debug_assert_eq!(y % get_blockheight(format), 0);
    let bits_per_texel = usize::try_from(desc.block_bits / 8).unwrap_or(usize::MAX);
    let dst_off = usize::try_from(y).unwrap_or(usize::MAX)
        * usize::try_from(dst_stride).unwrap_or(usize::MAX)
        + usize::try_from(x).unwrap_or(usize::MAX) * bits_per_texel;
    pack_rgba_8unorm(desc, &mut dst[dst_off..], dst_stride, src, src_stride, w, h);
}

// --------------------------------------------------------------------------
// the five surface helpers
// --------------------------------------------------------------------------

/// C: `lg1xx_surface.h:34` `lg1xx_resource_level_offset`. The byte offset of
/// mip `level` in the BO. Linear mip packing: each level occupies its 2D size
/// times the slice count (cube 6, 3D the level depth, else the array size), and
/// the width, height and depth minify one level per step.
#[must_use]
pub fn resource_level_offset(res: &ResourceLayout, level: u32) -> u64 {
    let mut width = res.width0;
    let mut height = res.height0;
    let mut depth = u32::from(res.depth0);
    let mut off = 0u64;

    for _l in 0..level {
        let slices = if res.target == PIPE_TEXTURE_CUBE {
            6
        } else if res.target == PIPE_TEXTURE_3D {
            depth
        } else if res.array_size != 0 {
            u32::from(res.array_size)
        } else {
            1
        };

        let stride = get_stride(res.block_width, res.block_size, width);
        let size = get_2d_size(res.block_height, stride, height);
        off = off.wrapping_add(size.wrapping_mul(u64::from(slices)));

        width = u_minify(width, 1);
        height = u_minify(height, 1);
        depth = u_minify(depth, 1);
    }
    off
}

/// C: `lg1xx_surface.h:62` `lg1xx_resource_level_layer_stride`. The byte stride
/// of one layer (slice) of mip `level`: the 2D size of the minified width and
/// height.
#[must_use]
pub fn resource_level_layer_stride(res: &ResourceLayout, level: u32) -> u64 {
    let w = u_minify(res.width0, level);
    let h = u_minify(res.height0, level);
    let stride = get_stride(res.block_width, res.block_size, w);
    get_2d_size(res.block_height, stride, h)
}

/// Averages the valid parent texels of the 2x2 window of each child texel, row by
/// row. A window without a valid texel is skipped. The reads of a window come just
/// before its write, as in C, because two mip levels can overlap in the driver.
fn average_2x2(
    sw: u32,
    sh: u32,
    dw: u32,
    dh: u32,
    mut read: impl FnMut(u32, u32) -> Option<[u8; 4]>,
    mut write: impl FnMut(u32, u32, [u8; 4]),
) {
    let window = |child: u32, step: u32, size: u32| {
        child
            .checked_mul(2)
            .map(|start| start + step)
            .filter(|&parent| parent < size)
    };
    for y in 0..dh {
        for x in 0..dw {
            let mut acc = [0u32; 4];
            let mut nvalid = 0u32;
            for k in 0..4 {
                let Some(texel) = window(x, k & 1, sw)
                    .zip(window(y, k >> 1, sh))
                    .and_then(|(sx, sy)| read(sx, sy))
                else {
                    continue;
                };
                for (sum, value) in acc.iter_mut().zip(texel) {
                    *sum += u32::from(value);
                }
                nvalid += 1;
            }
            if nvalid == 0 {
                continue;
            }
            let out = acc.map(|sum| u8::try_from(sum / nvalid).unwrap_or(u8::MAX));
            write(x, y, out);
        }
    }
}

/// C: `lg1xx_surface.h:76` `lg1xx_mip_generate_layer`. The CPU 2x2 box
/// downscale from one parent layer (`src`, `sw` x `sh`) to one child layer
/// (`dst`, `dw` x `dh`). Each child texel averages the valid parent texels in
/// its 2x2 window through the RGBA8 staging of `read_4ub` and `write_4ub`. An
/// all-invalid window is skipped.
#[expect(
    clippy::too_many_arguments,
    reason = "the C lg1xx_mip_generate_layer signature has these nine parameters"
)]
pub fn mip_generate_layer(
    src: &[u8],
    src_stride: u32,
    sw: u32,
    sh: u32,
    dst: &mut [u8],
    dst_stride: u32,
    dw: u32,
    dh: u32,
    format: u32,
) {
    average_2x2(
        sw,
        sh,
        dw,
        dh,
        |x, y| {
            let mut texel = [0; 4];
            read_4ub(format, &mut texel, 4, src, src_stride, x, y, 1, 1);
            Some(texel)
        },
        |x, y, texel| write_4ub(format, &texel, 4, dst, dst_stride, x, y, 1, 1),
    );
}

/// The byte offset of a texel whose `block_size` bytes end within `map_size`.
fn texel_offset(
    map_size: u64,
    block_size: u32,
    offset: u64,
    stride: u32,
    x: u32,
    y: u32,
) -> Option<u64> {
    let start = offset
        .checked_add(u64::from(y) * u64::from(stride))?
        .checked_add(u64::from(x) * u64::from(block_size))?;
    let end = start.checked_add(u64::from(block_size))?;
    (end <= map_size).then_some(start)
}

/// [`mip_generate_layer`] between two byte offsets of one map, with the caller's
/// texel conversion. `read` and `write` get the byte offset of a texel that ends
/// within `map_size`. A parent texel outside the map is not valid and a child texel
/// outside is not written, where the C accesses memory past the map.
#[expect(
    clippy::too_many_arguments,
    reason = "the C lg1xx_mip_generate_layer parameters as offsets into one map, and the conversion"
)]
pub fn mip_generate_layer_in_map(
    map_size: u64,
    block_size: u32,
    src_offset: u64,
    src_stride: u32,
    sw: u32,
    sh: u32,
    dst_offset: u64,
    dst_stride: u32,
    dw: u32,
    dh: u32,
    mut read: impl FnMut(u64) -> [u8; 4],
    mut write: impl FnMut(u64, [u8; 4]),
) {
    average_2x2(
        sw,
        sh,
        dw,
        dh,
        |x, y| texel_offset(map_size, block_size, src_offset, src_stride, x, y).map(&mut read),
        |x, y, texel| {
            if let Some(offset) = texel_offset(map_size, block_size, dst_offset, dst_stride, x, y) {
                write(offset, texel);
            }
        },
    );
}

/// C: `lg1xx_surface.h:125` `lg1xx_clear_zs_region_strided`. The depth/stencil
/// region clear over a linear mip. It locates each layer by the level offset and
/// the layer stride, then fills each row with the packed depth/stencil value. A
/// combined format cleared with only depth or only stencil does a read-modify-
/// write, matching `util_fill_zs_rect`. The packed value follows the hardware
/// depth layout (depth in the high 24 bits), so the `Z24_UNORM_S8_UINT` and
/// `Z24X8_UNORM` formats repack through `S8_UINT_Z24_UNORM`, and the 24-bit
/// fixed-point depth truncates rather than rounds to match the hardware. A row
/// that does not fit whole in `map` is skipped, where the C writes past the map.
#[expect(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::similar_names,
    reason = "faithful port of the C clear, fifteen parameters named as in C including dstx and dsty"
)]
pub fn clear_zs_region_strided(
    map: &mut [u8],
    res: &ResourceLayout,
    format: u32,
    level: u32,
    first_layer: u32,
    last_layer: u32,
    clear_flags: u32,
    depth: f64,
    stencil: u32,
    dstx: u32,
    dsty: u32,
    width: u32,
    height: u32,
    stride_override: u32,
    layer_stride_override: u64,
) {
    // The supported depth/stencil whitelist. C: `lg1xx_surface.h:140`.
    if format != PIPE_FORMAT_Z16_UNORM
        && format != PIPE_FORMAT_Z24_UNORM_S8_UINT
        && format != PIPE_FORMAT_Z24X8_UNORM
        && format != PIPE_FORMAT_S8_UINT_Z24_UNORM
        && format != PIPE_FORMAT_X8Z24_UNORM
        && format != PIPE_FORMAT_S8_UINT
        && format != PIPE_FORMAT_Z32_UNORM
        && format != PIPE_FORMAT_Z32_FLOAT
        && format != PIPE_FORMAT_Z32_FLOAT_S8X24_UINT
    {
        return;
    }

    // The hardware depth layout is always depth in bits 31:8, so the combined
    // formats repack through S8_UINT_Z24_UNORM. C: `lg1xx_surface.h:169`.
    let mut pack_fmt = format;
    if format == PIPE_FORMAT_Z24_UNORM_S8_UINT || format == PIPE_FORMAT_Z24X8_UNORM {
        pack_fmt = PIPE_FORMAT_S8_UINT_Z24_UNORM;
    }

    let zstencil: u64 = if format == PIPE_FORMAT_Z32_FLOAT {
        // 32-bit float depth, bit-cast directly. C: `lg1xx_surface.h:173`.
        // INFALLIBLE: f64 to f32 rounds like the C (float)depth cast.
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "f64 to f32 has no From impl, the as cast is the C (float)depth rounding and may exceed the f32 range"
        )]
        let f = depth as f32;
        u64::from(f.to_bits())
    } else if pack_fmt == PIPE_FORMAT_S8_UINT_Z24_UNORM || pack_fmt == PIPE_FORMAT_X8Z24_UNORM {
        // The hardware truncates the 24-bit fixed-point depth, and the stencil
        // is written only when the format has one. C: `lg1xx_surface.h:179`.
        let z24 = if depth <= 0.0 {
            0u32
        } else if depth >= 1.0 {
            0x00ff_ffff
        } else {
            // INFALLIBLE: depth * 0xffffff for depth in (0, 1) is below 2^24, and
            // the truncating cast matches the C (uint32_t) cast.
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the C truncates (uint32_t)(depth * 0xffffff); depth in (0,1) keeps it below 2^24"
            )]
            let z = (depth * f64::from(0x00ff_ffff)) as u32;
            z
        };
        let has_s = match description(format) {
            Some(d) => has_stencil(d),
            None => false,
        };
        let s8 = if has_s {
            u8::try_from(stencil & 0xff).unwrap_or(0)
        } else {
            0
        };
        (u64::from(z24) << 8) | u64::from(s8)
    } else {
        pack64_z_stencil(pack_fmt, depth, u8::try_from(stencil & 0xff).unwrap_or(0))
    };

    let blocksize = get_blocksize(format);
    let w = u_minify(res.width0, level);
    let stride = if stride_override != 0 {
        stride_override
    } else {
        get_stride(get_blockwidth(format), blocksize, w)
    };
    let layer_stride = if layer_stride_override != 0 {
        layer_stride_override
    } else {
        resource_level_layer_stride(res, level)
    };
    let base = resource_level_offset(res, level);
    let need_rmw = (clear_flags & (PIPE_CLEAR_DEPTH | PIPE_CLEAR_STENCIL)) != 0
        && (clear_flags & (PIPE_CLEAR_DEPTH | PIPE_CLEAR_STENCIL)) != PIPE_CLEAR_DEPTHSTENCIL
        && is_depth_and_stencil(format);

    let row_bytes = u64::from(width) * u64::from(blocksize);
    let dstx_bytes = u64::from(dstx) * u64::from(blocksize);

    for layer in first_layer..=last_layer {
        let layer_off = base.wrapping_add(u64::from(layer).wrapping_mul(layer_stride));
        for y in 0..height {
            let start = layer_off
                .wrapping_add(u64::from(dsty.wrapping_add(y)) * u64::from(stride))
                .wrapping_add(dstx_bytes);
            let end = start.wrapping_add(row_bytes);
            // INFALLIBLE: usize is 64 bits on every target. No slice ends at
            // usize::MAX, so the fallback skips the row.
            let start = usize::try_from(start).unwrap_or(usize::MAX);
            let end = usize::try_from(end).unwrap_or(usize::MAX);
            let Some(row) = map.get_mut(start..end) else {
                continue;
            };

            match blocksize {
                1 => {
                    // INFALLIBLE: the blocksize-1 whitelist format S8_UINT packs
                    // to a stencil byte, at most 0xff, so it fits a u8.
                    let byte = u8::try_from(zstencil).unwrap_or(0);
                    row.fill(byte);
                }
                2 => {
                    // INFALLIBLE: the blocksize-2 whitelist format Z16_UNORM packs
                    // to lrint(z * 0xffff) capped at 0xffff, so it fits a u16.
                    let v = u16::try_from(zstencil).unwrap_or(0);
                    for px in row.chunks_exact_mut(2) {
                        px.copy_from_slice(&v.to_le_bytes());
                    }
                }
                4 => {
                    // INFALLIBLE: a 4-byte block format packs into a u32.
                    let z32 = u32::try_from(zstencil).unwrap_or(0);
                    if need_rmw {
                        let depth_mask = if pack_fmt == PIPE_FORMAT_S8_UINT_Z24_UNORM
                            || pack_fmt == PIPE_FORMAT_X8Z24_UNORM
                        {
                            0xffff_ff00
                        } else {
                            0x00ff_ffff
                        };
                        let dst_mask = if clear_flags & PIPE_CLEAR_DEPTH != 0 {
                            !depth_mask
                        } else {
                            depth_mask
                        };
                        for px in row.chunks_exact_mut(4) {
                            let old = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                            let new_val = (old & dst_mask) | (z32 & !dst_mask);
                            px.copy_from_slice(&new_val.to_le_bytes());
                        }
                    } else {
                        for px in row.chunks_exact_mut(4) {
                            px.copy_from_slice(&z32.to_le_bytes());
                        }
                    }
                }
                8 => {
                    if need_rmw {
                        let src_mask = if clear_flags & PIPE_CLEAR_DEPTH != 0 {
                            0x0000_0000_ffff_ffff
                        } else {
                            0x0000_00ff_0000_0000
                        };
                        for px in row.chunks_exact_mut(8) {
                            let old = u64::from_le_bytes([
                                px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7],
                            ]);
                            let new_val = (old & !src_mask) | (zstencil & src_mask);
                            px.copy_from_slice(&new_val.to_le_bytes());
                        }
                    } else {
                        for px in row.chunks_exact_mut(8) {
                            px.copy_from_slice(&zstencil.to_le_bytes());
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// C: `lg1xx_surface.h:285` `lg1xx_clear_zs_region`, the 13-parameter wrapper
/// over `lg1xx_clear_zs_region_strided` with zero overrides, the compact
/// derivation. The C defines this wrapper with no call site in the current tree,
/// and its comment cites `tools/isa/p1`, which exists nowhere. The port keeps it
/// for parity.
#[expect(
    clippy::too_many_arguments,
    clippy::similar_names,
    reason = "the C lg1xx_clear_zs_region signature has thirteen parameters named as in C including dstx and dsty"
)]
pub fn clear_zs_region(
    map: &mut [u8],
    res: &ResourceLayout,
    format: u32,
    level: u32,
    first_layer: u32,
    last_layer: u32,
    clear_flags: u32,
    depth: f64,
    stencil: u32,
    dstx: u32,
    dsty: u32,
    width: u32,
    height: u32,
) {
    clear_zs_region_strided(
        map,
        res,
        format,
        level,
        first_layer,
        last_layer,
        clear_flags,
        depth,
        stencil,
        dstx,
        dsty,
        width,
        height,
        0,
        0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;

    /// The mirror constants pin the C values: `pipe_format` from the generated
    /// `u_format_gen.h` enum, `pipe_texture_target` from the `p_defines.h:104`
    /// enum, and `pipe_clear` from the `p_defines.h:166` defines, all verified by
    /// compiling. Negative control: a wrong value or a C renumbering fails.
    #[test]
    fn mirror_constants_match_the_c_enums() {
        assert_eq!(PIPE_FORMAT_R32_FLOAT, 21);
        assert_eq!(PIPE_FORMAT_R32G32_FLOAT, 22);
        assert_eq!(PIPE_FORMAT_R32G32B32_FLOAT, 23);
        assert_eq!(PIPE_FORMAT_R32G32B32A32_FLOAT, 24);
        assert_eq!(PIPE_FORMAT_R16_FLOAT, 53);
        assert_eq!(PIPE_FORMAT_R16G16_FLOAT, 54);
        assert_eq!(PIPE_FORMAT_R16G16B16A16_FLOAT, 56);
        assert_eq!(PIPE_FORMAT_R8_UNORM, 81);
        assert_eq!(PIPE_FORMAT_R8G8_UNORM, 82);
        assert_eq!(PIPE_FORMAT_R8G8B8_UNORM, 83);
        assert_eq!(PIPE_FORMAT_R8G8B8A8_UNORM, 84);
        assert_eq!(PIPE_FORMAT_R8G8B8A8_SNORM, 88);
        assert_eq!(PIPE_FORMAT_B8G8R8A8_UNORM, 105);
        assert_eq!(PIPE_FORMAT_B8G8R8X8_UNORM, 282);
        assert_eq!(PIPE_FORMAT_R8G8B8X8_UNORM, 293);
        assert_eq!(PIPE_FORMAT_R8G8B8A8_SRGB, 346);
        assert_eq!(PIPE_FORMAT_B8G8R8A8_SRGB, 349);
        assert_eq!(PIPE_FORMAT_S8_UINT, 268);
        assert_eq!(PIPE_FORMAT_Z16_UNORM, 269);
        assert_eq!(PIPE_FORMAT_Z32_UNORM, 271);
        assert_eq!(PIPE_FORMAT_Z32_FLOAT, 272);
        assert_eq!(PIPE_FORMAT_Z24_UNORM_S8_UINT, 273);
        assert_eq!(PIPE_FORMAT_S8_UINT_Z24_UNORM, 274);
        assert_eq!(PIPE_FORMAT_Z24X8_UNORM, 277);
        assert_eq!(PIPE_FORMAT_X8Z24_UNORM, 278);
        assert_eq!(PIPE_FORMAT_Z32_FLOAT_S8X24_UINT, 280);
        assert_eq!(PIPE_TEXTURE_3D, 3);
        assert_eq!(PIPE_TEXTURE_CUBE, 4);
        assert_eq!(PIPE_CLEAR_DEPTH, 1);
        assert_eq!(PIPE_CLEAR_STENCIL, 2);
        assert_eq!(PIPE_CLEAR_DEPTHSTENCIL, 3);
    }

    /// The 26 mirrored format descriptions pin the C generated
    /// `util_format_descriptions[]` little-endian arm, every field of every entry.
    /// Negative control: a flipped colorspace, swizzle, channel type, size or
    /// shift fails its row.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the pin lists all 26 mirrored format descriptions"
    )]
    fn format_descriptions_match_the_c_table() {
        const EXPECTED: &[(u32, FormatDesc)] = &[
            (
                PIPE_FORMAT_R32_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [ch(ChannelType::Float, 32, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_R32G32_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 64,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Float, 32, 0),
                        ch(ChannelType::Float, 32, 32),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_R32G32B32_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 96,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Float, 32, 0),
                        ch(ChannelType::Float, 32, 32),
                        ch(ChannelType::Float, 32, 64),
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_R32G32B32A32_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 128,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Float, 32, 0),
                        ch(ChannelType::Float, 32, 32),
                        ch(ChannelType::Float, 32, 64),
                        ch(ChannelType::Float, 32, 96),
                    ],
                },
            ),
            (
                PIPE_FORMAT_R16_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 16,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [ch(ChannelType::Float, 16, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_R16G16_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Float, 16, 0),
                        ch(ChannelType::Float, 16, 16),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_R16G16B16A16_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 64,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Float, 16, 0),
                        ch(ChannelType::Float, 16, 16),
                        ch(ChannelType::Float, 16, 32),
                        ch(ChannelType::Float, 16, 48),
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 8,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_ZERO, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [ch(ChannelType::Unsigned, 8, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_R8G8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 16,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_ZERO, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8G8B8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 24,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8G8B8A8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Unsigned, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8G8B8A8_SNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Signed, 8, 0),
                        ch(ChannelType::Signed, 8, 8),
                        ch(ChannelType::Signed, 8, 16),
                        ch(ChannelType::Signed, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_B8G8R8A8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Unsigned, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_B8G8R8X8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Void, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8G8B8X8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Rgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_ONE],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Void, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_R8G8B8A8_SRGB,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Srgb,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_Z, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Unsigned, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_B8G8R8A8_SRGB,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Srgb,
                    swizzle: [SWIZZLE_Z, SWIZZLE_Y, SWIZZLE_X, SWIZZLE_W],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 8, 8),
                        ch(ChannelType::Unsigned, 8, 16),
                        ch(ChannelType::Unsigned, 8, 24),
                    ],
                },
            ),
            (
                PIPE_FORMAT_S8_UINT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 8,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_NONE, SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [ch(ChannelType::Unsigned, 8, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_Z16_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 16,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [ch(ChannelType::Unsigned, 16, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_Z32_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [ch(ChannelType::Unsigned, 32, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_Z32_FLOAT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [ch(ChannelType::Float, 32, 0), CH_VOID, CH_VOID, CH_VOID],
                },
            ),
            (
                PIPE_FORMAT_Z24_UNORM_S8_UINT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [
                        ch(ChannelType::Unsigned, 24, 0),
                        ch(ChannelType::Unsigned, 8, 24),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_S8_UINT_Z24_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_Y, SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [
                        ch(ChannelType::Unsigned, 8, 0),
                        ch(ChannelType::Unsigned, 24, 8),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_Z24X8_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [
                        ch(ChannelType::Unsigned, 24, 0),
                        ch(ChannelType::Void, 8, 24),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_X8Z24_UNORM,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 32,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [
                        ch(ChannelType::Void, 8, 0),
                        ch(ChannelType::Unsigned, 24, 8),
                        CH_VOID,
                        CH_VOID,
                    ],
                },
            ),
            (
                PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
                FormatDesc {
                    block_width: 1,
                    block_height: 1,
                    block_bits: 64,
                    colorspace: Colorspace::Zs,
                    swizzle: [SWIZZLE_X, SWIZZLE_Y, SWIZZLE_NONE, SWIZZLE_NONE],
                    channel: [
                        ch(ChannelType::Float, 32, 0),
                        ch(ChannelType::Unsigned, 8, 32),
                        ch(ChannelType::Void, 24, 40),
                        CH_VOID,
                    ],
                },
            ),
        ];
        for &(format, expected) in EXPECTED {
            let desc = description(format).expect("format in the mirror set");
            assert_eq!(*desc, expected, "description of format {format}");
        }
    }

    /// Both sRGB tables pin the C generated `format_srgb.py` tables. The sums pin
    /// every byte against a single-byte edit and the spots pin the curve at the
    /// linear and sRGB boundaries. Negative control: a flipped byte or a changed
    /// spot fails.
    #[test]
    fn srgb_tables_match_the_c_generated_tables() {
        let s2l_sum: u32 = SRGB_TO_LINEAR_8UNORM.iter().map(|&b| u32::from(b)).sum();
        let l2s_sum: u32 = LINEAR_TO_SRGB_8UNORM.iter().map(|&b| u32::from(b)).sum();
        assert_eq!(s2l_sum, 20304);
        assert_eq!(l2s_sum, 44981);
        assert_eq!(srgb_to_linear_8unorm(0), 0);
        assert_eq!(srgb_to_linear_8unorm(1), 0);
        assert_eq!(srgb_to_linear_8unorm(12), 1);
        assert_eq!(srgb_to_linear_8unorm(13), 1);
        assert_eq!(srgb_to_linear_8unorm(128), 55);
        assert_eq!(srgb_to_linear_8unorm(254), 253);
        assert_eq!(srgb_to_linear_8unorm(255), 255);
        assert_eq!(linear_to_srgb_8unorm(0), 0);
        assert_eq!(linear_to_srgb_8unorm(1), 13);
        assert_eq!(linear_to_srgb_8unorm(12), 61);
        assert_eq!(linear_to_srgb_8unorm(13), 64);
        assert_eq!(linear_to_srgb_8unorm(128), 188);
        assert_eq!(linear_to_srgb_8unorm(254), 255);
        assert_eq!(linear_to_srgb_8unorm(255), 255);
    }

    /// The channel conversions of each family, pinned against the C emitted
    /// `unpack_rgba_8unorm` behaviour: unsigned through the unorm rescale, signed
    /// through `_mesa_snorm_to_unorm`, floats through `float_to_ubyte`, and the
    /// void channel as zero. Negative control: a rescale, clamp, rounding or void
    /// change fails its row.
    #[test]
    fn channel_conversion_families_match_the_c() {
        // Unsigned: the unorm rescale, 8 to 16 extends, 16 to 8 narrows with the
        // src_half bias. C _mesa_unorm_to_unorm.
        assert_eq!(unorm_to_unorm(255, 8, 16), 65535);
        assert_eq!(unorm_to_unorm(128, 8, 16), 32896);
        assert_eq!(unorm_to_unorm(65535, 16, 8), 255);

        // Signed: the channel sign-extends from its low byte, clamps at zero, then
        // rescales over size - 1. C channel_to_u8 Signed arm, _mesa_snorm_to_unorm.
        assert_eq!(channel_to_u8(&[0x40], &ch(ChannelType::Signed, 8, 0)), 129);
        assert_eq!(channel_to_u8(&[0xff], &ch(ChannelType::Signed, 8, 0)), 0);
        assert_eq!(snorm_to_unorm(64, 8, 8), 129);
        assert_eq!(snorm_to_unorm(-1, 8, 8), 0);
        assert_eq!(unorm_to_snorm(255, 8, 8), 127);
        assert_eq!(unorm_to_snorm(128, 8, 8), 64);

        // Float: the channel reads as a float or a half, then float_to_ubyte. C
        // channel_to_u8 Float arm.
        assert_eq!(
            channel_to_u8(&[0x00, 0x00, 0x00, 0x3f], &ch(ChannelType::Float, 32, 0)),
            128
        );
        assert_eq!(
            channel_to_u8(&[0x00, 0x3c], &ch(ChannelType::Float, 16, 0)),
            255
        );
        assert_eq!(float_to_ubyte(0.5), 128);
        assert_eq!(float_to_ubyte(0.25), 64);
        assert_eq!(float_to_ubyte(1.0), 255);

        // Void: the X8 channel of B8G8R8X8 and R8G8B8X8 reads as zero. C
        // channel_to_u8 Void arm.
        assert_eq!(
            channel_to_u8(&[0xff, 0xff, 0xff, 0xff], &ch(ChannelType::Void, 8, 24)),
            0
        );
    }

    /// The driver's usage path, ubyte to float to half RTZ and back to ubyte,
    /// returns the original byte for every value. This is the exact range the
    /// `R16_FLOAT` pack and unpack drive. Negative control: a rounding change in
    /// `float_to_half_rtz` or a denormal shift error in `half_to_float` fails a byte.
    #[test]
    fn ubyte_half_roundtrip_is_identity() {
        for x in 0u8..=255u8 {
            let f = ubyte_to_float(x);
            let h = float_to_half_rtz(f);
            let back = half_to_float(h);
            assert_eq!(float_to_ubyte(back), x, "roundtrip failed for {x}");
        }
    }

    /// `float_to_half_rtz` golden values from the C slow path, the deployed
    /// loongarch reference. Each row pins one branch: signs, the normal truncation,
    /// the denormal underflow, the inf/nan carry and the overflow saturation.
    /// Negative control: changing the overflow from 0x7bff to 0x7c00, or rounding
    /// instead of truncating, fails the matching rows.
    #[test]
    fn float_to_half_rtz_golden_values() {
        let cases: [(u32, u16); 24] = [
            (0x0000_0000, 0x0000), // +0
            (0x8000_0000, 0x8000), // -0
            (0x3f80_0000, 0x3c00), // 1
            (0xbf80_0000, 0xbc00), // -1
            (0x3f00_0000, 0x3800), // 0.5
            (0x3880_0000, 0x0400), // 2^-14, min normal half
            (0x387f_ffff, 0x03ff), // one ulp below 2^-14, denormal truncation
            (0x3800_0000, 0x0200), // 2^-15
            (0x3380_0000, 0x0001), // 2^-24, min denormal half
            (0x337f_ffff, 0x0000), // one ulp below 2^-24, underflows to zero
            (0x3380_0001, 0x0001), // one ulp above 2^-24
            (0x3300_0000, 0x0000), // 2^-25
            (0x0000_0001, 0x0000), // float denormal min
            (0x007f_ffff, 0x0000), // float denormal max
            (0x477f_e000, 0x7bff), // 65504, max normal half
            (0x477f_e001, 0x7bff), // one ulp above 65504
            (0x477f_ffff, 0x7bff), // one ulp below 65536
            (0x4780_0000, 0x7bff), // 65536, overflow saturates to max normal
            (0x4780_0001, 0x7bff), // one ulp above 65536
            (0x4788_b400, 0x7bff), // 70000
            (0x7f80_0000, 0x7c00), // +inf
            (0xff80_0000, 0xfc00), // -inf
            (0x7f80_0001, 0x7c01), // nan
            (0x7fc0_0000, 0x7e00), // nan quiet
        ];
        for (bits, want) in cases {
            assert_eq!(
                float_to_half_rtz(f32::from_bits(bits)),
                want,
                "bits {bits:08x}"
            );
        }
    }

    /// The overflow saturation is the one place the C slow path differs from a
    /// naive infinity result: it returns the max normal half, not inf. Negative
    /// control: changing 0x7bff to 0x7c00 fails this test.
    #[test]
    fn float_to_half_rtz_overflow_saturates_to_max_normal() {
        assert_eq!(float_to_half_rtz(f32::from_bits(0x4780_0000)), 0x7bff);
        assert_eq!(float_to_half_rtz(70000.0), 0x7bff);
        assert_eq!(float_to_half_rtz(-70000.0), 0xfbff);
    }

    /// `half_to_float` golden values from the C slow path. The conversion is exact
    /// for every half. Negative control: a denormal normalisation shift error
    /// fails the denormal rows, an inf/nan masking error fails those rows.
    #[test]
    fn half_to_float_golden_values() {
        let cases: [(u16, u32); 8] = [
            (0x0000, 0x0000_0000), // zero
            (0x0001, 0x3380_0000), // min denormal, 2^-24
            (0x0080, 0x3700_0000), // denormal
            (0x0400, 0x3880_0000), // min normal, 2^-14
            (0x3c00, 0x3f80_0000), // 1
            (0x7bff, 0x477f_e000), // max normal, 65504
            (0x7c00, 0x7f80_0000), // inf
            (0x7c01, 0x7f80_2000), // nan
        ];
        for (h, want) in cases {
            assert_eq!(half_to_float(h).to_bits(), want, "half {h:04x}");
        }
    }

    /// `u_minify`, MAX2(1, value >> levels). Negative control: dropping the max(1)
    /// floor or the shift fails a row.
    #[test]
    fn u_minify_golden_values() {
        assert_eq!(u_minify(64, 1), 32);
        assert_eq!(u_minify(4, 2), 1);
        assert_eq!(u_minify(1, 5), 1);
        assert_eq!(u_minify(0, 0), 1);
    }

    /// The block-size family for RGBA8, stride and 2D size. Negative control: an
    /// off-by-one in the ceiling division or the block size fails.
    #[test]
    fn rgba8_stride_and_2d_size() {
        assert_eq!(get_blocksize(PIPE_FORMAT_R8G8B8A8_UNORM), 4);
        assert_eq!(get_stride(1, 4, 4), 16);
        assert_eq!(get_2d_size(1, 16, 4), 64);
    }

    /// `resource_level_offset` and `layer_stride` over a 4x4 RGBA8 mip chain for
    /// each target the slice count branches on. Negative control: a wrong slice
    /// count, a missing depth minify, or a wrong array-size fallback fails.
    #[test]
    fn resource_level_offset_and_stride() {
        // 2D target: the slice count is the array size.
        let res2d = PipeResource {
            width0: 4,
            height0: 4,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_R8G8B8A8_UNORM,
            target: 2, // TEXTURE_2D
            last_level: 0,
        };
        assert_eq!(resource_level_offset(&res2d.layout(), 0), 0);
        assert_eq!(resource_level_offset(&res2d.layout(), 1), 64);
        assert_eq!(resource_level_offset(&res2d.layout(), 2), 80);
        assert_eq!(resource_level_layer_stride(&res2d.layout(), 0), 64);
        assert_eq!(resource_level_layer_stride(&res2d.layout(), 1), 16);

        // Cube target: six slices per level, so the level 1 offset is the level 0
        // 2D size (64) times six.
        let cube = PipeResource {
            width0: 4,
            height0: 4,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_R8G8B8A8_UNORM,
            target: PIPE_TEXTURE_CUBE,
            last_level: 0,
        };
        assert_eq!(resource_level_offset(&cube.layout(), 0), 0);
        assert_eq!(resource_level_offset(&cube.layout(), 1), 64 * 6);

        // 3D target: depth slices, and the depth minifies one level per step, so
        // the level 2 offset adds the minified-depth (1) slice of the minified
        // 2x2 level (16 bytes), not the unminified depth.
        let res3d = PipeResource {
            width0: 4,
            height0: 4,
            depth0: 2,
            array_size: 1,
            format: PIPE_FORMAT_R8G8B8A8_UNORM,
            target: PIPE_TEXTURE_3D,
            last_level: 0,
        };
        assert_eq!(resource_level_offset(&res3d.layout(), 0), 0);
        assert_eq!(resource_level_offset(&res3d.layout(), 1), 64 * 2);
        assert_eq!(resource_level_offset(&res3d.layout(), 2), 64 * 2 + 16);

        // A zero array size falls to the single-slice branch, matching a 2D of one
        // layer.
        let arr0 = PipeResource {
            width0: 4,
            height0: 4,
            depth0: 1,
            array_size: 0,
            format: PIPE_FORMAT_R8G8B8A8_UNORM,
            target: 2, // TEXTURE_2D
            last_level: 0,
        };
        assert_eq!(resource_level_offset(&arr0.layout(), 1), 64);
    }

    /// A 63x65 surface of 4x4 blocks of 8 bytes, so no level is a whole number of
    /// blocks. Negative control: dropping the round up to whole blocks fails.
    #[test]
    fn resource_level_layout_of_4x4_blocks() {
        let layout = ResourceLayout {
            width0: 63,
            height0: 65,
            depth0: 1,
            array_size: 1,
            target: 2, // TEXTURE_2D
            block_width: 4,
            block_height: 4,
            block_size: 8,
        };
        assert_eq!(resource_level_offset(&layout, 1), 2176);
        assert_eq!(resource_level_layer_stride(&layout, 1), 512);
        assert_eq!(resource_level_offset(&layout, 2), 2688);
    }

    /// The byte size of one layer at `level` in `u128`, wrapped where the C wraps.
    fn wide_layer_stride(layout: &ResourceLayout, level: u32) -> u128 {
        let word = 1u128 << 32;
        let blocks = |size: u32, block: u32| {
            let size = u128::from((size >> level).max(1));
            (size + u128::from(block) - 1) % word / u128::from(block)
        };
        let stride =
            blocks(layout.width0, layout.block_width) * u128::from(layout.block_size) % word;
        blocks(layout.height0, layout.block_height) * stride
    }

    /// Negative control: a plain stride product, slice product or offset sum
    /// overflows and fails.
    #[test]
    fn resource_level_layout_wraps_like_the_c() {
        for (block, block_size) in [(1, 1), (4, 1), (1, 8)] {
            let layout = ResourceLayout {
                width0: u32::MAX,
                height0: u32::MAX,
                depth0: 1,
                array_size: u16::MAX,
                target: 7, // TEXTURE_2D_ARRAY
                block_width: block,
                block_height: block,
                block_size,
            };
            let mut offset = 0u128;
            for level in 0..=2 {
                assert_eq!(
                    u128::from(resource_level_offset(&layout, level)),
                    offset,
                    "offset, block {block} of {block_size}, level {level}"
                );
                let stride = wide_layer_stride(&layout, level);
                assert_eq!(
                    u128::from(resource_level_layer_stride(&layout, level)),
                    stride,
                    "stride, block {block} of {block_size}, level {level}"
                );
                offset = (offset + stride * u128::from(layout.array_size)) % (1 << 64);
            }
        }
    }

    /// Negative control: dividing by the block width or height as given panics.
    #[test]
    fn resource_level_layout_counts_a_zero_block_as_one() {
        let one = ResourceLayout {
            width0: 63,
            height0: 65,
            depth0: 1,
            array_size: 3,
            target: 7, // TEXTURE_2D_ARRAY
            block_width: 1,
            block_height: 1,
            block_size: 1,
        };
        let zero = ResourceLayout {
            block_width: 0,
            block_height: 0,
            ..one
        };
        for level in 0..=2 {
            assert_eq!(
                resource_level_offset(&zero, level),
                resource_level_offset(&one, level)
            );
            assert_eq!(
                resource_level_layer_stride(&zero, level),
                resource_level_layer_stride(&one, level)
            );
        }
    }

    /// `mip_generate_layer` averages the valid texels of each 2x2 window through
    /// RGBA8 staging. The windows here are partial (nvalid 2 and 1), so dividing
    /// by nvalid instead of 4 is observable. Negative control: dividing by 4, or
    /// an off-by-one in the window origin, fails.
    #[test]
    fn mip_generate_layer_averages_the_valid_window() {
        // One row of three RGBA8 texels, stride 12.
        let src = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
        let mut dst = [0u8; 8];
        mip_generate_layer(
            &src,
            12,
            3,
            1,
            &mut dst,
            8,
            2,
            1,
            PIPE_FORMAT_R8G8B8A8_UNORM,
        );
        // x=0 averages (10,20,30,40) and (50,60,70,80) -> (30,40,50,60).
        // x=1 averages only (90,100,110,120) -> (90,100,110,120).
        assert_eq!(dst, [30, 40, 50, 60, 90, 100, 110, 120]);
    }

    fn pattern<const N: usize>() -> [u8; N] {
        core::array::from_fn(|j| (j * 37 + 11).to_le_bytes()[0])
    }

    struct Rgba8Layer {
        offset: u64,
        stride: u32,
        width: u32,
        height: u32,
    }

    fn downscale_rgba8<const N: usize>(
        map: [u8; N],
        map_size: u64,
        src: &Rgba8Layer,
        dst: &Rgba8Layer,
    ) -> [u8; N] {
        let bytes = RefCell::new(map);
        let at = |offset: u64| {
            let start = usize::try_from(offset).unwrap();
            start..start + 4
        };
        mip_generate_layer_in_map(
            map_size,
            4,
            src.offset,
            src.stride,
            src.width,
            src.height,
            dst.offset,
            dst.stride,
            dst.width,
            dst.height,
            |offset| bytes.borrow()[at(offset)].try_into().unwrap(),
            |offset, texel| bytes.borrow_mut()[at(offset)].copy_from_slice(&texel),
        );
        bytes.into_inner()
    }

    #[test]
    fn mip_generate_layer_in_map_skips_texels_outside_the_map() {
        let map = pattern::<80>();
        let src = |offset| Rgba8Layer {
            offset,
            stride: 16,
            width: 4,
            height: 4,
        };
        let dst = |offset| Rgba8Layer {
            offset,
            stride: 8,
            width: 2,
            height: 2,
        };
        let from_slices = |start: usize| {
            let mut child = [0; 16];
            mip_generate_layer(
                &map[start..start + 64],
                16,
                4,
                4,
                &mut child,
                8,
                2,
                2,
                PIPE_FORMAT_R8G8B8A8_UNORM,
            );
            child
        };

        let mut whole = map;
        whole[64..].copy_from_slice(&from_slices(0));
        assert_eq!(downscale_rgba8(map, 80, &src(0), &dst(64)), whole);

        let mut child_cut = whole;
        child_cut[76..].copy_from_slice(&map[76..]);
        assert_eq!(downscale_rgba8(map, 79, &src(0), &dst(64)), child_cut);

        let mut parent_cut = map;
        parent_cut[..16].copy_from_slice(&from_slices(16));
        parent_cut[12..16].copy_from_slice(&[111, 148, 99, 136]);
        assert_eq!(downscale_rgba8(map, 79, &src(16), &dst(0)), parent_cut);

        assert_eq!(downscale_rgba8(map, 80, &src(u64::MAX), &dst(64)), map);
        assert_eq!(downscale_rgba8(map, 80, &src(0), &dst(u64::MAX - 3)), map);
    }

    #[test]
    fn mip_generate_layer_in_map_reads_the_rows_it_has_overwritten() {
        let map = pattern::<512>();
        let src = Rgba8Layer {
            offset: 0,
            stride: 64,
            width: 4,
            height: 8,
        };
        let dst = Rgba8Layer {
            offset: 128,
            stride: 8,
            width: 2,
            height: 4,
        };
        let mut expected = map;
        expected[128..160].copy_from_slice(&[
            117, 90, 127, 100, 93, 130, 103, 140, 127, 148, 105, 126, 144, 113, 130, 163, 117, 90,
            127, 100, 93, 130, 103, 140, 117, 154, 127, 164, 157, 130, 167, 140,
        ]);
        assert_eq!(downscale_rgba8(map, 512, &src, &dst), expected);
    }

    /// `read_4ub` and `write_4ub` are identity for RGBA8, the staging the mip path
    /// uses. Negative control: a channel swizzle or byte-order error fails.
    #[test]
    fn rgba8_read_write_4ub_roundtrip() {
        let src = [1, 2, 3, 4];
        let mut mid = [0u8; 4];
        read_4ub(PIPE_FORMAT_R8G8B8A8_UNORM, &mut mid, 4, &src, 4, 0, 0, 1, 1);
        assert_eq!(mid, [1, 2, 3, 4]);
        let mut back = [0u8; 4];
        write_4ub(
            PIPE_FORMAT_R8G8B8A8_UNORM,
            &mid,
            4,
            &mut back,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [1, 2, 3, 4]);
    }

    /// `read_4ub` and `write_4ub` drive the swizzle-reorder path for B8G8R8A8,
    /// whose swizzle is [Z, Y, X, W]. The read reorders the stored B, G, R, A bytes
    /// to the R, G, B, A order and the write reverses it. Negative control: a wrong
    /// swizzle index fails.
    #[test]
    fn b8g8r8a8_read_write_4ub_reorders_through_the_swizzle() {
        let src = [0x11, 0x22, 0x33, 0x44]; // B, G, R, A in memory
        let mut rgba = [0u8; 4];
        read_4ub(
            PIPE_FORMAT_B8G8R8A8_UNORM,
            &mut rgba,
            4,
            &src,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(rgba, [0x33, 0x22, 0x11, 0x44]); // R, G, B, A
        let mut back = [0u8; 4];
        write_4ub(
            PIPE_FORMAT_B8G8R8A8_UNORM,
            &rgba,
            4,
            &mut back,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0x11, 0x22, 0x33, 0x44]);
    }

    /// `read_4ub` and `write_4ub` drive the sRGB path for `R8G8B8A8_SRGB`. The read
    /// decodes the sRGB-encoded RGB channels to linear and leaves the alpha, and the
    /// write encodes them back. Negative control: an sRGB applied to the wrong
    /// channel or a wrong table lookup fails.
    #[test]
    fn r8g8b8a8_srgb_read_write_4ub_decodes_and_encodes() {
        let src = [0x80, 0x80, 0x80, 0xff]; // sRGB-encoded RGB, alpha 255
        let mut linear = [0u8; 4];
        read_4ub(
            PIPE_FORMAT_R8G8B8A8_SRGB,
            &mut linear,
            4,
            &src,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(linear, [55, 55, 55, 255]); // srgb_to_linear(0x80) = 55
        let mut back = [0u8; 4];
        write_4ub(
            PIPE_FORMAT_R8G8B8A8_SRGB,
            &linear,
            4,
            &mut back,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0x80, 0x80, 0x80, 0xff]); // linear_to_srgb(55) = 0x80
    }

    /// `read_4ub` then `write_4ub` drive the Signed arm of both the unpack and
    /// the pack directions for `R8G8B8A8_SNORM`. A non-negative channel survives
    /// the snorm-to-unorm extend and the unorm-to-snorm narrow. A negative
    /// channel clamps to zero on the read, as the C does with `MAX2(v, 0)` at the
    /// call site and `if (x < 0)` inside `_mesa_snorm_to_unorm`. Negative control:
    /// a revert of the Signed arm of `u8_to_channel_bytes` or `channel_to_u8`
    /// changes a byte.
    #[test]
    fn snorm_read_write_4ub_roundtrips_and_clamps() {
        let src = [0x7f, 0x40, 0x01, 0x00]; // 127, 64, 1, 0, all non-negative
        let mut mid = [0u8; 4];
        read_4ub(PIPE_FORMAT_R8G8B8A8_SNORM, &mut mid, 4, &src, 4, 0, 0, 1, 1);
        assert_eq!(mid, [255, 129, 2, 0]); // snorm_to_unorm extends over 7 bits
        let mut back = [0u8; 4];
        write_4ub(
            PIPE_FORMAT_R8G8B8A8_SNORM,
            &mid,
            4,
            &mut back,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [127, 64, 1, 0]); // unorm_to_snorm narrows over 7 bits
        let neg = [0xff, 0x80, 0x00, 0x00]; // -1, -128, 0, 0
        let mut clamped = [0u8; 4];
        read_4ub(
            PIPE_FORMAT_R8G8B8A8_SNORM,
            &mut clamped,
            4,
            &neg,
            4,
            0,
            0,
            1,
            1,
        );
        assert_eq!(clamped, [0, 0, 0, 0]); // MAX2(v, 0) clamps the negatives
    }

    /// `write_4ub` drives the Float arm of the pack direction for `R16_FLOAT`,
    /// whose single channel is a 16-bit half. `ubyte_to_float` scales the byte
    /// to [0, 1] and `float_to_half_rtz` stores it as a half with RTZ. 255 maps
    /// to 1.0 (0x3c00), 128 to 0.502 (0x3804) and 0 to 0.0. The half-to-ubyte-
    /// to-half roundtrip is not identity for mid values under RTZ, so this
    /// drives the pack direction directly. Negative control: a revert of the
    /// Float arm of `u8_to_channel_bytes` to the unsigned rescale stores 0xffff
    /// for 255.
    #[test]
    fn r16_float_write_4ub_stores_halves() {
        let mut back = [0u8; 2];
        write_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &[255u8, 0, 0, 0],
            4,
            &mut back,
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0x00, 0x3c]); // ubyte 255 -> half 1.0
        write_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &[128u8, 0, 0, 0],
            4,
            &mut back,
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0x04, 0x38]); // ubyte 128 -> half 0.502
        write_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &[0u8, 0, 0, 0],
            4,
            &mut back,
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0x00, 0x00]); // ubyte 0 -> half 0.0
    }

    /// `read_4ub` drives the Float arm of the unpack direction for `R16_FLOAT`,
    /// whose single channel is a 16-bit half. The C unpack reads the half through
    /// `_mesa_half_to_float` then `float_to_ubyte`, and the swizzle maps the other
    /// output channels to zero and one. Half 0x3c00 is 1.0, so the read gives 255,
    /// and half 0x3804 is 0.502, so it gives 128. Negative control: a revert of the
    /// Float arm of `channel_to_u8` to the unsigned rescale changes the byte.
    #[test]
    fn r16_float_read_4ub_reads_halves() {
        let mut back = [0u8; 4];
        read_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &mut back,
            4,
            &[0x00, 0x3c],
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [255, 0, 0, 255]); // half 0x3c00 -> 1.0
        read_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &mut back,
            4,
            &[0x04, 0x38],
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [128, 0, 0, 255]); // half 0x3804 -> 0.502
        read_4ub(
            PIPE_FORMAT_R16_FLOAT,
            &mut back,
            4,
            &[0x00, 0x00],
            2,
            0,
            0,
            1,
            1,
        );
        assert_eq!(back, [0, 0, 0, 255]); // half 0x0000 -> 0.0
    }

    /// The Void arm of the pack direction writes zero for the unused X channel.
    /// The pack swizzle of every mirrored format routes around the void channel
    /// (`SWIZZLE_ONE` for the X8 formats, `SWIZZLE_NONE` for the ZS formats), so
    /// `write_4ub` never indexes it and the test calls the arm directly,
    /// mirroring the `channel_to_u8` test. Negative control: a revert of the
    /// Void arm to the unsigned rescale stores the byte instead of zero.
    #[test]
    fn u8_to_channel_bytes_void_arm_writes_zero() {
        assert_eq!(
            u8_to_channel_bytes(0xff, &ch(ChannelType::Void, 8, 24)),
            [0, 0, 0, 0]
        );
    }

    /// `pack_z` rounds the fixed-point depth with ties to even and bit-casts
    /// `Z32_FLOAT`. Negative control: a rounding change or a wrong high clamp fails.
    #[test]
    fn pack_z_ties_to_even() {
        assert_eq!(pack_z(PIPE_FORMAT_Z32_FLOAT, 0.5), 0x3f00_0000);
        assert_eq!(pack_z(PIPE_FORMAT_Z16_UNORM, 1.5), 0xffff);
        assert_eq!(pack_z(PIPE_FORMAT_Z16_UNORM, 0.3), 0x4ccc); // lrint(19660.5)
        assert_eq!(pack_z(PIPE_FORMAT_Z16_UNORM, 0.5), 0x8000); // lrint(32767.5)
        assert_eq!(pack_z(PIPE_FORMAT_Z24_UNORM_S8_UINT, 0.3), 0x004c_cccc); // lrint(5033164.5)
        assert_eq!(pack_z(PIPE_FORMAT_Z24_UNORM_S8_UINT, 0.5), 0x0080_0000); // lrint(8388607.5)
        assert_eq!(pack_z(PIPE_FORMAT_Z24X8_UNORM, 1.5), 0x00ff_ffff);
        assert_eq!(pack_z(PIPE_FORMAT_S8_UINT_Z24_UNORM, 0.3), 0x4ccc_cc00);
        assert_eq!(pack_z(PIPE_FORMAT_S8_UINT_Z24_UNORM, 0.5), 0x8000_0000);
        assert_eq!(pack_z(PIPE_FORMAT_X8Z24_UNORM, 1.5), 0xffff_ff00);
    }

    /// `lrint_ties_even` rounds half to even, which separates it from a
    /// ties-away rounding. 0.5 and 2.5 give the even neighbour (0 and 2), while a
    /// ties-away rounding would give 1 and 3, and a truncating rounding would give
    /// 0 and 2 but drop 1.5 and 3.5 to 1 and 3. Negative control: a ties-away or
    /// truncating rounding fails.
    #[test]
    fn lrint_ties_even_rounds_half_to_even() {
        assert_eq!(lrint_ties_even(0.5), 0);
        assert_eq!(lrint_ties_even(1.5), 2);
        assert_eq!(lrint_ties_even(2.5), 2);
        assert_eq!(lrint_ties_even(3.5), 4);
    }

    /// `clear_zs_region` bit-casts a `Z32_FLOAT` depth into the 4-byte block. The
    /// format is depth-only, so there is no read-modify-write. Negative control:
    /// a packing change or a wrong `need_rmw` fails.
    #[test]
    fn clear_zs_region_z32_float() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z32_FLOAT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0u8; 4];
        clear_zs_region(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_Z32_FLOAT,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTH,
            0.5,
            0,
            0,
            0,
            1,
            1,
        );
        assert_eq!(map, [0x00, 0x00, 0x00, 0x3f]);
    }

    /// `clear_zs_region_strided` read-modify-write preserves the old stencil when
    /// clearing only depth of a combined format. Depth 1.0 writes 0xffffff into
    /// the high 24 bits, the old low byte 0x44 survives. Negative control: an
    /// inverted mask or a wrong `pack_fmt` fails.
    #[test]
    fn clear_zs_region_strided_rmw_preserves_stencil() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z24_UNORM_S8_UINT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0x44, 0x33, 0x22, 0x11]; // old = 0x11223344
        clear_zs_region_strided(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_Z24_UNORM_S8_UINT,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTH,
            1.0,
            0x42,
            0,
            0,
            1,
            1,
            0,
            0,
        );
        assert_eq!(map, [0x44, 0xff, 0xff, 0xff]);
    }

    /// `clear_zs_region_strided` truncates the 24-bit fixed-point depth for a
    /// depth in (0, 1), matching the C (`uint32_t`) cast and the hardware
    /// rasterizer, not `lrint`. Depth 0.5 truncates to 0x7fffff, the stencil byte
    /// 0x42 lands in the low byte. Negative control: a rounding cast gives
    /// 0x800000 and fails.
    #[test]
    fn clear_zs_region_strided_truncates_the_24bit_depth() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z24_UNORM_S8_UINT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0x11, 0x22, 0x33, 0x44]; // old = 0x44332211
        clear_zs_region_strided(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_Z24_UNORM_S8_UINT,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTHSTENCIL,
            0.5,
            0x42,
            0,
            0,
            1,
            1,
            0,
            0,
        );
        assert_eq!(map, [0x42, 0xff, 0xff, 0x7f]);
    }

    /// `clear_zs_region` is the zero-override wrapper over the strided version, the
    /// compact derivation. Negative control: a row or layer override other than the
    /// tight stride in the wrapper fails the test.
    #[test]
    fn clear_zs_region_wrapper_matches_strided() {
        let res = PipeResource {
            width0: 2,
            height0: 2,
            depth0: 1,
            array_size: 2,
            format: PIPE_FORMAT_Z16_UNORM,
            target: 2,
            last_level: 0,
        };
        let mut a = [0u8; 16];
        let mut b = [0u8; 16];
        clear_zs_region(
            &mut a,
            &res.layout(),
            PIPE_FORMAT_Z16_UNORM,
            0,
            1,
            1,
            PIPE_CLEAR_DEPTH,
            1.0,
            0,
            0,
            0,
            2,
            2,
        );
        clear_zs_region_strided(
            &mut b,
            &res.layout(),
            PIPE_FORMAT_Z16_UNORM,
            0,
            1,
            1,
            PIPE_CLEAR_DEPTH,
            1.0,
            0,
            0,
            0,
            2,
            2,
            0,
            0,
        );
        assert_eq!(a, b);
        assert_eq!(a[..8], [0u8; 8]);
        assert_eq!(a[8..], [0xffu8; 8]);
    }

    /// `clear_zs_region` skips a format outside the depth/stencil whitelist, so the
    /// map is untouched. Negative control: removing the whitelist check fails.
    #[test]
    fn clear_zs_region_skips_unsupported_format() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_R8G8B8A8_UNORM,
            target: 2,
            last_level: 0,
        };
        let mut map = [0xaa, 0xbb, 0xcc, 0xdd];
        clear_zs_region(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_R8G8B8A8_UNORM,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTHSTENCIL,
            0.5,
            0x42,
            0,
            0,
            1,
            1,
        );
        assert_eq!(map, [0xaa, 0xbb, 0xcc, 0xdd]);
    }

    /// `clear_zs_region` fills a `S8_UINT` row through the case-1 block-size-1 arm.
    /// The stencil-only format has no depth and no read-modify-write, so the row is
    /// filled with the packed stencil byte. Negative control: a wrong fill byte or a
    /// wrong row width fails.
    #[test]
    fn clear_zs_region_s8_uint_fills_the_row() {
        let res = PipeResource {
            width0: 4,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_S8_UINT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0u8; 4];
        clear_zs_region(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_S8_UINT,
            0,
            0,
            0,
            PIPE_CLEAR_STENCIL,
            0.0,
            0x42,
            0,
            0,
            4,
            1,
        );
        assert_eq!(map, [0x42, 0x42, 0x42, 0x42]);
    }

    /// `clear_zs_region` writes the packed depth and stencil of a
    /// `Z32_FLOAT_S8X24_UINT` through the case-8 64-bit arm with no read-modify-write,
    /// a depth-plus-stencil clear. The depth 0.5 bit-casts to 0x3f000000 in the low
    /// 32 bits and the stencil 0x42 lands in the high 32 bits. Negative control: a
    /// wrong pack or a wrong 64-bit write fails.
    #[test]
    fn clear_zs_region_z32_float_s8x24_fills_depth_and_stencil() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0u8; 8];
        clear_zs_region(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTHSTENCIL,
            0.5,
            0x42,
            0,
            0,
            1,
            1,
        );
        assert_eq!(map, [0x00, 0x00, 0x00, 0x3f, 0x42, 0x00, 0x00, 0x00]);
    }

    /// `clear_zs_region` read-modify-write preserves the old stencil high 32 bits
    /// when clearing only depth of a `Z32_FLOAT_S8X24_UINT`. The depth 0.5 replaces
    /// the low 32 bits with 0x3f000000 and the old high 32 bits survive. Negative
    /// control: a wrong 64-bit `src_mask` fails.
    #[test]
    fn clear_zs_region_z32_float_s8x24_depth_rmw_preserves_stencil() {
        let res = PipeResource {
            width0: 1,
            height0: 1,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
            target: 2,
            last_level: 0,
        };
        let mut map = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        clear_zs_region(
            &mut map,
            &res.layout(),
            PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
            0,
            0,
            0,
            PIPE_CLEAR_DEPTH,
            0.5,
            0x42,
            0,
            0,
            1,
            1,
        );
        assert_eq!(map, [0x00, 0x00, 0x00, 0x3f, 0x55, 0x66, 0x77, 0x88]);
    }

    /// Rows that do not fit in the map are skipped.
    #[test]
    fn clear_zs_region_strided_skips_rows_outside_the_map() {
        const WRAP: u64 = u64::MAX;
        struct Case {
            level: u32,
            layers: (u32, u32),
            at: (u32, u32),
            size: (u32, u32),
            layer_stride: u64,
            filled: core::ops::Range<usize>,
        }
        let case = |level, layers, at, size, layer_stride, filled| Case {
            level,
            layers,
            at,
            size,
            layer_stride,
            filled,
        };
        let layout = PipeResource {
            width0: 4,
            height0: 4,
            depth0: 1,
            array_size: 1,
            format: PIPE_FORMAT_Z16_UNORM,
            target: 2, // TEXTURE_2D
            last_level: 0,
        }
        .layout();
        for (index, case) in [
            case(0, (0, 0), (0, 0), (4, 4), 0, 0..24),
            case(0, (0, 2), (0, 1), (1, 1), WRAP, 6..10),
            case(0, (0, 0), (0, u32::MAX), (4, 2), 0, 0..8),
            case(0, (0, 0), (u32::MAX, 0), (1, 1), 0, 0..0),
            case(0, (0, 0), (0, 0), (u32::MAX, 1), 0, 0..0),
            case(0, (1, 1), (0, 0), (1, 1), WRAP, 0..0),
            case(0, (1, 1), (1, 0), (1, 1), WRAP, 1..3),
            case(1, (1, 1), (0, 0), (1, 1), 0u64.wrapping_sub(32), 0..2),
        ]
        .into_iter()
        .enumerate()
        {
            let mut expected = [0x5a; 31];
            expected[case.filled].fill(0xff);
            let mut map = [0x5a; 31];
            clear_zs_region_strided(
                &mut map,
                &layout,
                PIPE_FORMAT_Z16_UNORM,
                case.level,
                case.layers.0,
                case.layers.1,
                PIPE_CLEAR_DEPTH,
                1.0,
                0,
                case.at.0,
                case.at.1,
                case.size.0,
                case.size.1,
                0,
                case.layer_stride,
            );
            assert_eq!(map, expected, "case {index}");
        }
    }

    /// The level and layer offsets come from the resource blocks, not from the
    /// view format.
    #[test]
    fn clear_zs_region_places_the_level_by_the_resource_blocks() {
        let layout = ResourceLayout {
            width0: 16,
            height0: 16,
            depth0: 1,
            array_size: 2,
            target: 2, // TEXTURE_2D
            block_width: 4,
            block_height: 4,
            block_size: 8,
        };
        let mut expected = [0x5a; 640];
        expected[288] = 0xc3;
        let mut map = [0x5a; 640];
        clear_zs_region(
            &mut map,
            &layout,
            PIPE_FORMAT_S8_UINT,
            1,
            1,
            1,
            PIPE_CLEAR_STENCIL,
            0.0,
            0xc3,
            0,
            0,
            1,
            1,
        );
        assert_eq!(map, expected);
    }
}
