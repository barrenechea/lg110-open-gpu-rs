#include "lg1xx_state.h"
#include "lg1xx_state_map.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define COUNT(array) (sizeof(array) / sizeof((array)[0]))
#define GUARD 4
#define VA 0xabcd000112345678ull

static const char *const options[] = {
   "LG1XX_CLEAR_DBCTRL", "LG1XX_PAD_256", "LG1XX_PACK_WH_LEGACY",
   "LG1XX_CB_GEOM_HW49", "LG1XX_PITCH_UNIFY", "LG1XX_PITCH_MIN64",
};
static const char *const texts[] = { NULL, "", "0", "1", "0x", "yes" };

static uint32_t swap_fix = 1;

uint32_t
lg1xx_rb_swap_fix(void)
{
   return swap_fix;
}

static void
set_option(const char *name, const char *value)
{
   if (value)
      setenv(name, value, 1);
   else
      unsetenv(name);
}

static void
reset_options(void)
{
   for (unsigned i = 0; i < COUNT(options); i++)
      unsetenv(options[i]);
   swap_fix = 1;
}

static uint32_t words[GUARD + LG1XX_IB_DWORDS_DUAL + GUARD];
static struct lg1xx_draw_state *const state = (void *)&words[GUARD];

static uint32_t *
dirty(void)
{
   memset(words, 0xa5, sizeof(words));
   return &words[GUARD];
}

static void
print_words(unsigned count)
{
   printf(":");
   for (unsigned i = 0; i < GUARD + count + GUARD; i++)
      printf(" %x", words[i]);
   printf("\n");
}

static void
print_state(void)
{
   print_words(LG1XX_STATE_SLOTS);
}

static void
setters(void)
{
   static const uint32_t prims[] = { 0, 4, 63 };
   static const uint32_t numbers[] = { 0, 0xffffffff };
   static const uint32_t slots[] = { 0, 20, 126 };

   dirty();
   lg1xx_draw_state_init(state);
   printf("case init");
   print_state();
   for (unsigned p = 0; p < COUNT(prims); p++)
      for (unsigned attrs = 0; attrs < 4; attrs++)
         for (unsigned varying = 0; varying < 3; varying++)
            for (unsigned t = 0; t < COUNT(texts); t++) {
               dirty();
               set_option("LG1XX_TEST_CLEAR_IA_BIT22", texts[t]);
               lg1xx_draw_state_set_initiator(state, prims[p], attrs, varying);
               printf("case initiator %u %u %u %u", prims[p], attrs, varying, t);
               print_state();
            }
   unsetenv("LG1XX_TEST_CLEAR_IA_BIT22");
   for (unsigned i = 0; i < COUNT(numbers); i++) {
      dirty();
      lg1xx_draw_state_set_vertex_count(state, numbers[i]);
      printf("case vertex_count %u", i);
      print_state();
      dirty();
      lg1xx_draw_state_set_viewport(state, numbers[i]);
      printf("case viewport %u", i);
      print_state();
   }
   for (unsigned i = 0; i < COUNT(slots); i++) {
      dirty();
      lg1xx_draw_state_set_va(state, slots[i], VA);
      printf("case va %u", slots[i]);
      print_state();
   }
   dirty();
   lg1xx_draw_state_set_cb_base_va(state, VA);
   printf("case cb_base_va");
   print_state();
   for (unsigned i = 0; i < 4; i++) {
      dirty();
      lg1xx_draw_state_set_event_va(state, i & 1 ? VA : 0, i & 2 ? VA + 1 : 0);
      printf("case event_va %u", i);
      print_state();
   }
   for (unsigned i = 0; i < 2; i++) {
      dirty();
      lg1xx_draw_state_set_desc_table(state, i ? UINT64_MAX - 0x100 : VA);
      printf("case desc_table %u", i);
      print_state();
   }
   dirty();
   lg1xx_draw_state_set_x11_patches(state, VA);
   printf("case x11_patches");
   print_state();
}

static struct lg1xx_draw1_params
base_params(uint32_t width, uint32_t height, uint32_t pitch)
{
   struct lg1xx_draw1_params p;

   memset(&p, 0, sizeof(p));
   p.clear_r = 0.25f;
   p.clear_g = 0.5f;
   p.clear_b = 0.75f;
   p.clear_a = 1.0f;
   p.cb_va = 0x120000000ull;
   p.vs_va = 0x105000000ull;
   p.fs_va = 0x105004000ull;
   p.arena_va = 0x104000000ull;
   p.cb_width = width;
   p.cb_height = height;
   p.cb_pitch = pitch;
   p.cb_srd_format = 0x00a10000;
   return p;
}

static void
draw1(const char *name, unsigned number, const struct lg1xx_draw1_params *p)
{
   dirty();
   lg1xx_draw_state_build_draw1(state, p);
   printf("case draw1 %s %u", name, number);
   print_state();
}

static void
draw1_fields(void)
{
   static const uint32_t sizes[] = {
      0, 1, 210, 256, 800, 0xffff, 0x10100, 0xffffffff,
   };
   static const uint32_t pitches[] = { 4, 1024, 0x10004 };
   static const uint32_t colors[] = { 0x7fc01234, 0x7f801234, 0x80000000, 0x7f800000 };
   static const uint64_t vas[] = { 0, VA, UINT64_MAX - 0x100 };
   const struct lg1xx_draw1_params base = base_params(800, 600, 0);
   struct lg1xx_draw1_params p = base;
   struct lg1xx_pipe_fb_zbuf zbuf;

   draw1("base", 0, &p);
#define FIELD(field, values)                                  \
   for (unsigned i = 0; i < COUNT(values); i++) {             \
      p = base;                                               \
      p.field = values[i];                                    \
      draw1(#field, i, &p);                                   \
   }
   FIELD(cb_va, vas)
   FIELD(vs_va, vas)
   FIELD(fs_va, vas)
   FIELD(arena_va, vas)
   FIELD(cb_width, sizes)
   FIELD(cb_height, sizes)
   FIELD(cb_pitch, pitches)
#undef FIELD
   p = base;
   p.is_offscreen = 1;
   draw1("is_offscreen", 0, &p);
   p = base;
   p.cb_srd_format = 0;
   draw1("cb_srd_format", 0, &p);
   p = base;
   p.zbuf = &zbuf;
   for (unsigned i = 0; i < 2; i++) {
      memset(&zbuf, 0, sizeof(zbuf));
      zbuf.base_va = i ? VA : 0;
      zbuf.srd_format = 0x25000000;
      draw1("zbuf", i, &p);
   }
   for (unsigned i = 0; i < 3; i++) {
      p = base;
      p.scissor_enable = i != 0;
      p.scissor_min_x = i == 2 ? 0x4001 : 11;
      p.scissor_max_x = i == 2 ? 0x5002 : 12;
      p.scissor_min_y = i == 2 ? 0x6003 : 13;
      p.scissor_max_y = i == 2 ? 0xffff : 14;
      draw1("scissor", i, &p);
   }
   for (unsigned i = 0; i < 4; i++) {
      p = base;
      memcpy(&p.clear_r, &colors[i], 4);
      memcpy(&p.clear_g, &colors[(i + 1) % 4], 4);
      memcpy(&p.clear_b, &colors[(i + 2) % 4], 4);
      memcpy(&p.clear_a, &colors[(i + 3) % 4], 4);
      draw1("color", i, &p);
   }
}

static void
fill_draw2(struct lg1xx_draw_state *draw2)
{
   for (unsigned i = 0; i < LG1XX_STATE_SLOTS; i++)
      draw2->slots[i] = 0xd2000000 + i;
}

static void
draw1_options(void)
{
   static const uint32_t sizes[][3] = {
      { 32, 16, 0 }, { 800, 600, 0 }, { 800, 600, 4 }, { 0, 0, 0 },
   };
   struct lg1xx_draw_state draw2;

   fill_draw2(&draw2);
   for (unsigned mask = 0; mask < 1u << COUNT(options); mask++) {
      for (unsigned i = 0; i < COUNT(options); i++)
         set_option(options[i], mask & 1u << i ? "1" : "0");
      for (swap_fix = 0; swap_fix < 3; swap_fix++)
         for (unsigned i = 0; i < 2 * COUNT(sizes); i++) {
            const uint32_t *size = sizes[i / 2];
            struct lg1xx_draw1_params p = base_params(size[0], size[1], size[2]);

            p.is_offscreen = i & 1;
            dirty();
            lg1xx_draw_state_build_draw1(state, &p);
            printf("case options %u %u %u", mask, swap_fix, i);
            print_state();
            if (i < 2) {
               unsigned count = lg1xx_draw_state_emit_ib_dual_tex(
                  &draw2, &p, dirty(), LG1XX_IB_DWORDS_DUAL);
               printf("case options_dual_tex %u %u %u %u", mask, swap_fix, i, count);
               print_words(LG1XX_IB_DWORDS_DUAL);
            }
         }
   }
   reset_options();
}

static void
option_texts(void)
{
   const struct lg1xx_draw1_params p = base_params(20, 16, 0);

   for (unsigned i = 0; i < COUNT(options); i++) {
      if (!strcmp(options[i], "LG1XX_PAD_256"))
         setenv("LG1XX_PITCH_UNIFY", "0", 1);
      if (!strcmp(options[i], "LG1XX_CB_GEOM_HW49"))
         setenv("LG1XX_PACK_WH_LEGACY", "1", 1);
      for (unsigned t = 0; t < COUNT(texts); t++) {
         set_option(options[i], texts[t]);
         dirty();
         lg1xx_draw_state_build_draw1(state, &p);
         printf("case text %s %u", options[i], t);
         print_state();
      }
      reset_options();
   }
}

static void
emitters(void)
{
   static const unsigned lengths[] = {
      LG1XX_DRAW_PKG_DWORDS, LG1XX_IB_DWORDS, LG1XX_IB_DWORDS_DUAL, LG1XX_IB_DWORDS_DUAL,
   };
   const struct lg1xx_draw1_params p = base_params(800, 600, 0);
   struct lg1xx_draw_state draw2;

   fill_draw2(&draw2);
   for (unsigned i = 0; i < COUNT(lengths); i++) {
      const unsigned limits[] = { 0, lengths[i] - 1, lengths[i], lengths[i] + 1 };

      for (unsigned l = 0; l < COUNT(limits); l++) {
         uint32_t *out = dirty();
         unsigned count;

         if (i == 0)
            count = lg1xx_draw_state_emit(&draw2, out, limits[l]);
         else if (i == 1)
            count = lg1xx_draw_state_emit_ib(&draw2, out, limits[l]);
         else if (i == 2)
            count = lg1xx_draw_state_emit_ib_dual(&draw2, 1, 2, 3, 4, out, limits[l]);
         else
            count = lg1xx_draw_state_emit_ib_dual_tex(&draw2, &p, out, limits[l]);
         printf("case emit %u %u %u", i, l, count);
         print_words(LG1XX_IB_DWORDS_DUAL);
      }
   }
}

static void
addresses(void)
{
   static const uint32_t vertex_counts[] = { 0, 1, 6, 0xffffffff };
   struct lg1xx_draw2_tex_params p;
   struct lg1xx_draw_state draw2;

   fill_draw2(&draw2);
   for (unsigned mask = 0; mask < 16; mask++) {
      const uint64_t arena = mask & 1 ? VA : 0;
      const uint64_t vs = mask & 2 ? VA + 0x100000001ull : 0;
      const uint64_t fs = mask & 4 ? VA + 0x200000002ull : 0;
      const uint64_t cb = mask & 8 ? VA + 0x300000003ull : 0;

      for (unsigned dbctrl = 0; dbctrl < 2; dbctrl++) {
         unsigned count;

         set_option("LG1XX_CLEAR_DBCTRL", dbctrl ? "1" : NULL);
         dirty();
         lg1xx_draw_state_set_draw1(state, arena, vs, fs, cb);
         printf("case set_draw1 %u %u", mask, dbctrl);
         print_state();
         count = lg1xx_draw_state_emit_ib_dual(&draw2, arena, vs, fs, cb, dirty(),
                                               LG1XX_IB_DWORDS_DUAL);
         printf("case dual %u %u %u", mask, dbctrl, count);
         print_words(LG1XX_IB_DWORDS_DUAL);
      }
      reset_options();
      p = (struct lg1xx_draw2_tex_params) { cb, vs, fs, arena, 6 };
      dirty();
      lg1xx_draw_state_build_draw2_tex(state, &p);
      printf("case draw2_tex %u", mask);
      print_state();
   }
   for (unsigned i = 0; i < COUNT(vertex_counts); i++) {
      p.vertex_count = vertex_counts[i];
      dirty();
      lg1xx_draw_state_build_draw2_tex(state, &p);
      printf("case vertices %u", i);
      print_state();
   }
}

int
main(void)
{
   setters();
   draw1_fields();
   draw1_options();
   option_texts();
   emitters();
   addresses();
   return 0;
}
