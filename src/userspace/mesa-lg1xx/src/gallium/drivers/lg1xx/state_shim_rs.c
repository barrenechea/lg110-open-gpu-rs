/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "lg1xx_state.h"

#include "lg1xx_rs.h"
#include "lg1xx_state_map.h"

#include <stdlib.h>

_Static_assert(sizeof(struct lg1xx_draw_state) == 128 * 4,
               "the Rust entries take the state as 128 dwords");

static struct lg1xx_rs_draw1_gates
draw1_gates(void)
{
   return (struct lg1xx_rs_draw1_gates) {
      .rb_swap_fix = lg1xx_rb_swap_fix(),
      .clear_dbctrl = lg1xx_rs_cb_gate_on(getenv("LG1XX_CLEAR_DBCTRL")),
      .pad_256 = lg1xx_rs_cb_gate_on(getenv("LG1XX_PAD_256")),
      .pack_wh_legacy = lg1xx_rs_cb_gate_on(getenv("LG1XX_PACK_WH_LEGACY")),
      .cb_geom_hw49 = lg1xx_rs_cb_gate_on(getenv("LG1XX_CB_GEOM_HW49")),
      .pitch_unify = lg1xx_pitch_unify_enabled(),
      .pitch_min64 = lg1xx_rs_cb_gate_on(getenv("LG1XX_PITCH_MIN64")),
   };
}

static struct lg1xx_rs_draw1_params
draw1_params(const struct lg1xx_draw1_params *p)
{
   return (struct lg1xx_rs_draw1_params) {
      .clear_r = p->clear_r,
      .clear_g = p->clear_g,
      .clear_b = p->clear_b,
      .clear_a = p->clear_a,
      .cb_va = p->cb_va,
      .vs_va = p->vs_va,
      .fs_va = p->fs_va,
      .arena_va = p->arena_va,
      .cb_width = p->cb_width,
      .cb_height = p->cb_height,
      .cb_pitch = p->cb_pitch,
      .is_offscreen = p->is_offscreen,
      .zbuf_va = p->zbuf ? p->zbuf->base_va : 0,
      .zbuf_srd_format = p->zbuf ? p->zbuf->srd_format : 0,
      .scissor_min_x = p->scissor_min_x,
      .scissor_max_x = p->scissor_max_x,
      .scissor_min_y = p->scissor_min_y,
      .scissor_max_y = p->scissor_max_y,
      .scissor_enable = p->scissor_enable,
      .cb_srd_format = p->cb_srd_format,
   };
}

void
lg1xx_draw_state_init(struct lg1xx_draw_state *s)
{
   lg1xx_rs_draw_state_init(s->slots);
}

void
lg1xx_draw_state_set_initiator(struct lg1xx_draw_state *s, unsigned prim,
                               unsigned num_attrs, unsigned varying)
{
   lg1xx_rs_draw_state_set_initiator(
      s->slots, prim, num_attrs, varying,
      lg1xx_rs_cb_gate_on(getenv("LG1XX_TEST_CLEAR_IA_BIT22")));
}

void
lg1xx_draw_state_set_vertex_count(struct lg1xx_draw_state *s, unsigned n)
{
   lg1xx_rs_draw_state_set_vertex_count(s->slots, n);
}

void
lg1xx_draw_state_set_cb_base_va(struct lg1xx_draw_state *s, uint64_t va)
{
   lg1xx_draw_state_set_va(s, LG1XX_SLOT_CB_BASE_LO, va);
}

void
lg1xx_draw_state_set_viewport(struct lg1xx_draw_state *s, uint32_t v)
{
   s->slots[LG1XX_SLOT_VIEWPORT] = v;
}

void
lg1xx_draw_state_set_va(struct lg1xx_draw_state *s, unsigned lo_slot, uint64_t va)
{
   lg1xx_rs_draw_state_set_va(s->slots, lo_slot, va);
}

void
lg1xx_draw_state_set_desc_table(struct lg1xx_draw_state *s, uint64_t arena_va)
{
   lg1xx_rs_draw_state_set_desc_table(s->slots, arena_va);
}

void
lg1xx_draw_state_set_event_va(struct lg1xx_draw_state *s, uint64_t va1, uint64_t va2)
{
   lg1xx_rs_draw_state_set_event_va(s->slots, va1, va2);
}

void
lg1xx_draw_state_set_x11_patches(struct lg1xx_draw_state *s, uint64_t cb_va)
{
   lg1xx_rs_draw_state_set_x11_patches(s->slots, cb_va);
}

unsigned
lg1xx_draw_state_emit(const struct lg1xx_draw_state *s, uint32_t *out, unsigned max_dw)
{
   return lg1xx_rs_draw_state_emit(s->slots, out, max_dw);
}

unsigned
lg1xx_draw_state_emit_ib(const struct lg1xx_draw_state *s, uint32_t *out,
                         unsigned max_dw)
{
   return lg1xx_rs_draw_state_emit_ib(s->slots, out, max_dw);
}

void
lg1xx_draw_state_build_draw1(struct lg1xx_draw_state *s,
                             const struct lg1xx_draw1_params *p)
{
   const struct lg1xx_rs_draw1_params params = draw1_params(p);
   const struct lg1xx_rs_draw1_gates gates = draw1_gates();

   lg1xx_rs_draw_state_build_draw1(s->slots, &params, &gates);
}

unsigned
lg1xx_draw_state_emit_ib_dual(const struct lg1xx_draw_state *draw2, uint64_t arena_va,
                              uint64_t event1_va, uint64_t event2_va, uint64_t cb_va,
                              uint32_t *out, unsigned max_dw)
{
   const struct lg1xx_rs_draw1_gates gates = draw1_gates();

   return lg1xx_rs_draw_state_emit_ib_dual(draw2->slots, arena_va, event1_va,
                                           event2_va, cb_va, out, max_dw, &gates);
}

unsigned
lg1xx_draw_state_emit_ib_dual_tex(const struct lg1xx_draw_state *draw2,
                                  const struct lg1xx_draw1_params *draw1,
                                  uint32_t *out, unsigned max_dw)
{
   const struct lg1xx_rs_draw1_params params = draw1_params(draw1);
   const struct lg1xx_rs_draw1_gates gates = draw1_gates();

   return lg1xx_rs_draw_state_emit_ib_dual_tex(draw2->slots, &params, out, max_dw,
                                               &gates);
}

void
lg1xx_draw_state_set_draw1(struct lg1xx_draw_state *s, uint64_t arena_va,
                           uint64_t event1_va, uint64_t event2_va, uint64_t cb_va)
{
   const struct lg1xx_rs_draw1_gates gates = draw1_gates();

   lg1xx_rs_draw_state_set_draw1(s->slots, arena_va, event1_va, event2_va, cb_va,
                                 &gates);
}

void
lg1xx_draw_state_build_draw2_tex(struct lg1xx_draw_state *s,
                                 const struct lg1xx_draw2_tex_params *p)
{
   lg1xx_rs_draw_state_build_draw2_tex(s->slots, p->cb_va, p->vs_va, p->fs_va,
                                       p->arena_va, p->vertex_count,
                                       lg1xx_rb_swap_fix());
}
