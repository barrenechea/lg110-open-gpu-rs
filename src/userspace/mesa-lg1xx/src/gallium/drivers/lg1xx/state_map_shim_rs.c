/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "lg1xx_state_map.h"

#include "lg1xx_rs.h"
#include "util/u_debug.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

_Static_assert(sizeof(struct lg1xx_draw_state) == 128 * 4,
               "the Rust entries take the state as 128 dwords");

static bool
option_on(const char *name)
{
   return lg1xx_rs_cb_gate_on(getenv(name));
}

static bool
option_on_by_default(const char *name)
{
   const char *v = getenv(name);

   return !(v && v[0] == '0');
}

static bool
option_starts_with_one(const char *name)
{
   const char *v = getenv(name);

   return v && v[0] == '1';
}

static int
tile_unify(void)
{
   const char *v = getenv("LG1XX_TILE_PERM_UNIFY");

   if (v && strcmp(v, "readback") == 0)
      return 2;
   if (v && strcmp(v, "off") == 0)
      return 3;
   return 1;
}

static struct lg1xx_rs_pitch_gates
pitch_gates(void)
{
   return (struct lg1xx_rs_pitch_gates) {
      .srd_pitch_pow2 = option_starts_with_one("LG1XX_SRD_PITCH_POW2"),
      .pitch_unify = lg1xx_pitch_unify_enabled(),
      .pitch_min64 = option_on("LG1XX_PITCH_MIN64"),
      .srd_pitch_align = option_on("LG1XX_SRD_PITCH_ALIGN"),
      .pad_256 = option_on("LG1XX_PAD_256"),
   };
}

static struct lg1xx_rs_tile_gates
tile_gates(void)
{
   return (struct lg1xx_rs_tile_gates) {
      .xy_swap = lg1xx_tile_xy_swap(),
      .macro_swap = lg1xx_tile_macro_swap(),
      .unify = tile_unify(),
   };
}

static struct lg1xx_rs_cb_gates
cb_gates(void)
{
   return (struct lg1xx_rs_cb_gates) {
      .pitch_unify = lg1xx_pitch_unify_enabled(),
      .pitch_min64 = option_on("LG1XX_PITCH_MIN64"),
      .size_derive = option_on_by_default("LG1XX_SIZE_DERIVE"),
      .s23_const = option_on("LG1XX_S23_CONST"),
      .slot_parity = option_on("LG1XX_SLOT_PARITY"),
      .stride_truth = option_on("LG1XX_STRIDE_TRUTH"),
      .pack_wh_legacy = option_on("LG1XX_PACK_WH_LEGACY"),
      .cb_geom_hw49 = option_on("LG1XX_CB_GEOM_HW49"),
      .pad_256 = option_on("LG1XX_PAD_256"),
      .cb_geom_derive = option_on("LG1XX_CB_GEOM_DERIVE"),
      .viewport_derive = option_on("LG1XX_VIEWPORT_DERIVE"),
      .rb_swap_fix = lg1xx_rb_swap_fix(),
   };
}

static struct lg1xx_rs_apply_gates
apply_gates(void)
{
   const char *offscreen = getenv("LG1XX_CB_OFFSCREEN_SURF");
   const char *linear = getenv("LG1XX_CB_DISPLAY_LINEAR");
   const char *s10 = getenv("LG1XX_TEST_S10");
   const char *slot96 = getenv("LG1XX_TEST_SLOT96_VAL");
   struct lg1xx_rs_apply_gates gates = {
      .slot86_reset = option_on("LG1XX_SLOT86_RESET"),
      .test_slot68_bit11 = option_on("LG1XX_TEST_SLOT68_BIT11"),
      .spi_input_map = option_on("LG1XX_SPI_INPUT_MAP"),
      .fs_head_legacy = option_on("LG1XX_FS_HEAD_LEGACY"),
      .fs_head_raise_only = option_on("LG1XX_FS_HEAD_RAISE_ONLY"),
      .fs_head_from_carriers = option_on("LG1XX_FS_HEAD_FROM_CARRIERS"),
      .slot96_from_attrs = option_on("LG1XX_SLOT96_FROM_ATTRS"),
      .slot32_legacy = option_on("LG1XX_SLOT32_LEGACY"),
      .cb_offscreen_surf = !(offscreen && strcmp(offscreen, "0") == 0),
      .present_linear_cb = option_on("LG1XX_PRESENT_LINEAR_CB"),
      .slot21_22_legacy = option_on("LG1XX_SLOT21_22_LEGACY"),
      .test_ia_s45_arena = option_on("LG1XX_TEST_IA_S45_ARENA"),
      .rt_num_bits = debug_get_bool_option("LG1XX_RT_NUM_BITS", true),
      .clear_ia_bit22 = option_on("LG1XX_TEST_CLEAR_IA_BIT22"),
      .rt_blend_slots = option_on("LG1XX_RT_BLEND_SLOTS"),
      .rt_cb_srd_slots = option_on("LG1XX_RT_CB_SRD_SLOTS"),
      .attr_table_on = option_on("LG1XX_ATTR_TABLE"),
      .attr_table_retired = option_on("LG1XX_ATTR_TABLE_RETIRED"),
      .has_test_s10 = s10 && s10[0],
      .has_test_slot96_val = slot96 && slot96[0],
   };

   if (gates.has_test_s10)
      gates.test_s10 = (uint32_t)strtoull(s10, NULL, 0);
   if (gates.has_test_slot96_val)
      gates.test_slot96_val = (uint32_t)strtoul(slot96, NULL, 0);
   if (linear && linear[0])
      gates.cb_display_linear = linear[0] == '2' ? 2 : 1;
   return gates;
}

/* Returns the base mask option and reports the first address it cuts. */
static bool
srd_base_mask(uint64_t base_va)
{
   static bool warned_dirty = false;

   if (!option_on("LG1XX_SRD_BASE_MASK"))
      return false;
   if ((base_va >> 40) && !warned_dirty) {
      warned_dirty = true;
      fprintf(stderr, "[lg1xx-reject] srd-base-dirty va=0x%llx "
              "(base_hi masked to 8 bits)\n",
              (unsigned long long)base_va);
   }
   return true;
}

/* Prints slots 49 and 38 as they are before the later cb_surface writes. */
static void
pack_wh_trace(const struct lg1xx_pipe_fb_cbuf *cb)
{
   if (!option_on("LG1XX_TRACE"))
      return;

   const uint32_t pitch = cb->pitch ? cb->pitch : 0x400;
   const uint32_t width = cb->width ? cb->width : 256;
   const uint32_t height = cb->height ? cb->height : 256;
   const bool legacy = option_on("LG1XX_PACK_WH_LEGACY");
   const bool from_pitch = option_on("LG1XX_STRIDE_TRUTH") || !legacy;
   const uint32_t slot38 = ((from_pitch ? pitch >> 2 : height) & 0xffffu) << 16;

   fprintf(stderr, "[dbg-packwh] slot49=0x%08x slot38=0x%08x pack=%s\n",
           lg1xx_state_map_pack_wh(width, height), slot38,
           legacy ? "legacy" : "new");
}

void
lg1xx_state_map_vbo_srd(const struct lg1xx_pipe_vbo *vbo, uint32_t out_srd[4])
{
   lg1xx_rs_map_vbo_srd(vbo, srd_base_mask(vbo->base_va), out_srd);
}

void
lg1xx_state_map_cb_srd(const struct lg1xx_pipe_fb_cbuf *cb, uint32_t out_srd[2])
{
   lg1xx_rs_map_cb_srd(cb, lg1xx_rb_swap_fix(), out_srd);
}

uint32_t
lg1xx_image_srd_pitch(uint32_t width)
{
   const struct lg1xx_rs_pitch_gates pitch = pitch_gates();

   return lg1xx_rs_map_image_srd_pitch(width, &pitch);
}

bool
lg1xx_pitch_unify_enabled(void)
{
   return option_on_by_default("LG1XX_PITCH_UNIFY");
}

uint32_t
lg1xx_pitch_uni_el(uint32_t width, uint32_t stride_bytes)
{
   return lg1xx_rs_map_pitch_uni_el(width, stride_bytes,
                                    option_on("LG1XX_PITCH_MIN64"));
}

bool
lg1xx_tile_xy_swap(void)
{
   return option_on("LG1XX_TILE_XY_SWAP");
}

bool
lg1xx_tile_macro_swap(void)
{
   return option_on("LG1XX_TILE_MACRO_SWAP");
}

uint32_t
lg1xx_tile_perm(uint32_t x, uint32_t y)
{
   const struct lg1xx_rs_tile_gates tile = tile_gates();

   return lg1xx_rs_map_tile_perm(x, y, &tile);
}

uint32_t
lg1xx_tile_perm_linear(uint32_t x, uint32_t y)
{
   const struct lg1xx_rs_tile_gates tile = tile_gates();

   return lg1xx_rs_map_tile_perm_linear(x, y, &tile);
}

uint64_t
lg1xx_tile_addr(uint32_t x, uint32_t y, uint32_t P, bool linear_order)
{
   const struct lg1xx_rs_tile_gates tile = tile_gates();

   return lg1xx_rs_map_tile_addr(x, y, P, linear_order, &tile);
}

void
lg1xx_tile_perm_trace(const char *who)
{
   static bool done;

   if (done)
      return;
   done = true;
   if (option_on("LG1XX_TRACE"))
      fprintf(stderr, "[dbg-tileperm] %s macro=%s xy=%s unify=%d\n", who ? who : "?",
              lg1xx_tile_macro_swap() ? "swap" : "normal",
              lg1xx_tile_xy_swap() ? "xy_swap" : "normal",
              tile_unify());
}

bool
lg1xx_detile_rgba8(const void *src, uint64_t src_bytes, unsigned w, unsigned h,
                   void *dst)
{
   return lg1xx_detile_rgba8_pitch(src, src_bytes, w, h, lg1xx_image_srd_pitch(w),
                                   dst);
}

bool
lg1xx_detile_rgba8_pitch(const void *src, uint64_t src_bytes, unsigned w, unsigned h,
                         uint32_t pitch_el, void *dst)
{
   if (!src || !dst || !w || !h || (w & 3u) || !pitch_el)
      return false;
   lg1xx_tile_perm_trace("readback-detile");

   const struct lg1xx_rs_tile_gates tile = tile_gates();

   return lg1xx_rs_map_detile_rgba8_pitch(src, src_bytes, w, h, pitch_el, dst, &tile);
}

void
lg1xx_state_map_image_srd_ex(uint64_t base_va, uint32_t width, uint32_t height,
                             uint32_t depth, uint32_t pitch_el,
                             uint32_t data_format, uint32_t num_format,
                             uint32_t last_level, uint32_t dst_sel,
                             uint32_t tiled, uint32_t out_srd[8])
{
   const struct lg1xx_rs_pitch_gates pitch = pitch_gates();

   (void)depth;
   lg1xx_rs_map_image_srd_ex(base_va, width, height, pitch_el, data_format, num_format,
                             last_level, dst_sel, tiled, &pitch, out_srd);
}

void
lg1xx_state_map_image_srd_swz(uint64_t base_va, uint32_t width, uint32_t height,
                              uint32_t depth, uint32_t pitch,
                              uint32_t data_format, uint32_t num_format,
                              uint32_t last_level, uint32_t dst_sel,
                              uint32_t out_srd[8])
{
   (void)pitch;
   lg1xx_state_map_image_srd_ex(base_va, width, height, depth, 0, data_format,
                                num_format, last_level, dst_sel, 1, out_srd);
}

void
lg1xx_state_map_image_srd(uint64_t base_va, uint32_t width, uint32_t height,
                          uint32_t depth, uint32_t pitch,
                          uint32_t data_format, uint32_t num_format,
                          uint32_t last_level, uint32_t out_srd[8])
{
   lg1xx_state_map_image_srd_swz(base_va, width, height, depth, pitch, data_format,
                                 num_format, last_level, LG1XX_IMG_DST_SEL_XYZW,
                                 out_srd);
}

void
lg1xx_state_map_image_srd_pow2pad(uint32_t out_srd[8], uint32_t pad)
{
   lg1xx_rs_map_image_srd_pow2pad(out_srd, pad);
}

void
lg1xx_state_map_image_srd_level(uint32_t out_srd[8], uint32_t first_level,
                                uint32_t last_level_abs)
{
   lg1xx_rs_map_image_srd_level(out_srd, first_level, last_level_abs,
                                option_starts_with_one("LG1XX_SRD_BASE_LEVEL"));
}

void
lg1xx_state_map_sampler_srd(uint32_t wrap_s, uint32_t wrap_t, uint32_t wrap_r,
                            uint32_t filter, float min_lod, float max_lod,
                            uint32_t mip_filter_bits, uint32_t out_srd[4])
{
   (void)min_lod;
   (void)max_lod;
   lg1xx_rs_map_sampler_srd(wrap_s, wrap_t, wrap_r, filter, mip_filter_bits, out_srd);
}

uint32_t
lg1xx_state_map_wrap_closed(uint32_t pipe_wrap)
{
   return lg1xx_rs_map_wrap_closed(pipe_wrap);
}

uint32_t
lg1xx_state_map_border_closed(float r, float g, float b, float a)
{
   return lg1xx_rs_map_border_closed(r, g, b, a);
}

uint32_t
lg1xx_state_map_dst_sel_closed(uint32_t sel_x, uint32_t sel_y,
                               uint32_t sel_z, uint32_t sel_w)
{
   return lg1xx_rs_map_dst_sel_closed(sel_x, sel_y, sel_z, sel_w);
}

void
lg1xx_state_map_image_srd_closed(uint64_t base_va, uint32_t width, uint32_t height,
                                 uint32_t pitch_el, uint32_t dfmt, uint32_t nfmt,
                                 uint32_t closed_res11, uint32_t closed_res12,
                                 uint32_t closed_res0xbc,
                                 uint32_t base_level_in, uint32_t last_level_in,
                                 uint32_t sel_x, uint32_t sel_y, uint32_t sel_z,
                                 uint32_t sel_w, uint32_t mtype, uint32_t out_srd[8])
{
   lg1xx_rs_map_image_srd_closed(base_va, width, height, pitch_el, dfmt, nfmt,
                                 closed_res11, closed_res12, closed_res0xbc,
                                 base_level_in, last_level_in, sel_x, sel_y, sel_z,
                                 sel_w, mtype, out_srd);
}

void
lg1xx_state_map_sampler_srd_closed(uint32_t wrap_s, uint32_t wrap_t, uint32_t wrap_r,
                                   uint32_t min_linear, uint32_t mag_linear,
                                   uint32_t mip_nonzero, uint32_t max_anisotropy,
                                   uint32_t depth_compare,
                                   float min_lod, float max_lod, float lod_bias,
                                   float border_r, float border_g,
                                   float border_b, float border_a,
                                   uint32_t out_srd[4])
{
   lg1xx_rs_map_sampler_srd_closed(wrap_s, wrap_t, wrap_r, min_linear, mag_linear,
                                   mip_nonzero, max_anisotropy, depth_compare, min_lod,
                                   max_lod, lod_bias, border_r, border_g, border_b,
                                   border_a, out_srd);
}

void
lg1xx_state_map_texbuf_srd(uint64_t base_va, uint32_t stride,
                           uint32_t num_records, uint32_t srd_format,
                           uint32_t out_srd[4])
{
   lg1xx_rs_map_texbuf_srd(base_va, stride, num_records, srd_format,
                           srd_base_mask(base_va), out_srd);
}

void
lg1xx_state_map_viewport_floats(const struct lg1xx_pipe_viewport *vp, uint32_t out[4])
{
   lg1xx_rs_map_viewport_floats(vp, out);
}

void
lg1xx_state_map_set_user_data(struct lg1xx_draw_state *s, unsigned shader, unsigned i,
                              uint64_t va)
{
   lg1xx_rs_map_set_user_data(s->slots, shader, i, va);
}

int
lg1xx_state_map_fill_const_stage(struct lg1xx_pipe_const *out, uint8_t *dst,
                                 uint64_t dst_va, const struct lg1xx_const_src *src,
                                 unsigned shader)
{
   const uint8_t *data;
   uint32_t size;

   memset(out, 0, sizeof(*out));
   if (!dst || !src)
      return -1;

   data = src->buffer ? src->buffer : src->user_buffer;
   if (!data)
      return -1;

   size = lg1xx_rs_map_const_record(out, dst_va, src->buffer_size, shader);
   memcpy(dst, data + src->buffer_offset, size);
   return 0;
}

int
lg1xx_state_map_fill_const(struct lg1xx_pipe_const *out, uint8_t *dst, uint64_t dst_va,
                           const struct lg1xx_const_src *src)
{
   return lg1xx_state_map_fill_const_stage(out, dst, dst_va, src, 0);
}

void
lg1xx_state_map_apply(struct lg1xx_draw_state *out, const struct lg1xx_map_input *in)
{
   if (in->cbuf && in->cbuf->base_va)
      pack_wh_trace(in->cbuf);

   const struct lg1xx_rs_cb_gates cb = cb_gates();
   const struct lg1xx_rs_apply_gates gates = apply_gates();

   lg1xx_rs_map_apply(out->slots, in, &cb, &gates);
}

void
lg1xx_state_map_zbuf_srd(const struct lg1xx_pipe_fb_zbuf *zb, uint32_t out_srd[2])
{
   lg1xx_rs_map_zbuf_srd(zb, out_srd);
}

void
lg1xx_state_map_apply_dsa(struct lg1xx_draw_state *out,
                          const struct lg1xx_pipe_depth_stencil *dsa,
                          const struct lg1xx_pipe_fb_zbuf *zbuf)
{
   lg1xx_rs_map_apply_dsa(out->slots, dsa, zbuf);
}

void
lg1xx_state_map_apply_rast(struct lg1xx_draw_state *out,
                           const struct lg1xx_pipe_rasterizer *rast)
{
   lg1xx_rs_map_apply_rast(out->slots, rast);
}

bool
lg1xx_blend_is_identity(const struct lg1xx_pipe_blend *blend)
{
   return lg1xx_rs_map_blend_is_identity(blend);
}

void
lg1xx_state_map_apply_blend(struct lg1xx_draw_state *out,
                            const struct lg1xx_pipe_blend *blend)
{
   lg1xx_rs_map_apply_blend(out->slots, blend);
}

const uint32_t lg1xx_clear_fs_text[LG1XX_CLEAR_FS_NUM_DWORDS] = {
   0xd8010003, 0xd8010102, 0xd8010201, 0xd8010300, 0xf000180f, 0x00010203,
   0xe0000001,
};

const uint32_t lg1xx_draw1_vs_tex[LG1XX_DRAW1_VS_TEX_NUM_DWORDS] = {
   0xd8010501, 0xd8010403, 0xe80ca001, 0x00008100, 0xe8100009, 0x02000103,
   0xe8111008, 0x02000290, 0xe8145001, 0x02000002, 0xd8019001, 0xe8145001,
   0x01000001, 0xd8010603, 0xf00008cf, 0x03030201, 0xe000000c, 0xd8018001,
   0xe80ca001, 0x00008100, 0xe8100009, 0x01000301, 0xd8018002, 0xe80ca001,
   0x00008200, 0xe8100009, 0x02000302, 0xd801f204, 0xd8018003, 0xf000020f,
   0x04030201, 0xe0000001,
};

const uint32_t lg1xx_draw1_fs_tex[LG1XX_DRAW1_FS_TEX_NUM_DWORDS] = {
   0xd400097c, 0xc9080603, 0x00000000, 0xc9000602, 0x00000030, 0xde000202,
   0xde010203, 0xe000000c, 0xf4800f00, 0x00080002, 0xe000000c, 0xf000180f,
   0x03020100, 0xe0000001,
};

const uint32_t lg1xx_draw1_fs_tex_mubuf[LG1XX_DRAW1_FS_TEX_MUBUF_NUM_DWORDS] = {
   0xd400097c, 0xc9000602, 0x00000000, 0xde000202, 0xde010203, 0xd400ff04,
   0x437f0000, 0xe8105001, 0x02000402, 0xe8105001, 0x03000403, 0xe8148001,
   0x02000002, 0xe8148001, 0x03000003, 0xe8112008, 0x03000388, 0xe8119009,
   0x02000302, 0xe000000c, 0xf8200003, 0x80000202, 0xe000000c, 0xf000180f,
   0x05040302, 0xe0000001,
};

const uint32_t lg1xx_draw2_vs_tex[LG1XX_DRAW2_VS_TEX_NUM_DWORDS] = {
   0xc9000802, 0x00000000, 0xe8119081, 0x00000a00, 0xd801f202, 0xd8018003,
   0xe000000c, 0xf8200001, 0x80000000, 0xe000000c, 0xf00008cf, 0x02030100,
   0xe000000c, 0xe81c1001, 0x00f0f000, 0xe81c1001, 0x01f0f001, 0xf000020f,
   0x00000100, 0xe0000001,
};

const uint32_t lg1xx_draw2_vs_fixed[LG1XX_DRAW2_VS_FIXED_NUM_DWORDS] = {
   0xd801f301, 0xd801f202, 0xe80ca001, 0x00008200, 0xe8100009, 0x01000201,
   0xe80ca001, 0x00008400, 0xe8100009, 0x01000201, 0xe80ca001, 0x00008500,
   0xe8100009, 0x01000201, 0xd801f303, 0xe80ca001, 0x00008100, 0xe8100009,
   0x03000203, 0xe80ca001, 0x00008200, 0xe8100009, 0x03000203, 0xe80ca001,
   0x00008400, 0xe8100009, 0x03000203, 0xd9010300, 0xd8018003, 0xf00008cf,
   0x02030100, 0xe000000c, 0xe81c1001, 0x00f0f000, 0xe81c1001, 0x01f0f001,
   0xf000020f, 0x00000100, 0xe0000001,
};

const uint32_t lg1xx_draw2_fs_tex[LG1XX_DRAW2_FS_TEX_NUM_DWORDS] = {
   0xd4017e04, 0xd4077e7e, 0xd400097c, 0xc9080603, 0x00000000, 0xc9000602,
   0x00000030, 0xdc000002, 0xdc010003, 0xdd000102, 0xdd010103, 0xa6047efe,
   0xe000000c, 0xd4008010, 0xd4007e10, 0xd400ff7e, 0xf000f000, 0xf4800f00,
   0x00080002, 0xd400ff7e, 0x0f000f00, 0xf4800f00, 0x00080002, 0xd400ff7e,
   0x00f000f0, 0xf4800f00, 0x00080002, 0xd400ff7e, 0x000f000f, 0xf4800f00,
   0x00080002, 0xd400107e, 0xe000000c, 0xf000180f, 0x03020100, 0xe0000001,
};

void
lg1xx_state_map_set_clear_color(struct lg1xx_draw_state *s,
                                const struct lg1xx_pipe_clear *c)
{
   lg1xx_rs_map_set_clear_color(s->slots, c);
}

uint32_t
lg1xx_state_map_pack_wh(uint32_t width, uint32_t height)
{
   return lg1xx_rs_map_pack_wh(width, height, option_on("LG1XX_PACK_WH_LEGACY"),
                               option_on("LG1XX_CB_GEOM_HW49"));
}

void
lg1xx_state_map_cb_surface(struct lg1xx_draw_state *s,
                           const struct lg1xx_pipe_fb_cbuf *cb)
{
   const struct lg1xx_rs_cb_gates gates = cb_gates();

   pack_wh_trace(cb);
   lg1xx_rs_map_cb_surface(s->slots, cb, &gates);
}

void
lg1xx_state_map_apply_clear(struct lg1xx_draw_state *out,
                            const struct lg1xx_map_input *in)
{
   const struct lg1xx_rs_cb_gates cb = cb_gates();

   if ((in->flags & LG1XX_MAP_X11) && in->cbuf && in->cbuf->base_va)
      pack_wh_trace(in->cbuf);
   lg1xx_rs_map_apply_clear(out->slots, in, &cb,
                            option_on("LG1XX_TEST_CLEAR_IA_BIT22"));
}

bool
lg1xx_multidraw_enabled(const char *opt)
{
   return lg1xx_rs_cb_gate_on(opt);
}

unsigned
lg1xx_draw_segment_count(unsigned num_draws, bool enabled)
{
   return lg1xx_rs_map_draw_segment_count(num_draws, enabled);
}
