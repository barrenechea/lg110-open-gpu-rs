use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::OVERLAY_DIR;
use super::{NO_EXTRA_FLAGS, RUST_SIDE_SYMBOL, TARGET, check_side, compile, record_command, shims};
use crate::parity::DRV_DIR;
use crate::{Paths, capture_stdout};

pub(super) const WRAP_FLAG: &str = "-Wl,--wrap=lg1xx_surface_level_offset,--wrap=lg1xx_surface_level_layer_stride,\
     --wrap=lg1xx_surface_clear_zs_region_strided,--wrap=lg1xx_surface_mip_generate_layer,--wrap=usleep,\
     --wrap=lg1xx_texture_format_mapped,--wrap=lg1xx_texture_format_spec_note,\
     --wrap=lg1xx_texture_image_format,--wrap=lg1xx_texture_srd_format,--wrap=lg1xx_texture_wrap,\
     --wrap=lg1xx_texture_filter,--wrap=lg1xx_texture_last_level,\
     --wrap=lg1xx_texture_mip_filter_word2,--wrap=lg1xx_texture_xy_filter_word2,\
     --wrap=lg1xx_texture_pow2_pad,--wrap=lg1xx_cb_read,--wrap=lg1xx_cb_read_gated";
const C_SYMBOLS: [&str; 3] = [
    "lg1xx_surface_c_side",
    "lg1xx_tex_format_specs",
    "lg1xx_cb_read_impl",
];

struct Run {
    mode: &'static str,
    env: &'static [(&'static str, &'static str)],
    ib: Option<usize>,
    calls: &'static [&'static str],
}

impl Run {
    fn label(&self) -> String {
        if self.env.is_empty() {
            return "default".into();
        }
        let names: Vec<&str> = self.env.iter().map(|(name, _)| *name).collect();
        names.join(" ")
    }
}

const ARENA_ROUTE_CALLS: &[&str] = &[
    "layout_arena_224 0x3000ca800",
    "layout_arena_232 0xf3000000f1",
    "layout_arena_240 0x3000cac00",
    "layout_arena_248 0x5300000051",
    "layout_arena_5888 0x200003000c0000",
    "layout_arena_5896 0x5f22c00001000",
    "layout_arena_5904 0x200003000c0008",
    "layout_arena_5920 0x200003000c0010",
    "layout_arena_5936 0x200003000c0018",
    "layout_arena_5944 0x6f3ac00000fe8",
    "layout_arena_10240 0xf5000002f5000001",
    "layout_arena_10248 0xf5000003",
    "layout_arena_11264 0x0",
    "layout_arena_11280 0x5500000655000005",
    "layout_arena_va 0x3000c8000",
    "layout_arena_hash 0xf6e10897e380c7a9",
];

const RUNS: [Run; 32] = [
    Run {
        mode: "layout-texture",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0xfdc04e6ccd91ef11",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_CLOSED_SRD", "1")],
        ib: None,
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0x872f382fb874d032",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_SAMP_FILTER", "0")],
        ib: None,
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0xa4ff44e8ed778671",
            "layout_tex_filter_1 0x1",
            "layout_tex_filter_1 0x1",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_DRAW1_TEX", "1"), ("LG1XX_TRACE", "1")],
        ib: Some(144),
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0x3d294d9ce3ae7034",
            "layout_state_draw1_vs 0x5f7a880166774b81",
            "layout_state_draw1_fs 0x8ca806d4140d282e",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mapped_84 0x1",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_DRAW1_TEX_MUBUF", "1")],
        ib: Some(144),
        calls: &[
            "layout_state_arena 0xba3ad845cdeb015e",
            "layout_state_draw1_vs 0x5f7a880166774b81",
            "layout_state_draw1_fs 0x798f0c438541dbf7",
            "layout_tex_srd_84 0x50fac",
        ],
    },
    Run {
        mode: "layout-texture-z16",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_1 0x2000",
            "layout_offset_1 0x2000",
            "layout_state_arena 0x276a5b0bbf3f3a46",
            "layout_tex_image_269 0x1500000000",
            "layout_tex_image_269 0x1500000000",
            "layout_tex_image_269 0x1500000000",
            "layout_tex_image_269 0x1500000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-texture-depth",
        env: &[("LG1XX_TRACE", "1"), ("LG1XX_SAMP_FILTER", "0")],
        ib: None,
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0x9ef6a0a9b4d04105",
            "layout_tex_filter_2 0x0",
            "layout_tex_filter_2 0x0",
            "layout_tex_image_277 0xa00000000",
            "layout_tex_image_277 0xa00000000",
            "layout_tex_image_277 0xa00000000",
            "layout_tex_image_277 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mapped_277 0x0",
            "layout_tex_mip_filter_2 0x0",
            "layout_tex_mip_filter_2 0x0",
            "layout_tex_note_277 0x38221e8f76c6c268",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_0 0x0",
            "layout_tex_wrap_0 0x0",
            "layout_tex_wrap_0 0x0",
            "layout_tex_wrap_0 0x0",
            "layout_tex_wrap_0 0x0",
            "layout_tex_wrap_0 0x0",
        ],
    },
    Run {
        mode: "layout-clear-level",
        env: &[],
        ib: None,
        calls: &[
            "layout_clear_size 0x8000",
            "layout_clear_level 0x1",
            "layout_clear_layers 0x100000001",
            "layout_clear_stride 0x0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff1b",
            "layout_clear_hash 0x4834ea148a433985",
        ],
    },
    Run {
        mode: "layout-clear-padded",
        env: &[("LG1XX_PAD_256", "1")],
        ib: None,
        calls: &[
            "layout_clear_size 0x8000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x1",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x4000",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0x3e1e0287c60c42a5",
        ],
    },
    Run {
        mode: "layout-clear-tiled",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        ib: None,
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x4000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffffc3",
            "layout_clear_hash 0xef421c58dd578325",
        ],
    },
    Run {
        mode: "layout-clear-tiled-merge",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1"), ("MALLOC_PERTURB_", "165")],
        ib: None,
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x4000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0x69b9dc8cfdbda325",
        ],
    },
    Run {
        mode: "layout-clear-tiled-view",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        ib: None,
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x3000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0xc0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0xe46c960454bda325",
        ],
    },
    Run {
        mode: "layout-clear-narrow",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        ib: None,
        calls: &[
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x8000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffffc3",
            "layout_clear_hash 0x4c6fe72894978325",
        ],
    },
    Run {
        mode: "layout-mipmap",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_1 0xc000",
            "layout_offset_0 0x0",
            "layout_offset_2 0xf000",
            "layout_offset_1 0xc000",
            "layout_stride_1 0xc00",
            "layout_stride_2 0x300",
            "layout_mip_size 0x10000",
            "layout_mip_src 0x4000",
            "layout_mip_src_stride 0x100",
            "layout_mip_src_extent 0x3000000040",
            "layout_mip_dst 0xcc00",
            "layout_mip_dst_stride 0x60",
            "layout_mip_dst_extent 0x1800000020",
            "layout_mip_format 0x15a",
            "layout_mip_size 0x10000",
            "layout_mip_src 0x8000",
            "layout_mip_src_stride 0x100",
            "layout_mip_src_extent 0x3000000040",
            "layout_mip_dst 0xd800",
            "layout_mip_dst_stride 0x60",
            "layout_mip_dst_extent 0x1800000020",
            "layout_mip_format 0x15a",
            "layout_mip_result 0x1",
            "layout_mip_size 0x10000",
            "layout_mip_src 0xcc00",
            "layout_mip_src_stride 0x60",
            "layout_mip_src_extent 0x1800000020",
            "layout_mip_dst 0xf300",
            "layout_mip_dst_stride 0x30",
            "layout_mip_dst_extent 0xc00000010",
            "layout_mip_format 0x15a",
            "layout_mip_size 0x10000",
            "layout_mip_src 0xd800",
            "layout_mip_src_stride 0x60",
            "layout_mip_src_extent 0x1800000020",
            "layout_mip_dst 0xf600",
            "layout_mip_dst_stride 0x30",
            "layout_mip_dst_extent 0xc00000010",
            "layout_mip_format 0x15a",
            "layout_mip_result 0x1",
            "layout_mip_hash 0xba875c6e8050aee5",
        ],
    },
    Run {
        mode: "layout-mipmap-integer",
        env: &[],
        ib: None,
        calls: &[
            "layout_mip_result 0x0",
            "layout_mip_result 0x0",
            "layout_mip_hash 0xa2cde04e37602325",
        ],
    },
    Run {
        mode: "layout-mipmap-2x1",
        env: &[],
        ib: None,
        calls: &[
            "layout_mip_result 0x0",
            "layout_mip_result 0x0",
            "layout_mip_hash 0xa2cde04e37602325",
        ],
    },
    Run {
        mode: "layout-access-subdata",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xee56d155b87f4625",
        ],
    },
    Run {
        mode: "layout-access-map",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_1 0x6000",
            "layout_access_stride 0x80",
            "layout_access_layer_stride 0x800",
            "layout_offset_3 0x7e00",
            "layout_access_stride 0x20",
            "layout_access_layer_stride 0x80",
            "layout_offset_0 0x0",
            "layout_access_stride 0x140",
            "layout_access_layer_stride 0x2800",
            "layout_offset_0 0x0",
            "layout_access_stride 0x3fc",
            "layout_access_layer_stride 0x3fc",
            "layout_access_buffer_at 0x5",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xbfeb8d626d55db65",
        ],
    },
    Run {
        mode: "layout-access-copy",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_access_small_hash 0xd9543c3a30b6c69d",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xa6f0fe2006496ead",
        ],
    },
    Run {
        mode: "layout-access-buffer",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_0 0x0",
            "layout_access_buffer 0x9a2bc2e0958581c1",
            "layout_access_sleeps 0x4b",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x74a1aac385fae3e1",
        ],
    },
    Run {
        mode: "layout-access-blit",
        env: &[],
        ib: None,
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_1 0x6000",
            "layout_offset_0 0x0",
            "layout_offset_1 0x6000",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_access_small_hash 0x93580133dc6ebe1d",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x42b313397406bded",
        ],
    },
    Run {
        mode: "layout-access-refuse",
        env: &[],
        ib: None,
        calls: &[
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x68e013c3ce050da5",
        ],
    },
    Run {
        mode: "layout-readback",
        env: &[("LG1XX_NO_SUBMIT", "0"), ("LG1XX_CLEAR_READBACK", "1")],
        ib: None,
        calls: &[
            "layout_read_nonzero 0x10000",
            "layout_read_total 0x10000",
            "layout_read_elapsed 0xc8",
            "layout_read_flags 0x7",
            "layout_read_nonzero 0x0",
            "layout_read_total 0x10000",
            "layout_read_elapsed 0x0",
            "layout_read_flags 0x3",
        ],
    },
    Run {
        mode: "layout-readback",
        env: &[("LG1XX_NO_SUBMIT", "0"), ("LG1XX_CB_READ", "1")],
        ib: None,
        calls: &[
            "layout_read_nonzero 0x10000",
            "layout_read_total 0x10000",
            "layout_read_elapsed 0xc8",
            "layout_read_flags 0x7",
        ],
    },
    Run {
        mode: "layout-arena",
        env: &[],
        ib: Some(144),
        calls: ARENA_ROUTE_CALLS,
    },
    Run {
        mode: "layout-arena",
        env: &[("LG1XX_VS_SRD_SGPR_ALLATTR", "0")],
        ib: None,
        calls: &[
            "layout_arena_224 0x3000ca800",
            "layout_arena_232 0xf3000000f1",
            "layout_arena_240 0x3000cac00",
            "layout_arena_248 0x5300000051",
            "layout_arena_5888 0x200003000c0000",
            "layout_arena_5896 0x5f22c00001000",
            "layout_arena_5904 0x200003000c0008",
            "layout_arena_5920 0x200003000c0010",
            "layout_arena_5936 0x0",
            "layout_arena_5944 0x0",
            "layout_arena_10240 0xf5000002f5000001",
            "layout_arena_10248 0xf5000003",
            "layout_arena_11264 0x0",
            "layout_arena_11280 0x5500000655000005",
            "layout_arena_va 0x3000c8000",
            "layout_arena_hash 0x320391ed5ecf375d",
        ],
    },
    Run {
        mode: "layout-arena-import",
        env: &[],
        ib: None,
        calls: &[
            "layout_arena_224 0x1000cbc00",
            "layout_arena_232 0x76c90bcbd891921a",
            "layout_arena_240 0xb337ff2d1500857c",
            "layout_arena_248 0xefa6f28f516f78de",
            "layout_arena_5888 0x200003000c0000",
            "layout_arena_5896 0x5f22c00001000",
            "layout_arena_5904 0x200003000c0008",
            "layout_arena_5920 0x200003000c0010",
            "layout_arena_5936 0x200003000c0018",
            "layout_arena_5944 0x6f3ac00000fe8",
            "layout_arena_10240 0xc8f863b12ac0ea00",
            "layout_arena_10248 0x5675713672fdd62",
            "layout_arena_11264 0x0",
            "layout_arena_11280 0x794ffb75db1881c4",
            "layout_arena_va 0x3000c8000",
            "layout_arena_hash 0x19f588fa51081bdf",
        ],
    },
    Run {
        mode: "layout-arena-quad",
        env: &[("LG1XX_DRAW2_TEX", "1")],
        ib: Some(144),
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_arena_224 0x0",
            "layout_arena_232 0x0",
            "layout_arena_240 0x0",
            "layout_arena_248 0x0",
            "layout_arena_5888 0x8000105008000",
            "layout_arena_5896 0x5f22c00004000",
            "layout_arena_5904 0x0",
            "layout_arena_5920 0x0",
            "layout_arena_5936 0x0",
            "layout_arena_5944 0x0",
            "layout_arena_10240 0x0",
            "layout_arena_10248 0x0",
            "layout_arena_11264 0x8000105008000",
            "layout_arena_11280 0x0",
            "layout_arena_va 0x3000c8000",
            "layout_arena_hash 0xfdc04e6ccd91ef11",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_DRAW2_TEX", "1"), ("LG1XX_DRAW2_DUAL", "1")],
        ib: Some(272),
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0xfdc04e6ccd91ef11",
            "layout_state_draw2_vs 0x5d0b44cefd054190",
            "layout_state_draw2_fs 0xe915c2412d9909d3",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_pow2_pad_3 0x1",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-arena",
        env: &[("LG1XX_WITH_DUAL", "1")],
        ib: Some(272),
        calls: ARENA_ROUTE_CALLS,
    },
    Run {
        mode: "layout-texture-swizzle",
        env: &[
            ("LG1XX_DRAW2_TEX", "1"),
            ("LG1XX_DRAW2_VS_FIXED", "1"),
            ("LG1XX_CAP_TEXTURE_SWIZZLE", "1"),
            ("LG1XX_SRD_BASE_LEVEL", "1"),
            ("LG1XX_SRD_POW2PAD", "0"),
        ],
        ib: Some(144),
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_state_arena 0x70de9dedf71aafbc",
            "layout_state_draw2_vs 0x714d82323d99263",
            "layout_state_draw2_fs 0xe915c2412d9909d3",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_image_84 0xa00000000",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_last_level_66307 0x2",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_mip_filter_1 0x8000000",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_3 0x3",
            "layout_tex_wrap_4 0x4",
            "layout_tex_wrap_4 0x4",
            "layout_tex_xy_filter_1 0x400000",
            "layout_tex_xy_filter_1 0x400000",
        ],
    },
    Run {
        mode: "layout-state",
        env: &[("LG1XX_MULTIDRAW", "1"), ("LG1XX_WITH_X11", "1")],
        ib: Some(144),
        calls: &[
            "layout_state_arena 0x7dddd540b7ab0483",
            "layout_state_ib 0x8b70ec358ae78ec7",
            "layout_state_read_stride 0x190",
            "layout_state_read 0xaf95a1d01808b40",
            "layout_state_read_stride 0x190",
            "layout_state_read_no_stride 0xaf95a1d01808b40",
            "layout_state_present 0x67e00904f109b1a1",
        ],
    },
];

/// Compiles the route driver and the C definitions of the shim functions.
pub(super) fn compile_objects(
    paths: &Paths,
    flags: &[String],
    sources: &Path,
    objects: &Path,
) -> Result<(PathBuf, [PathBuf; 6]), Box<dyn Error>> {
    let build = |name: &str, body: &str| -> Result<PathBuf, Box<dyn Error>> {
        let source = sources.join(name);
        let object = objects.join(name).with_extension("o");
        fs::write(&source, body).map_err(|err| format!("{}: {err}", source.display()))?;
        compile(paths, TARGET, flags, NO_EXTRA_FLAGS, &source, &object)?;
        Ok(object)
    };
    let build_reference = |name: &str| -> Result<PathBuf, Box<dyn Error>> {
        let source = paths.repo.join(OVERLAY_DIR).join(DRV_DIR).join(name);
        let object = objects.join(name).with_extension("o");
        compile(paths, TARGET, flags, NO_EXTRA_FLAGS, &source, &object)?;
        Ok(object)
    };
    Ok((
        build("winsys_layout.c", include_str!("../../winsys_layout.c"))?,
        [
            build("winsys_layout_c.c", include_str!("../../winsys_layout_c.c"))?,
            build_reference("lg1xx_texture.c")?,
            build_reference("lg1xx_readback.c")?,
            build_reference("lg1xx_arena.c")?,
            build_reference("lg1xx_state.c")?,
            build_reference("lg1xx_state_map.c")?,
        ],
    ))
}

/// Compares the texture calls sorted, and the other calls in call order within each
/// group of helpers. C leaves the order between the offset and stride helpers open in the
/// depth clear, and between the texture calls in one argument list.
fn check_calls(record: &str, expected: &[&str]) -> Result<(), String> {
    let mut calls: Vec<&str> = record
        .lines()
        .filter_map(|line| line.strip_prefix("obs "))
        .filter(|call| call.starts_with("layout_"))
        .collect();
    calls.sort_by_key(|call| {
        (
            if call.starts_with("layout_tex_") {
                *call
            } else {
                ""
            },
            call.starts_with("layout_clear_") || call.starts_with("layout_mip_"),
            call.starts_with("layout_stride_"),
        )
    });
    if calls != expected {
        return Err(format!("expected calls {expected:?}, got {calls:?}"));
    }
    Ok(())
}

/// Runs one route and returns its record and the path of its IB dump.
fn run_route(
    paths: &Paths,
    work: &Path,
    binary: &Path,
    run: &Run,
) -> Result<(String, PathBuf), Box<dyn Error>> {
    let (mut command, record) = record_command(paths, TARGET, work, binary, run.mode)?;
    let dump = if run.ib.is_some() {
        let dump = record.with_extension("ib");
        if dump.exists() {
            fs::remove_file(&dump)?;
        }
        dump
    } else {
        PathBuf::from("/dev/null")
    };
    command
        .env("LG1XX_NO_SUBMIT", "1")
        .env("LG1XX_IB_DUMP_FILE", &dump)
        .envs(run.env.iter().copied());
    capture_stdout(command)?;
    let text = fs::read_to_string(&record).map_err(|e| format!("{}: {e}", record.display()))?;
    Ok((text, dump))
}

fn read_ib(dump: &Path, dwords: usize) -> Result<String, String> {
    let ib = fs::read_to_string(dump).map_err(|e| format!("{}: {e}", dump.display()))?;
    let lines = ib.lines().count();
    if lines != dwords {
        return Err(format!("expected {dwords} IB dwords, got {lines}"));
    }
    Ok(ib)
}

fn compare_ibs(c: &str, rust: &str) -> Result<(), String> {
    if c == rust {
        return Ok(());
    }
    let lines = c.lines().zip(rust.lines()).find(|(c, rust)| c != rust);
    Err(format!("the IBs differ, first C and Mesa line: {lines:?}"))
}

pub(super) fn run(paths: &Paths, work: &Path, c: &Path, rust: &Path) -> Result<(), Box<dyn Error>> {
    for symbol in C_SYMBOLS {
        check_side(paths, TARGET, c, symbol, RUST_SIDE_SYMBOL)?;
        check_side(paths, TARGET, rust, RUST_SIDE_SYMBOL, symbol)?;
    }
    shims::check(paths)?;
    let mut errors = Vec::new();
    for run in &RUNS {
        let mut dumps = Vec::new();
        for binary in [c, rust] {
            let route = format!("{} {} {}", binary.display(), run.mode, run.label());
            let (record, dump) = match run_route(paths, work, binary, run) {
                Ok(outputs) => outputs,
                Err(err) => {
                    errors.push(format!("{route}: {err}"));
                    continue;
                }
            };
            if let Err(err) = check_calls(&record, run.calls) {
                errors.push(format!("{route}: {err}"));
            }
            if let Some(dwords) = run.ib {
                match read_ib(&dump, dwords) {
                    Ok(ib) => dumps.push(ib),
                    Err(err) => errors.push(format!("{route}: {err}")),
                }
            }
        }
        if let [c_ib, rust_ib] = &dumps[..]
            && let Err(err) = compare_ibs(c_ib, rust_ib)
        {
            errors.push(format!("{} {}: {err}", run.mode, run.label()));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    eprintln!(
        "winsys-difftest: Gallium mip layout, mip downscale, depth clear, texture access, texture mapping, color buffer readback, arena calls, draw packets and state map match on LoongArch ({} routes)",
        RUNS.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_calls_keeps_the_order_within_a_helper() {
        let record = "ioctl CREATE x\nobs layout_tex_wrap_4 0x4\nobs layout_clear_size 0x8\n\
                      obs layout_tex_wrap_2 0x2\nobs layout_stride_0 0x2\n\
                      obs layout_offset_1 0x4\n\
                      obs other 0x9\nobs layout_offset_0 0x0\n";
        let calls = [
            "layout_offset_1 0x4",
            "layout_offset_0 0x0",
            "layout_stride_0 0x2",
            "layout_clear_size 0x8",
            "layout_tex_wrap_2 0x2",
            "layout_tex_wrap_4 0x4",
        ];
        check_calls(record, &calls).unwrap();
        for (at, other) in [(0, calls[1]), (5, "layout_tex_wrap_4 0x2")] {
            let mut wrong = calls;
            wrong[at] = other;
            assert!(check_calls(record, &wrong).is_err());
        }
        let mut swapped = calls;
        swapped.swap(0, 1);
        assert!(check_calls(record, &swapped).is_err());
        assert!(check_calls(record, &calls[..5]).is_err());
        assert!(check_calls("", &calls).is_err());
    }
}
