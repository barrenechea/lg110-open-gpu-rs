use std::error::Error;
use std::process::Command;

use super::super::{
    ARENA_SHIM, READBACK_SHIM, STATE_MAP_SHIM, STATE_SHIM, SURFACE_SHIM, TEXTURE_SHIM,
};
use super::{TARGET, mesa};
use crate::parity::MESA_BUILD;
use crate::{Paths, capture_stdout};

// No symbol tells these C files from their shims, so Mesa must not hold their objects.
const C_ONLY_UNITS: [&str; 3] = ["lg1xx_arena", "lg1xx_state", "lg1xx_state_map"];
const ARENA_CALLS: &[&str] = &[
    "lg1xx_rs_arena_rebase_imported",
    "lg1xx_rs_arena_write_shader",
    "lg1xx_rs_arena_write_shader_desc",
    "lg1xx_rs_arena_write_vbo_descs",
    "lg1xx_rs_vs_srd_allattr_chain",
];
const READBACK_CALLS: &[&str] = &[
    "lg1xx_rs_cb_gate_on",
    "lg1xx_rs_cb_read_parse_dw",
    "lg1xx_rs_cb_scan",
];
const STATE_CALLS: &[&str] = &[
    "lg1xx_rs_cb_gate_on",
    "lg1xx_rs_draw_state_build_draw1",
    "lg1xx_rs_draw_state_build_draw2_tex",
    "lg1xx_rs_draw_state_emit",
    "lg1xx_rs_draw_state_emit_ib",
    "lg1xx_rs_draw_state_emit_ib_dual",
    "lg1xx_rs_draw_state_emit_ib_dual_tex",
    "lg1xx_rs_draw_state_init",
    "lg1xx_rs_draw_state_set_desc_table",
    "lg1xx_rs_draw_state_set_draw1",
    "lg1xx_rs_draw_state_set_event_va",
    "lg1xx_rs_draw_state_set_initiator",
    "lg1xx_rs_draw_state_set_va",
    "lg1xx_rs_draw_state_set_vertex_count",
    "lg1xx_rs_draw_state_set_x11_patches",
];
const STATE_MAP_CALLS: &[&str] = &[
    "lg1xx_rs_cb_gate_on",
    "lg1xx_rs_map_apply",
    "lg1xx_rs_map_apply_blend",
    "lg1xx_rs_map_apply_clear",
    "lg1xx_rs_map_apply_dsa",
    "lg1xx_rs_map_apply_rast",
    "lg1xx_rs_map_blend_is_identity",
    "lg1xx_rs_map_border_closed",
    "lg1xx_rs_map_cb_srd",
    "lg1xx_rs_map_cb_surface",
    "lg1xx_rs_map_const_record",
    "lg1xx_rs_map_detile_rgba8_pitch",
    "lg1xx_rs_map_draw_segment_count",
    "lg1xx_rs_map_dst_sel_closed",
    "lg1xx_rs_map_image_srd_closed",
    "lg1xx_rs_map_image_srd_ex",
    "lg1xx_rs_map_image_srd_level",
    "lg1xx_rs_map_image_srd_pitch",
    "lg1xx_rs_map_image_srd_pow2pad",
    "lg1xx_rs_map_pack_wh",
    "lg1xx_rs_map_pitch_uni_el",
    "lg1xx_rs_map_sampler_srd",
    "lg1xx_rs_map_sampler_srd_closed",
    "lg1xx_rs_map_set_clear_color",
    "lg1xx_rs_map_set_user_data",
    "lg1xx_rs_map_texbuf_srd",
    "lg1xx_rs_map_tile_addr",
    "lg1xx_rs_map_tile_perm",
    "lg1xx_rs_map_tile_perm_linear",
    "lg1xx_rs_map_vbo_srd",
    "lg1xx_rs_map_viewport_floats",
    "lg1xx_rs_map_wrap_closed",
    "lg1xx_rs_map_zbuf_srd",
];
const SURFACE_CALLS: &[&str] = &[
    "lg1xx_rs_clear_zs_region_strided",
    "lg1xx_rs_mip_generate_layer",
    "lg1xx_rs_resource_level_layer_stride",
    "lg1xx_rs_resource_level_offset",
];
const TEXTURE_CALLS: &[&str] = &[
    "lg1xx_rs_texture_filter",
    "lg1xx_rs_texture_format_mapped",
    "lg1xx_rs_texture_format_spec_note",
    "lg1xx_rs_texture_image_format",
    "lg1xx_rs_texture_last_level",
    "lg1xx_rs_texture_mip_filter_word2",
    "lg1xx_rs_texture_pow2_pad",
    "lg1xx_rs_texture_srd_format",
    "lg1xx_rs_texture_wrap",
    "lg1xx_rs_texture_xy_filter_word2",
];

/// Fails unless Mesa's shim object calls each Rust helper.
fn check_shim(paths: &Paths, shim: &str, calls: &[&str]) -> Result<(), Box<dyn Error>> {
    let object = paths
        .repo
        .join(MESA_BUILD)
        .join(mesa::driver_shim_object(shim));
    let mut nm = Command::new(TARGET.nm(paths));
    nm.arg("--undefined-only").arg(&object);
    let listing = String::from_utf8(capture_stdout(nm)?)?;
    for &call in calls {
        if !listing
            .lines()
            .any(|line| line.split_whitespace().last() == Some(call))
        {
            return Err(format!("{} does not call {call}", object.display()).into());
        }
    }
    Ok(())
}

/// Checks that Mesa builds the driver shims in place of their C files.
pub(super) fn check(paths: &Paths) -> Result<(), Box<dyn Error>> {
    for unit in C_ONLY_UNITS {
        let object = paths
            .repo
            .join(MESA_BUILD)
            .join(mesa::driver_shim_object(unit));
        if object.exists() {
            return Err(format!("Mesa also builds the C file: {}", object.display()).into());
        }
    }
    check_shim(paths, ARENA_SHIM, ARENA_CALLS)?;
    check_shim(paths, READBACK_SHIM, READBACK_CALLS)?;
    check_shim(paths, STATE_SHIM, STATE_CALLS)?;
    check_shim(paths, STATE_MAP_SHIM, STATE_MAP_CALLS)?;
    check_shim(paths, SURFACE_SHIM, SURFACE_CALLS)?;
    check_shim(paths, TEXTURE_SHIM, TEXTURE_CALLS)
}
