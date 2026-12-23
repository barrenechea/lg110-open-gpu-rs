#include "lg1xx_state_map.h"

#include <inttypes.h>
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <unistd.h>

#define COUNT(array) (sizeof(array) / sizeof((array)[0]))
#define PICK(array) ((array)[random32() % COUNT(array)])
#define CASE(...) (put("case " __VA_ARGS__), finish())
#define GUARD 4
#define TAIL_BYTES (1u << 16)
#define VA 0xabcd000112345678ull

static const char *const switches[] = {
   "LG1XX_SRD_BASE_MASK", "LG1XX_SRD_PITCH_ALIGN", "LG1XX_PAD_256", "LG1XX_PITCH_MIN64",
   "LG1XX_TILE_XY_SWAP", "LG1XX_TILE_MACRO_SWAP", "LG1XX_TRACE", "LG1XX_ATTR_TABLE_RETIRED",
   "LG1XX_ATTR_TABLE", "LG1XX_SLOT86_RESET", "LG1XX_TEST_SLOT68_BIT11",
   "LG1XX_SPI_INPUT_MAP", "LG1XX_FS_HEAD_LEGACY", "LG1XX_FS_HEAD_RAISE_ONLY",
   "LG1XX_FS_HEAD_FROM_CARRIERS", "LG1XX_SLOT96_FROM_ATTRS", "LG1XX_SLOT_PARITY",
   "LG1XX_SLOT32_LEGACY", "LG1XX_PRESENT_LINEAR_CB", "LG1XX_SLOT21_22_LEGACY",
   "LG1XX_TEST_IA_S45_ARENA", "LG1XX_RT_BLEND_SLOTS", "LG1XX_RT_CB_SRD_SLOTS",
   "LG1XX_PACK_WH_LEGACY", "LG1XX_CB_GEOM_HW49", "LG1XX_S23_CONST", "LG1XX_STRIDE_TRUTH",
   "LG1XX_CB_GEOM_DERIVE", "LG1XX_VIEWPORT_DERIVE", "LG1XX_PITCH_UNIFY",
   "LG1XX_SIZE_DERIVE", "LG1XX_SRD_PITCH_POW2", "LG1XX_SRD_BASE_LEVEL",
   "LG1XX_CB_OFFSCREEN_SURF", "LG1XX_RT_NUM_BITS", "LG1XX_TEST_CLEAR_IA_BIT22",
   "LG1XX_MULTIDRAW",
};
static const char *const switch_texts[] = { NULL, "", "0", "1", "0x", "1x", "false", "2" };
static const char *const unify_texts[] = {
   NULL, "", "present", "readback", "off", "Readback", "OFF", "offx", "0",
};
static const char *const number_texts[] = {
   NULL, "", "0", "0x3f800000", "010", "-1", "0x100000007", "0x10000000000000001", "12abc",
   "abc", " 7",
};
static const char *const display_texts[] = { NULL, "", "0", "1", "0x", "yes", "2", "2x" };
static const struct {
   const char *option;
   const char *const *texts;
   unsigned count;
} specials[] = {
   { "LG1XX_TILE_PERM_UNIFY", unify_texts, COUNT(unify_texts) },
   { "LG1XX_TEST_S10", number_texts, COUNT(number_texts) },
   { "LG1XX_TEST_SLOT96_VAL", number_texts, COUNT(number_texts) },
   { "LG1XX_CB_DISPLAY_LINEAR", display_texts, COUNT(display_texts) },
};

static uint32_t swap_fix = 1;
static uint8_t *source_end, *targets_end, *inputs_end;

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
   for (unsigned i = 0; i < COUNT(switches); i++)
      unsetenv(switches[i]);
   for (unsigned i = 0; i < COUNT(specials); i++)
      unsetenv(specials[i].option);
   swap_fix = 1;
}

static char line[8192];
static size_t used;

static void __attribute__((format(printf, 1, 2)))
put(const char *format, ...)
{
   va_list args;

   va_start(args, format);
   used += (size_t)vsnprintf(line + used, sizeof(line) - used, format, args);
   va_end(args);
   if (used >= sizeof(line) - 1)
      exit(2);
}

static void
finish(void)
{
   put("\n");
   fputs(line, stdout);
   used = 0;
}

static void
result_number(uint64_t number)
{
   put("result %" PRIx64, number);
   finish();
}

static uint32_t words[GUARD + LG1XX_STATE_SLOTS + GUARD];
static struct lg1xx_draw_state *const state = (void *)&words[GUARD];

static uint32_t *
dirty(uint32_t pattern)
{
   for (unsigned i = 0; i < COUNT(words); i++)
      words[i] = (i + 1) * 0x9e3779b9u ^ pattern;
   return &words[GUARD];
}

static void
result_words(unsigned count)
{
   put("result");
   for (unsigned i = 0; i < GUARD + count + GUARD; i++)
      put(" %x", words[i]);
   finish();
}

static void
result_state(void)
{
   result_words(LG1XX_STATE_SLOTS);
}

static uint64_t
hash(const uint8_t *bytes, size_t count)
{
   uint64_t value = 0xcbf29ce484222325ull;

   for (size_t i = 0; i < count; i++)
      value = (value ^ bytes[i]) * 0x100000001b3ull;
   return value;
}

static uint32_t
random32(void)
{
   static uint64_t seed = 0x9e3779b97f4a7c15ull;

   seed ^= seed >> 12;
   seed ^= seed << 25;
   seed ^= seed >> 27;
   return (uint32_t)((seed * 0x2545f4914f6cdd1dull) >> 32);
}

static uint32_t
number(void)
{
   const uint32_t kind = random32() % 3;
   const uint32_t value = random32();

   return kind == 0 ? 0 : kind == 1 ? value % 64 : value;
}

static uint32_t
dimension(void)
{
   static const uint32_t edges[] = {
      0, 1, 16, 20, 210, 256, 600, 800, 0x2000, 0x2001, 0x4000, 0x4001, 0x8001, 0xffff,
      0x10100, UINT32_MAX,
   };

   return random32() % 4 ? PICK(edges) : random32();
}

static uint64_t
address(void)
{
   const uint64_t high = random32();
   const uint64_t low = random32();

   return random32() % 3 ? high << 32 | low : 0;
}

static float
real(void)
{
   static const float edges[] = {
      0.0f, -0.0f, 1.0f, 0.5f, 0x1.030304p-2f, 0.999f, 0x1p-9f, -1.0f, 15.0f, 15.01f, 16.0f,
      16.01f, -15.99f, -16.0f, -16.01f, 128.0f, INFINITY, -INFINITY, 0x1p-140f,
   };
   const float value = (float)random32() / 4294967296.0f;

   switch (random32() % 3) {
   case 0:
      return PICK(edges);
   case 1:
      return value;
   default:
      return value * 40.0f - 20.0f;
   }
}

static void
random_options(void)
{
   for (unsigned i = 0; i < COUNT(switches); i++) {
      const uint32_t kind = random32() % 4;

      set_option(switches[i], kind == 0 ? "1" : kind == 1 ? "0" : NULL);
   }
   for (unsigned i = 0; i < COUNT(specials); i++)
      set_option(specials[i].option,
                 random32() % 3 ? NULL : specials[i].texts[random32() % specials[i].count]);
   swap_fix = random32() % 3;
}

static uint8_t *
map_tail(void)
{
   const size_t page = (size_t)sysconf(_SC_PAGESIZE);
   uint8_t *start = mmap(NULL, TAIL_BYTES + page, PROT_READ | PROT_WRITE,
                         MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);

   if (start == MAP_FAILED || mprotect(start + TAIL_BYTES, page, PROT_NONE))
      exit(2);
   for (unsigned i = 0; i < TAIL_BYTES; i++)
      start[i] = (uint8_t)random32();
   return start + TAIL_BYTES;
}

static void
set_pitch(unsigned mode)
{
   set_option("LG1XX_PITCH_UNIFY", mode & 1 ? "0" : NULL);
   set_option("LG1XX_PITCH_MIN64", mode & 2 ? "1" : NULL);
   set_option("LG1XX_SRD_PITCH_ALIGN", mode & 4 ? "1" : NULL);
   set_option("LG1XX_PAD_256", mode & 8 ? "1" : NULL);
   set_option("LG1XX_SRD_PITCH_POW2", mode & 16 ? "1" : NULL);
}

static void
buffer_srds(void)
{
   for (unsigned i = 0; i < 64; i++) {
      const uint64_t base = address();
      const uint32_t stride = number(), records = random32(), format = random32();
      const struct lg1xx_pipe_vbo vbo = {
         .base_va = base, .stride = stride, .num_records = records, .srd_format = format,
      };
      const struct lg1xx_pipe_fb_cbuf cbuf = {
         .base_va = base, .srd_format = format, .is_offscreen = i / 3 % 2,
      };
      const struct lg1xx_pipe_fb_zbuf zbuf = { .base_va = base, .srd_format = format };

      set_option("LG1XX_SRD_BASE_MASK", i & 1 ? "1" : NULL);
      CASE("vbo_srd %u", i);
      lg1xx_state_map_vbo_srd(&vbo, dirty(0));
      result_words(4);
      CASE("texbuf_srd %u", i);
      lg1xx_state_map_texbuf_srd(base, stride, records, format, dirty(0));
      result_words(4);
      swap_fix = i % 3;
      CASE("cb_srd %u", i);
      lg1xx_state_map_cb_srd(&cbuf, dirty(0));
      result_words(2);
      CASE("zbuf_srd %u", i);
      lg1xx_state_map_zbuf_srd(&zbuf, dirty(0));
      result_words(2);
   }
   reset_options();
}

static void
image_srds(void)
{
   static const uint32_t widths[] = { 0, 1, 20, 256, 640, 0x2001, UINT32_MAX };
   static const uint32_t pitches[] = { 0, 100, 0x4001 };

   for (unsigned mode = 0; mode < 32; mode++) {
      set_pitch(mode);
      for (unsigned w = 0; w < COUNT(widths); w++)
         for (unsigned p = 0; p < COUNT(pitches); p++) {
            CASE("image_srd_ex pitch %u %u %u", mode, w, p);
            lg1xx_state_map_image_srd_ex(VA, widths[w], 600, 1, pitches[p], 10, 0, 8,
                                         LG1XX_IMG_DST_SEL_XYZW, 1, dirty(0));
            result_words(8);
         }
   }
   for (unsigned i = 0; i < 128; i++) {
      const uint64_t base = address();
      const uint32_t width = dimension(), height = dimension(), depth = number();
      const uint32_t pitch = number(), data = number(), num = number(), last = number();
      const uint32_t swizzle = random32(), tiled = random32() % 3;
      uint32_t *srd;

      set_pitch(random32() % 32);
      CASE("image_srd_ex %u", i);
      lg1xx_state_map_image_srd_ex(base, width, height, depth, pitch, data, num, last,
                                   swizzle, tiled, dirty(0));
      result_words(8);
      CASE("image_srd_swz %u", i);
      lg1xx_state_map_image_srd_swz(base, width, height, depth, pitch, data, num, last,
                                    swizzle, dirty(0));
      result_words(8);
      CASE("image_srd %u", i);
      lg1xx_state_map_image_srd(base, width, height, depth, pitch, data, num, last,
                                dirty(0));
      result_words(8);
      CASE("image_srd_pow2pad %u", i);
      lg1xx_state_map_image_srd_pow2pad(dirty(random32()), tiled);
      result_words(8);
      set_option("LG1XX_SRD_BASE_LEVEL", i & 1 ? "1" : NULL);
      srd = dirty(random32());
      CASE("image_srd_level %u", i);
      lg1xx_state_map_image_srd_level(srd, data, last);
      result_words(8);
   }
   reset_options();
}

static void
closed_image_srds(void)
{
   for (unsigned position = 0; position < 4; position++)
      for (unsigned select = 0; select < 8; select++) {
         uint32_t selects[4] = { 1, 2, 3, 4 };

         selects[position] = select;
         CASE("dst_sel_closed %u %u", position, select);
         result_number(lg1xx_state_map_dst_sel_closed(selects[0], selects[1], selects[2],
                                                      selects[3]));
      }
   CASE("dst_sel_closed max");
   result_number(lg1xx_state_map_dst_sel_closed(UINT32_MAX, 1u << 31, 0x101, 5));
   for (unsigned i = 0; i < 512; i++) {
      const uint64_t base = address();
      uint32_t args[15];

      for (unsigned a = 0; a < COUNT(args); a++)
         args[a] = number();
      if (i % 8 == 0)
         args[6] = 0x100 + i / 8 % 4;
      CASE("image_srd_closed %u", i);
      lg1xx_state_map_image_srd_closed(base, args[0], args[1], args[2], args[3], args[4],
                                       args[5], args[6], args[7], args[8], args[9], args[10],
                                       args[11], args[12], args[13], args[14], dirty(0));
      result_words(8);
   }
}

static void
samplers(void)
{
   static const uint32_t wraps[] = { 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 1u << 31, UINT32_MAX };

   for (unsigned i = 0; i < COUNT(wraps); i++) {
      CASE("wrap_closed %u", i);
      result_number(lg1xx_state_map_wrap_closed(wraps[i]));
   }
   for (unsigned i = 0; i < 256; i++) {
      const float r = i ? real() : NAN, g = real(), b = real(), a = i == 1 ? NAN : real();

      CASE("border_closed %u", i);
      result_number(lg1xx_state_map_border_closed(r, g, b, a));
   }
   for (unsigned i = 0; i < 64; i++) {
      const uint32_t s = number(), t = number(), r = number();
      const uint32_t filter = number(), mip = random32();
      const float min_lod = real(), max_lod = real();

      CASE("sampler_srd %u", i);
      lg1xx_state_map_sampler_srd(s, t, r, filter, min_lod, max_lod, mip, dirty(0));
      result_words(4);
   }
   for (unsigned i = 0; i < 512; i++) {
      uint32_t args[8];
      float reals[7];

      for (unsigned a = 0; a < COUNT(args); a++)
         args[a] = number();
      args[6] = random32() % 4;
      for (unsigned a = 0; a < COUNT(reals); a++)
         reals[a] = real();
      if (i < 2)
         reals[i] = NAN;
      CASE("sampler_srd_closed %u", i);
      lg1xx_state_map_sampler_srd_closed(args[0], args[1], args[2], args[3], args[4], args[5],
                                         args[6], args[7], reals[0], reals[1], reals[2],
                                         reals[3], reals[4], reals[5], reals[6], dirty(0));
      result_words(4);
   }
}

static void
srd(void)
{
   buffer_srds();
   image_srds();
   closed_image_srds();
   samplers();
}

static void
set_tile(unsigned mode)
{
   static const char *const unify[] = { NULL, "readback", "off" };

   set_option("LG1XX_TILE_XY_SWAP", mode & 1 ? "1" : NULL);
   set_option("LG1XX_TILE_MACRO_SWAP", mode & 2 ? "1" : NULL);
   set_option("LG1XX_TILE_PERM_UNIFY", unify[mode / 4]);
}

static void
tile(void)
{
   static const uint32_t widths[] = {
      0, 1, 15, 16, 17, 63, 64, 65, 0x2000, 0x2001, UINT32_MAX,
   };
   static const uint32_t strides[] = { 0, 3, 4, 1024, 0x10004 };
   static const uint32_t points[][2] = {
      { 0, 0 }, { 9, 6 }, { 6, 13 }, { 259, 5 }, { 4, 1023 }, { 0x7ffffffe, 0x80000001 },
      { UINT32_MAX, 4 }, { 5, UINT32_MAX },
   };
   static const uint32_t pitches[] = { 0, 256, UINT32_MAX };

   for (unsigned mode = 0; mode < 16; mode++) {
      set_pitch(mode);
      CASE("pitch_unify_enabled %u", mode);
      result_number(lg1xx_pitch_unify_enabled());
      for (unsigned w = 0; w < COUNT(widths); w++) {
         CASE("image_srd_pitch %u %u", mode, widths[w]);
         result_number(lg1xx_image_srd_pitch(widths[w]));
         for (unsigned s = 0; s < COUNT(strides); s++) {
            CASE("pitch_uni_el %u %u %u", mode, widths[w], strides[s]);
            result_number(lg1xx_pitch_uni_el(widths[w], strides[s]));
         }
      }
   }
   reset_options();
   for (unsigned mode = 0; mode < 12; mode++) {
      set_tile(mode);
      CASE("tile_xy_swap %u", mode);
      result_number(lg1xx_tile_xy_swap());
      CASE("tile_macro_swap %u", mode);
      result_number(lg1xx_tile_macro_swap());
      for (unsigned cell = 0; cell < 16; cell++) {
         const uint32_t x = cell % 4 + 8, y = cell / 4 + 4;

         CASE("tile_perm %u %u", mode, cell);
         result_number(lg1xx_tile_perm(x, y));
         CASE("tile_perm_linear %u %u", mode, cell);
         result_number(lg1xx_tile_perm_linear(x, y));
      }
      for (unsigned i = 0; i < COUNT(points); i++)
         for (unsigned p = 0; p < COUNT(pitches); p++)
            for (unsigned linear = 0; linear < 2; linear++) {
               CASE("tile_addr %u %u %u %u", mode, i, p, linear);
               result_number(lg1xx_tile_addr(points[i][0], points[i][1], pitches[p], linear));
            }
   }
   reset_options();
}

static uint8_t pixels[64 + 4096 + 64];

static void
result_pixels(bool ok)
{
   put("result %d %" PRIx64, ok, hash(pixels, sizeof(pixels)));
   finish();
}

static uint8_t *
dirty_pixels(void)
{
   memset(pixels, 0x5a, sizeof(pixels));
   return pixels + 64;
}

static void
detile_case(const char *name, uint64_t src_bytes, unsigned w, unsigned h, uint32_t pitch_el)
{
   CASE("detile %s w=%u h=%u pitch_el=%u src_bytes=%" PRIu64, name, w, h, pitch_el,
        src_bytes);
   result_pixels(lg1xx_detile_rgba8_pitch(source_end - src_bytes, src_bytes, w, h, pitch_el,
                                          dirty_pixels()));
}

static uint64_t
tiled_end(unsigned w, unsigned h, uint32_t band_pitch)
{
   uint64_t end = 0;

   for (unsigned y = 0; y < h; y++)
      for (unsigned x = 0; x < w; x++) {
         const uint64_t at = lg1xx_tile_addr(x, y, band_pitch, true) + 4;

         end = at > end ? at : end;
      }
   return end;
}

static void
detile(void)
{
   static const unsigned widths[] = { 4, 8, 20 };
   static const uint32_t pitches[] = { 1, 8, 16, 32 };
   static const struct {
      const char *off, *on;
      unsigned w, h;
      uint64_t bytes;
   } derived[] = {
      { NULL, NULL, 20, 8, 1024 },
      { "LG1XX_PITCH_UNIFY", NULL, 20, 8, 640 },
      { "LG1XX_PITCH_UNIFY", "LG1XX_SRD_PITCH_ALIGN", 20, 8, 8192 },
      { NULL, "LG1XX_PITCH_MIN64", 4, 8, 2048 },
   };

   for (unsigned mode = 0; mode < 12; mode++) {
      char name[16];

      set_tile(mode);
      snprintf(name, sizeof(name), "tile=%u", mode);
      for (unsigned i = 0; i < COUNT(widths); i++)
         for (unsigned h = 1; h <= 8; h++)
            for (unsigned p = 0; p < COUNT(pitches); p++) {
               const uint64_t bound = 16ull * pitches[p] * ((h + 3) / 4);
               const uint64_t end = tiled_end(widths[i], h, 16 * pitches[p]);

               detile_case(name, end > bound ? end : bound, widths[i], h, pitches[p]);
               if (end <= bound)
                  detile_case(name, bound - 1, widths[i], h, pitches[p]);
            }
   }
   reset_options();
   detile_case("no width", 256, 0, 4, 4);
   detile_case("no height", 256, 4, 0, 4);
   detile_case("no pitch", 256, 4, 4, 0);
   detile_case("no bytes", 0, 4, 4, 4);
   for (unsigned w = 5; w < 8; w++)
      detile_case("odd width", 256, w, 4, 8);
   CASE("detile no source");
   result_pixels(lg1xx_detile_rgba8_pitch(NULL, 256, 4, 4, 4, dirty_pixels()));
   CASE("detile no destination");
   dirty_pixels();
   result_pixels(lg1xx_detile_rgba8_pitch(source_end - 256, 256, 4, 4, 4, NULL));
   for (unsigned i = 0; i < COUNT(derived); i++) {
      if (derived[i].off)
         setenv(derived[i].off, "0", 1);
      if (derived[i].on)
         setenv(derived[i].on, "1", 1);
      for (uint64_t cut = 0; cut < 2; cut++) {
         const uint64_t bytes = derived[i].bytes - cut;

         CASE("detile_rgba8 %u %" PRIu64, i, cut);
         result_pixels(lg1xx_detile_rgba8(source_end - bytes, bytes, derived[i].w,
                                          derived[i].h, dirty_pixels()));
      }
      reset_options();
   }
   CASE("detile_rgba8 no pitch");
   result_pixels(lg1xx_detile_rgba8(source_end - 256, 256, 0x2004, 4, dirty_pixels()));
}

struct scene {
   struct lg1xx_map_input in;
   struct lg1xx_pipe_viewport viewport;
   struct lg1xx_pipe_blend blend;
   struct lg1xx_pipe_depth_stencil dsa;
   struct lg1xx_pipe_rasterizer rast;
   struct lg1xx_pipe_fb_zbuf zbuf;
   struct lg1xx_pipe_fb_cbuf cbuf;
   struct lg1xx_pipe_const consts[2];
};

static void
set_targets(struct scene *scene, unsigned count)
{
   const unsigned read = count < LG1XX_MAX_RT ? count : LG1XX_MAX_RT;

   scene->in.rt_num = count;
   scene->in.rt_cbufs = (const struct lg1xx_pipe_fb_cbuf *)(void *)targets_end - read;
}

static void
set_inputs(struct scene *scene, unsigned count)
{
   const unsigned read = count < LG1XX_MAX_FS_INPUTS ? count : LG1XX_MAX_FS_INPUTS;

   scene->in.num_fs_inputs = count;
   scene->in.fs_inputs = (const struct lg1xx_fs_input *)(void *)inputs_end - read;
}

static void
base_scene(struct scene *scene)
{
   static const struct lg1xx_pipe_rt_blend rt = { 1, 0, 3, 0x13, 0, 1, 0x13, 0xb };

   memset(scene, 0, sizeof(*scene));
   scene->viewport = (struct lg1xx_pipe_viewport) { { 100, 50, 0.5f }, { 101, -51, 0.5f } };
   memcpy(&scene->blend, &rt, sizeof(rt));
   for (unsigned i = 0; i < LG1XX_MAX_RT; i++) {
      scene->blend.rt[i] = rt;
      scene->blend.rt[i].colormask = i;
   }
   scene->blend.num_rts = 3;
   scene->dsa = (struct lg1xx_pipe_depth_stencil) { .depth_enabled = 1, .depth_func = 3 };
   scene->rast = (struct lg1xx_pipe_rasterizer) { .cull_face = LG1XX_FACE_BACK };
   scene->zbuf = (struct lg1xx_pipe_fb_zbuf) { .base_va = VA + 0x1000,
                                               .srd_format = 0x25000000 };
   scene->cbuf = (struct lg1xx_pipe_fb_cbuf) {
      .base_va = VA + 0x2000, .width = 800, .height = 600, .pitch = 3200,
      .srd_format = 0x00a10000, .size = 0x200000,
   };
   for (unsigned i = 0; i < 2; i++)
      scene->consts[i] = (struct lg1xx_pipe_const) {
         .base_va = VA + 0x3000 + i, .size = 64, .shader = i, .start_slot = 4,
      };
   scene->in = (struct lg1xx_map_input) {
      .prim = 4, .num_attrs = 10, .vertex_count = 6, .vertices_per_patch = 4, .start = 5,
      .textured = 1, .arena_va = VA + 0x4000, .vs_va = VA + 0x5000, .vs_code_size = 92,
      .vs_input_vgprs = 5, .vs_sgpr_decl = 0x20, .fs_code_size = 160, .fs_va = VA + 0x6000,
      .fs_sgpr_decl = 0x10, .fs_vgpr_decl = 8, .fs_input_ena = 1, .fs_input_addr = 0x21,
      .fs_input_vgprs = 3, .vbo_srd_va = VA + 0x7000, .viewport = &scene->viewport,
      .scissor = (const void *)source_end, .blend = &scene->blend, .dsa = &scene->dsa,
      .rast = &scene->rast, .zbuf = &scene->zbuf, .cbuf = &scene->cbuf,
      .vbo = (const void *)source_end, .consts = { &scene->consts[0], &scene->consts[1] },
      .clear = (const void *)source_end, .flags = LG1XX_MAP_X11, .fs_vgpr_floor = 0x68,
   };
   set_targets(scene, 3);
   set_inputs(scene, 10);
}

static unsigned
blend_factor(void)
{
   static const unsigned factors[] = { 0x11, 1, 3, 0x13, 2, 0, 0x12, 0x21 };

   return PICK(factors);
}

static struct lg1xx_pipe_rt_blend
random_rt_blend(void)
{
   struct lg1xx_pipe_rt_blend rt = { random32() % 4 ? 1 : 0, 0, 1, 0x11, 0, 1, 0x11, number() };

   if (random32() % 3 == 0)
      rt.rgb_func = random32() % 5;
   if (random32() % 3 == 0)
      rt.rgb_src_factor = blend_factor();
   if (random32() % 3 == 0)
      rt.rgb_dst_factor = blend_factor();
   if (random32() % 3 == 0)
      rt.alpha_func = random32() % 5;
   if (random32() % 3 == 0)
      rt.alpha_src_factor = blend_factor();
   if (random32() % 3 == 0)
      rt.alpha_dst_factor = blend_factor();
   return rt;
}

static void
random_blend(struct lg1xx_pipe_blend *blend)
{
   const struct lg1xx_pipe_rt_blend first = random_rt_blend();

   memset(blend, 0, sizeof(*blend));
   memcpy(blend, &first, sizeof(first));
   blend->logicop_enable = random32() % 4 == 0;
   blend->logicop_func = random32();
   blend->independent_blend_enable = random32();
   blend->max_rt = random32();
   blend->alpha_to_coverage = random32();
   blend->alpha_to_one = random32();
   for (unsigned i = 0; i < LG1XX_MAX_RT; i++)
      blend->rt[i] = random_rt_blend();
   blend->num_rts = random32() % 11;
}

static void
random_dsa(struct lg1xx_pipe_depth_stencil *dsa)
{
   *dsa = (struct lg1xx_pipe_depth_stencil) {
      number(), number(), number(), random32(), random32(), random32(), random32(), random32(),
   };
}

static void
random_rast(struct lg1xx_pipe_rasterizer *rast)
{
   *rast = (struct lg1xx_pipe_rasterizer) {
      random32(), random32() % 5, random32(), random32(), random32(), random32(),
   };
}

static void
random_zbuf(struct lg1xx_pipe_fb_zbuf *zbuf)
{
   *zbuf = (struct lg1xx_pipe_fb_zbuf) {
      address(), random32(), random32(), random32(), random32(), random32(),
   };
}

static void
random_cbuf(struct lg1xx_pipe_fb_cbuf *cbuf)
{
   *cbuf = (struct lg1xx_pipe_fb_cbuf) {
      address(), dimension(), dimension(), number(), random32(), number(), random32() % 3,
   };
}

static void
random_scene(struct scene *scene)
{
   struct lg1xx_map_input *in = &scene->in;
   unsigned *const scalars[] = {
      &in->prim, &in->num_attrs, &in->vertex_count, &in->vertices_per_patch, &in->start,
      &in->textured, &in->vs_code_size, &in->vs_input_vgprs, &in->vs_vgpr_decl,
      &in->vs_sgpr_decl, &in->fs_code_size, &in->fs_sgpr_decl, &in->fs_vgpr_decl,
      &in->fs_input_ena, &in->fs_input_addr, &in->fs_input_vgprs, &in->fs_vgpr_floor,
   };
   uint64_t *const addresses[] = { &in->arena_va, &in->vs_va, &in->fs_va, &in->vbo_srd_va };

   base_scene(scene);
   for (unsigned i = 0; i < COUNT(scalars); i++)
      *scalars[i] = number();
   for (unsigned i = 0; i < COUNT(addresses); i++)
      *addresses[i] = address();
   in->flags = random32() % 4;
   for (unsigned i = 0; i < 3; i++) {
      scene->viewport.translate[i] = real();
      scene->viewport.scale[i] = real();
   }
   random_blend(&scene->blend);
   random_dsa(&scene->dsa);
   random_rast(&scene->rast);
   random_zbuf(&scene->zbuf);
   random_cbuf(&scene->cbuf);
   for (unsigned i = 0; i < 2; i++) {
      const unsigned shader = random32() % 3;

      scene->consts[i] = (struct lg1xx_pipe_const) {
         .base_va = address(), .size = random32(), .shader = shader,
         .start_slot = random32() % (shader ? 27 : 51),
      };
   }
   for (unsigned i = 0; i < LG1XX_MAX_RT; i++)
      random_cbuf((struct lg1xx_pipe_fb_cbuf *)(void *)targets_end - 1 - i);
   set_targets(scene, random32() % 11);
   set_inputs(scene, random32() % 40);
}

static unsigned
drop_pointer(struct lg1xx_map_input *in, unsigned index)
{
   void *const pointers[] = {
      &in->viewport, &in->scissor, &in->blend, &in->dsa, &in->rast, &in->zbuf, &in->cbuf,
      &in->rt_cbufs, &in->vbo, &in->consts[0], &in->consts[1], &in->clear, &in->fs_inputs,
   };

   if (index < COUNT(pointers))
      memset(pointers[index], 0, sizeof(void *));
   return COUNT(pointers);
}

static void
apply_case(const struct scene *scene)
{
   dirty(0);
   lg1xx_state_map_apply(state, &scene->in);
   result_state();
}

static void
apply(void)
{
   static const unsigned counts[] = { 0, 1, 2, 7, 8, 9, 31, 32, 33, UINT32_MAX };
   static const unsigned slots[][2] = { { 0, 0 }, { 50, 26 }, { 49, 25 }, { 5, 7 } };
   static struct scene scene;
   unsigned pointers;

   base_scene(&scene);
   CASE("apply base");
   apply_case(&scene);
   pointers = drop_pointer(&scene.in, UINT32_MAX);
   setenv("LG1XX_SPI_INPUT_MAP", "1", 1);
   setenv("LG1XX_RT_BLEND_SLOTS", "1", 1);
   setenv("LG1XX_RT_CB_SRD_SLOTS", "1", 1);
   for (unsigned i = 0; i < pointers; i++) {
      base_scene(&scene);
      drop_pointer(&scene.in, i);
      CASE("apply without pointer %u", i);
      apply_case(&scene);
   }
   for (unsigned i = 0; i < pointers; i++)
      drop_pointer(&scene.in, i);
   CASE("apply without pointers");
   apply_case(&scene);
   for (unsigned i = 0; i < COUNT(counts); i++) {
      base_scene(&scene);
      set_targets(&scene, counts[i]);
      CASE("apply rt_num %u", counts[i]);
      apply_case(&scene);
      base_scene(&scene);
      set_inputs(&scene, counts[i]);
      CASE("apply num_fs_inputs %u", counts[i]);
      apply_case(&scene);
      base_scene(&scene);
      scene.blend.num_rts = counts[i];
      CASE("apply num_rts %u", counts[i]);
      apply_case(&scene);
   }
   reset_options();
   setenv("LG1XX_ATTR_TABLE", "1", 1);
   for (unsigned i = 0; i < COUNT(counts); i++) {
      base_scene(&scene);
      scene.in.num_attrs = counts[i];
      CASE("apply num_attrs %u", counts[i]);
      apply_case(&scene);
   }
   reset_options();
   for (unsigned i = 0; i < COUNT(slots); i++) {
      base_scene(&scene);
      scene.consts[0].start_slot = slots[i][0];
      scene.consts[1].start_slot = slots[i][1];
      CASE("apply start_slot %u %u", slots[i][0], slots[i][1]);
      apply_case(&scene);
   }
   for (unsigned i = 0; i < 1500; i++) {
      random_scene(&scene);
      if (random32() % 2)
         drop_pointer(&scene.in, random32() % pointers);
      random_options();
      CASE("apply random %u", i);
      apply_case(&scene);
   }
   reset_options();
}

static void
clear_scene(struct scene *scene, const struct lg1xx_pipe_clear *color)
{
   const void *trap = source_end;

   scene->in.viewport = trap;
   scene->in.scissor = trap;
   scene->in.blend = trap;
   scene->in.dsa = trap;
   scene->in.rast = trap;
   scene->in.zbuf = trap;
   scene->in.rt_cbufs = trap;
   scene->in.vbo = trap;
   scene->in.consts[0] = trap;
   scene->in.consts[1] = trap;
   scene->in.fs_inputs = trap;
   scene->in.clear = color;
}

static void
clear_case(const struct scene *scene)
{
   dirty(0);
   lg1xx_state_map_apply_clear(state, &scene->in);
   result_state();
}

static void
clear(void)
{
   static const struct lg1xx_pipe_clear color = { 0.25f, 0.5f, 0.75f, 1.0f };
   static struct scene scene;

   for (unsigned mask = 0; mask < 256; mask++)
      for (unsigned target = 0; target < 3; target++) {
         base_scene(&scene);
         clear_scene(&scene, mask & 1 ? &color : NULL);
         scene.in.prim = mask & 2 ? 15 : 0;
         scene.in.num_attrs = mask & 4 ? 2 : 0;
         scene.in.vertex_count = mask & 8 ? 6 : 0;
         scene.in.arena_va = mask & 16 ? VA : 0;
         scene.in.vbo_srd_va = mask & 32 ? VA + 1 : 0;
         scene.in.flags = mask & 64 ? LG1XX_MAP_X11 : 0;
         set_option("LG1XX_SIZE_DERIVE", mask & 128 ? "0" : NULL);
         if (target == 0)
            scene.in.cbuf = NULL;
         else if (target == 1)
            scene.cbuf.base_va = 0;
         CASE("clear %u %u", mask, target);
         clear_case(&scene);
      }
   reset_options();
   for (unsigned i = 0; i < 300; i++) {
      const struct lg1xx_pipe_clear random = { real(), real(), real(), real() };

      random_scene(&scene);
      clear_scene(&scene, i % 4 ? &random : NULL);
      if (i % 5 == 0)
         scene.in.cbuf = NULL;
      random_options();
      CASE("clear random %u", i);
      clear_case(&scene);
   }
   reset_options();
}

static void
blends(void)
{
   for (unsigned i = 0; i < 9; i++) {
      struct lg1xx_pipe_blend blend = {
         .blend_enable = 1, .rgb_src_factor = 1, .rgb_dst_factor = 0x11,
         .alpha_src_factor = 1, .alpha_dst_factor = 0x11, .colormask = 15,
      };
      unsigned *const fields[] = {
         &blend.rgb_func, &blend.rgb_src_factor, &blend.rgb_dst_factor, &blend.alpha_func,
         &blend.alpha_src_factor, &blend.alpha_dst_factor, &blend.colormask,
         &blend.logicop_enable,
      };

      if (i < COUNT(fields))
         *fields[i] = 3;
      CASE("blend_is_identity %u", i);
      result_number(lg1xx_blend_is_identity(&blend));
      dirty(i * 0x11111111u);
      CASE("apply_blend %u", i);
      lg1xx_state_map_apply_blend(state, &blend);
      result_state();
   }
   CASE("blend_is_identity NULL");
   result_number(lg1xx_blend_is_identity(NULL));
   for (unsigned i = 0; i < 200; i++) {
      struct lg1xx_pipe_blend blend;

      random_blend(&blend);
      dirty(random32());
      CASE("apply_blend random %u", i);
      lg1xx_state_map_apply_blend(state, i ? &blend : NULL);
      result_state();
   }
}

static void
part_writers(void)
{
   for (unsigned i = 0; i < 64; i++) {
      const struct lg1xx_pipe_clear color = { real(), i == 1 ? NAN : real(), real(), real() };
      const struct lg1xx_pipe_viewport viewport = {
         { real(), real(), real() }, { real(), real(), real() },
      };
      struct lg1xx_pipe_depth_stencil dsa;
      struct lg1xx_pipe_rasterizer rast;
      struct lg1xx_pipe_fb_zbuf zbuf;

      random_dsa(&dsa);
      random_rast(&rast);
      random_zbuf(&zbuf);
      dirty(random32());
      CASE("apply_dsa %u", i);
      lg1xx_state_map_apply_dsa(state, i & 1 ? &dsa : NULL, i & 2 ? &zbuf : NULL);
      result_state();
      dirty(random32());
      CASE("apply_rast %u", i);
      lg1xx_state_map_apply_rast(state, i ? &rast : NULL);
      result_state();
      dirty(random32());
      CASE("set_clear_color %u", i);
      lg1xx_state_map_set_clear_color(state, &color);
      result_state();
      CASE("viewport_floats %u", i);
      lg1xx_state_map_viewport_floats(&viewport, dirty(0));
      result_words(4);
   }
}

static void
user_data(void)
{
   static const unsigned slots[][2] = {
      { 0, 0 }, { 0, 4 }, { 0, 50 }, { 0, UINT32_MAX }, { 1, 0 }, { 1, 4 }, { 1, 26 }, { 2, 3 },
   };

   for (unsigned i = 0; i < COUNT(slots); i++) {
      dirty(0);
      CASE("set_user_data %u %u", slots[i][0], slots[i][1]);
      lg1xx_state_map_set_user_data(state, slots[i][0], slots[i][1], VA);
      result_state();
   }
}

static void
parts(void)
{
   static const unsigned draws[] = { 0, 1, 2, 7, UINT32_MAX };

   blends();
   part_writers();
   user_data();
   for (unsigned mode = 0; mode < 4; mode++) {
      set_option("LG1XX_PACK_WH_LEGACY", mode & 1 ? "1" : NULL);
      set_option("LG1XX_CB_GEOM_HW49", mode & 2 ? "1" : NULL);
      CASE("pack_wh %u", mode);
      result_number(lg1xx_state_map_pack_wh(0x10320, 0x20258));
   }
   reset_options();
   for (unsigned i = 0; i < COUNT(draws); i++)
      for (unsigned enabled = 0; enabled < 2; enabled++) {
         CASE("draw_segment_count %u %u", draws[i], enabled);
         result_number(lg1xx_draw_segment_count(draws[i], enabled));
      }
   for (unsigned i = 0; i < 600; i++) {
      struct lg1xx_pipe_fb_cbuf cbuf;

      random_cbuf(&cbuf);
      random_options();
      dirty(random32());
      CASE("cb_surface %u", i);
      lg1xx_state_map_cb_surface(state, &cbuf);
      result_state();
      reset_options();
   }
}

static void
consts(void)
{
   static const uint32_t sizes[] = { 0, 1, 4096, 4097, UINT32_MAX };
   static uint8_t sources[2][4096 + 64];

   for (unsigned i = 0; i < sizeof(sources); i++)
      sources[i / sizeof(sources[0])][i % sizeof(sources[0])] = (uint8_t)random32();
   for (unsigned i = 0; i < COUNT(sizes) * 2 * 3 + 3; i++) {
      const unsigned missing = i < COUNT(sizes) * 2 * 3 ? 0 : i - COUNT(sizes) * 2 * 3 + 1;
      const unsigned kind = missing == 3 ? 0 : i % 3 + 1;
      const struct lg1xx_const_src src = {
         .buffer = kind & 1 ? sources[0] : NULL,
         .user_buffer = kind & 2 ? sources[1] : NULL,
         .buffer_offset = i / 3 % 2 ? 60 : 0,
         .buffer_size = missing ? 64 : sizes[i / 6],
      };

      for (unsigned entry = 0; entry < 4; entry++) {
         struct lg1xx_pipe_const out;
         uint8_t *dst = dirty_pixels();
         int ret;

         memset(&out, 0xa5, sizeof(out));
         if (missing == 1)
            dst = NULL;
         CASE("fill_const %u entry %u", i, entry);
         if (entry)
            ret = lg1xx_state_map_fill_const_stage(&out, dst, VA, missing == 2 ? NULL : &src,
                                                   entry - 1);
         else
            ret = lg1xx_state_map_fill_const(&out, dst, VA, missing == 2 ? NULL : &src);
         put("result %d %" PRIx64 " %x %x %x %" PRIx64, ret, out.base_va, out.size, out.shader,
             out.start_slot, hash(pixels, sizeof(pixels)));
         finish();
      }
   }
}

static void
read_vbo_srd(void)
{
   const struct lg1xx_pipe_vbo vbo = { .base_va = VA };

   lg1xx_state_map_vbo_srd(&vbo, dirty(0));
   result_words(4);
}

static void
read_texbuf_srd(void)
{
   lg1xx_state_map_texbuf_srd(VA, 0, 1, 2, dirty(0));
   result_words(4);
}

static void
read_image_srd_pitch(void)
{
   result_number(lg1xx_image_srd_pitch(20));
}

static void
read_image_srd(void)
{
   lg1xx_state_map_image_srd_ex(VA, 20, 20, 1, 0, 1, 2, 3, 4, 1, dirty(0));
   result_words(8);
}

static void
read_image_srd_level(void)
{
   lg1xx_state_map_image_srd_level(dirty(0), 1, 2);
   result_words(8);
}

static void
read_pitch_unify_enabled(void)
{
   result_number(lg1xx_pitch_unify_enabled());
}

static void
read_pitch_uni_el(void)
{
   result_number(lg1xx_pitch_uni_el(20, 0));
}

static void
read_tile_xy_swap(void)
{
   result_number(lg1xx_tile_xy_swap());
}

static void
read_tile_macro_swap(void)
{
   result_number(lg1xx_tile_macro_swap());
}

static void
read_tile_perm(void)
{
   result_number(lg1xx_tile_perm(2, 0));
}

static void
read_tile_perm_linear(void)
{
   result_number(lg1xx_tile_perm_linear(2, 0));
}

static void
read_tile_addr(void)
{
   result_number(lg1xx_tile_addr(10, 4, 256, false));
}

static void
read_detile(void)
{
   result_pixels(lg1xx_detile_rgba8_pitch(source_end - 512, 512, 8, 8, 16, dirty_pixels()));
}

static void
read_pack_wh(void)
{
   result_number(lg1xx_state_map_pack_wh(800, 600));
}

static void
read_cb_surface(void)
{
   const struct lg1xx_pipe_fb_cbuf cbuf = {
      .base_va = VA, .width = 800, .height = 600, .pitch = 3600, .srd_format = 0x00a10000,
   };

   dirty(0);
   lg1xx_state_map_cb_surface(state, &cbuf);
   result_state();
}

static void
read_narrow_cb_surface(void)
{
   const struct lg1xx_pipe_fb_cbuf cbuf = { .base_va = VA, .width = 20, .height = 16 };

   dirty(0);
   lg1xx_state_map_cb_surface(state, &cbuf);
   result_state();
}

static void
read_apply(void)
{
   static struct scene scene;

   base_scene(&scene);
   apply_case(&scene);
}

static void
read_apply_offscreen(void)
{
   static struct scene scene;

   base_scene(&scene);
   scene.cbuf.is_offscreen = 1;
   apply_case(&scene);
}

static void
read_apply_one_attr(void)
{
   static struct scene scene;

   base_scene(&scene);
   scene.in.num_attrs = 1;
   apply_case(&scene);
}

static void
read_apply_clear(void)
{
   static struct scene scene;

   base_scene(&scene);
   clear_scene(&scene, NULL);
   clear_case(&scene);
}

static void
read_multidraw_enabled(void)
{
   result_number(lg1xx_multidraw_enabled(getenv("LG1XX_MULTIDRAW")));
}

static void
options(void)
{
   static const struct {
      const char *option, *reader;
      void (*read)(void);
      const char *on, *off[2];
   } probes[] = {
      { "SRD_BASE_MASK", "vbo_srd", read_vbo_srd },
      { "SRD_BASE_MASK", "texbuf_srd", read_texbuf_srd },
      { "SRD_PITCH_POW2", "image_srd_ex", read_image_srd },
      { "SRD_BASE_LEVEL", "image_srd_level", read_image_srd_level },
      { "SRD_PITCH_ALIGN", "image_srd_pitch", read_image_srd_pitch,
        .off = { "LG1XX_PITCH_UNIFY" } },
      { "SRD_PITCH_ALIGN", "image_srd_ex", read_image_srd, .off = { "LG1XX_PITCH_UNIFY" } },
      { "PAD_256", "image_srd_pitch", read_image_srd_pitch, .off = { "LG1XX_PITCH_UNIFY" } },
      { "PAD_256", "image_srd_ex", read_image_srd, .off = { "LG1XX_PITCH_UNIFY" } },
      { "PAD_256", "cb_surface", read_cb_surface, .on = "LG1XX_PACK_WH_LEGACY" },
      { "PITCH_MIN64", "image_srd_pitch", read_image_srd_pitch },
      { "PITCH_MIN64", "image_srd_ex", read_image_srd },
      { "PITCH_MIN64", "pitch_uni_el", read_pitch_uni_el },
      { "PITCH_MIN64", "cb_surface", read_narrow_cb_surface },
      { "PITCH_UNIFY", "pitch_unify_enabled", read_pitch_unify_enabled },
      { "PITCH_UNIFY", "image_srd_pitch", read_image_srd_pitch },
      { "PITCH_UNIFY", "image_srd_ex", read_image_srd },
      { "PITCH_UNIFY", "cb_surface", read_cb_surface },
      { "TILE_XY_SWAP", "tile_xy_swap", read_tile_xy_swap },
      { "TILE_XY_SWAP", "tile_perm", read_tile_perm },
      { "TILE_XY_SWAP", "tile_perm_linear", read_tile_perm_linear },
      { "TILE_XY_SWAP", "tile_addr", read_tile_addr },
      { "TILE_XY_SWAP", "detile", read_detile },
      { "TILE_MACRO_SWAP", "tile_macro_swap", read_tile_macro_swap },
      { "TILE_MACRO_SWAP", "tile_addr", read_tile_addr },
      { "TILE_MACRO_SWAP", "detile", read_detile },
      { "TILE_PERM_UNIFY", "tile_perm", read_tile_perm },
      { "TILE_PERM_UNIFY", "tile_perm_linear", read_tile_perm_linear },
      { "TILE_PERM_UNIFY", "tile_addr", read_tile_addr },
      { "TILE_PERM_UNIFY", "detile", read_detile },
      { "PACK_WH_LEGACY", "pack_wh", read_pack_wh },
      { "PACK_WH_LEGACY", "cb_surface", read_cb_surface },
      { "CB_GEOM_HW49", "pack_wh", read_pack_wh, .on = "LG1XX_PACK_WH_LEGACY" },
      { "CB_GEOM_HW49", "cb_surface", read_cb_surface, .on = "LG1XX_PACK_WH_LEGACY" },
      { "S23_CONST", "cb_surface", read_cb_surface },
      { "SLOT_PARITY", "cb_surface", read_cb_surface },
      { "SLOT_PARITY", "apply", read_apply, .on = "LG1XX_SLOT32_LEGACY" },
      { "STRIDE_TRUTH", "cb_surface", read_cb_surface, .on = "LG1XX_PACK_WH_LEGACY",
        .off = { "LG1XX_PITCH_UNIFY", "LG1XX_SIZE_DERIVE" } },
      { "CB_GEOM_DERIVE", "cb_surface", read_cb_surface, .off = { "LG1XX_SIZE_DERIVE" } },
      { "VIEWPORT_DERIVE", "cb_surface", read_cb_surface, .off = { "LG1XX_SIZE_DERIVE" } },
      { "SIZE_DERIVE", "cb_surface", read_cb_surface },
      { "SIZE_DERIVE", "apply", read_apply },
      { "SIZE_DERIVE", "apply_clear", read_apply_clear },
      { "ATTR_TABLE", "apply", read_apply },
      { "ATTR_TABLE_RETIRED", "apply", read_apply, .on = "LG1XX_ATTR_TABLE" },
      { "SLOT86_RESET", "apply", read_apply },
      { "TEST_S10", "apply", read_apply },
      { "TEST_SLOT68_BIT11", "apply", read_apply_one_attr },
      { "SPI_INPUT_MAP", "apply", read_apply },
      { "FS_HEAD_LEGACY", "apply", read_apply },
      { "FS_HEAD_RAISE_ONLY", "apply", read_apply },
      { "FS_HEAD_FROM_CARRIERS", "apply", read_apply },
      { "SLOT96_FROM_ATTRS", "apply", read_apply },
      { "TEST_SLOT96_VAL", "apply", read_apply },
      { "SLOT32_LEGACY", "apply", read_apply },
      { "CB_OFFSCREEN_SURF", "apply", read_apply_offscreen },
      { "CB_DISPLAY_LINEAR", "apply", read_apply },
      { "PRESENT_LINEAR_CB", "apply", read_apply },
      { "SLOT21_22_LEGACY", "apply", read_apply },
      { "TEST_IA_S45_ARENA", "apply", read_apply },
      { "RT_BLEND_SLOTS", "apply", read_apply },
      { "RT_CB_SRD_SLOTS", "apply", read_apply },
      { "RT_NUM_BITS", "apply", read_apply },
      { "TEST_CLEAR_IA_BIT22", "apply", read_apply },
      { "MULTIDRAW", "multidraw_enabled", read_multidraw_enabled },
   };

   for (unsigned i = 0; i < COUNT(probes); i++) {
      const char *const *texts = switch_texts;
      unsigned count = COUNT(switch_texts);
      char option[64];

      snprintf(option, sizeof(option), "LG1XX_%s", probes[i].option);
      for (unsigned s = 0; s < COUNT(specials); s++)
         if (!strcmp(option, specials[s].option)) {
            texts = specials[s].texts;
            count = specials[s].count;
         }
      for (unsigned t = 0; t < count; t++) {
         if (probes[i].on)
            setenv(probes[i].on, "1", 1);
         for (unsigned o = 0; o < COUNT(probes[i].off); o++)
            if (probes[i].off[o])
               setenv(probes[i].off[o], "0", 1);
         set_option(option, texts[t]);
         CASE("option %s %s %u", probes[i].option, probes[i].reader, t);
         probes[i].read();
         reset_options();
      }
   }
}

static void
arrays(void)
{
#define ARRAY(name)                                    \
   CASE(#name);                                        \
   put("result");                                      \
   for (unsigned i = 0; i < COUNT(name); i++)          \
      put(" %x", name[i]);                             \
   finish();
   ARRAY(lg1xx_clear_fs_text)
   ARRAY(lg1xx_draw1_vs_tex)
   ARRAY(lg1xx_draw1_fs_tex)
   ARRAY(lg1xx_draw1_fs_tex_mubuf)
   ARRAY(lg1xx_draw2_vs_tex)
   ARRAY(lg1xx_draw2_vs_fixed)
   ARRAY(lg1xx_draw2_fs_tex)
#undef ARRAY
}

static void
tileperm_on(void)
{
   detile_case("first", 64, 4, 4, 4);
   detile_case("second", 64, 4, 4, 4);
}

static void
tileperm_late(void)
{
   detile_case("off", 64, 4, 4, 4);
   setenv("LG1XX_TRACE", "1", 1);
   detile_case("on", 64, 4, 4, 4);
}

static void
tileperm_refused(void)
{
   detile_case("no width", 64, 0, 4, 4);
   detile_case("no height", 64, 4, 0, 4);
   detile_case("no pitch", 64, 4, 4, 0);
   detile_case("odd width", 64, 3, 4, 4);
   CASE("detile no source");
   result_pixels(lg1xx_detile_rgba8_pitch(NULL, 64, 4, 4, 4, dirty_pixels()));
   CASE("detile no destination");
   dirty_pixels();
   result_pixels(lg1xx_detile_rgba8_pitch(source_end - 64, 64, 4, 4, 4, NULL));
   detile_case("valid", 64, 4, 4, 4);
}

static void
tileperm_short(void)
{
   detile_case("short", 63, 4, 4, 4);
}

static void
tileperm_unnamed(void)
{
   CASE("tile_perm_trace NULL");
   lg1xx_tile_perm_trace(NULL);
   CASE("tile_perm_trace again");
   lg1xx_tile_perm_trace("again");
}

static void
vbo_srd_case(uint64_t base)
{
   const struct lg1xx_pipe_vbo vbo = { .base_va = base };

   CASE("vbo_srd %" PRIx64, base);
   lg1xx_state_map_vbo_srd(&vbo, dirty(0));
   result_words(4);
}

static void
texbuf_srd_case(uint64_t base)
{
   CASE("texbuf_srd %" PRIx64, base);
   lg1xx_state_map_texbuf_srd(base, 0, 1, 2, dirty(0));
   result_words(4);
}

static void
srd_dirty_vbo(void)
{
   vbo_srd_case(VA);
   texbuf_srd_case(VA + 1);
}

static void
srd_dirty_texbuf(void)
{
   texbuf_srd_case(VA);
   vbo_srd_case(VA + 1);
}

static void
srd_dirty_bit(void)
{
   vbo_srd_case(1ull << 39);
   vbo_srd_case(1ull << 40);
}

static void
srd_dirty_late(void)
{
   vbo_srd_case(VA);
   setenv("LG1XX_SRD_BASE_MASK", "1", 1);
   vbo_srd_case(VA);
}

static void
packwh_calls(void)
{
   CASE("cb_surface first");
   read_cb_surface();
   CASE("cb_surface second");
   read_cb_surface();
   CASE("apply");
   read_apply();
   CASE("apply_clear");
   read_apply_clear();
}

static void
packwh_gates(void)
{
   static const char *const gates[] = {
      "LG1XX_PACK_WH_LEGACY", "LG1XX_CB_GEOM_HW49", "LG1XX_STRIDE_TRUTH", "LG1XX_PAD_256",
   };

   for (unsigned mask = 0; mask < 1u << COUNT(gates); mask++) {
      const struct lg1xx_pipe_fb_cbuf zero = { .base_va = VA };

      for (unsigned i = 0; i < COUNT(gates); i++)
         set_option(gates[i], mask & 1u << i ? "1" : NULL);
      CASE("cb_surface gates %u", mask);
      read_cb_surface();
      dirty(0);
      CASE("cb_surface zero %u", mask);
      lg1xx_state_map_cb_surface(state, &zero);
      result_state();
   }
}

static void
packwh_texts(void)
{
   for (unsigned i = 0; i < COUNT(switch_texts); i++) {
      set_option("LG1XX_TRACE", switch_texts[i]);
      CASE("cb_surface text %u", i);
      read_cb_surface();
   }
   setenv("LG1XX_TRACE", "1", 1);
   for (unsigned i = 0; i < COUNT(switch_texts); i++) {
      set_option("LG1XX_PACK_WH_LEGACY", switch_texts[i]);
      CASE("cb_surface legacy text %u", i);
      read_cb_surface();
   }
   setenv("LG1XX_PACK_WH_LEGACY", "1", 1);
   for (unsigned i = 0; i < COUNT(switch_texts); i++) {
      set_option("LG1XX_STRIDE_TRUTH", switch_texts[i]);
      CASE("cb_surface stride text %u", i);
      read_cb_surface();
   }
}

static void
packwh_skips(void)
{
   static struct scene scene;

   for (unsigned i = 0; i < 6; i++) {
      base_scene(&scene);
      if (i % 3 == 0)
         scene.in.cbuf = NULL;
      else if (i % 3 == 1)
         scene.cbuf.base_va = 0;
      else
         scene.in.flags = 0;
      if (i < 3) {
         CASE("apply skip %u", i);
         apply_case(&scene);
      } else {
         CASE("apply_clear skip %u", i);
         clear_scene(&scene, NULL);
         clear_case(&scene);
      }
   }
}

static const struct run {
   const char *name;
   void (*run)(void);
   const char *trace;
   const char *option, *value;
} runs[] = {
   { "srd", srd },
   { "tile", tile },
   { "detile", detile },
   { "apply", apply },
   { "clear", clear },
   { "parts", parts },
   { "consts", consts },
   { "options", options },
   { "arrays", arrays },
   { "tileperm-on", tileperm_on, "1" },
   { "tileperm-two", tileperm_on, "2" },
   { "tileperm-zero", tileperm_on, "0" },
   { "tileperm-empty", tileperm_on, "" },
   { "tileperm-late", tileperm_late },
   { "tileperm-refused", tileperm_refused, "1" },
   { "tileperm-short", tileperm_short, "1" },
   { "tileperm-unnamed", tileperm_unnamed, "1" },
   { "tileperm-macro", tileperm_on, "1", "LG1XX_TILE_MACRO_SWAP", "1" },
   { "tileperm-xy", tileperm_on, "1", "LG1XX_TILE_XY_SWAP", "1" },
   { "tileperm-readback", tileperm_on, "1", "LG1XX_TILE_PERM_UNIFY", "readback" },
   { "tileperm-off", tileperm_on, "1", "LG1XX_TILE_PERM_UNIFY", "off" },
   { "srd-dirty-vbo", srd_dirty_vbo, NULL, "LG1XX_SRD_BASE_MASK", "1" },
   { "srd-dirty-texbuf", srd_dirty_texbuf, NULL, "LG1XX_SRD_BASE_MASK", "1" },
   { "srd-dirty-bit", srd_dirty_bit, NULL, "LG1XX_SRD_BASE_MASK", "1" },
   { "srd-dirty-late", srd_dirty_late },
   { "packwh-calls", packwh_calls, "1" },
   { "packwh-gates", packwh_gates, "1" },
   { "packwh-texts", packwh_texts },
   { "packwh-skips", packwh_skips, "1" },
};

static const struct {
   const char *name, *macro_swap;
   unsigned w, h;
   uint32_t pitch_el;
   uint64_t src_bytes;
} guards[] = {
   { "guard-macro-swap", "1", 8, 1, 16, 279 },
   { "guard-last-band", NULL, 4, 5, 1, 63 },
   { "guard-narrow-pitch", NULL, 8, 4, 4, 127 },
   { "guard-pitch-wrap", NULL, 4, 4, 0x10000000, 63 },
   { "guard-height-wrap", NULL, 4, 0xfffffffd, 1, 64 },
};

int
main(int argc, char **argv)
{
   if (argc != 2 || prctl(PR_SET_DUMPABLE, 0) || dup2(STDOUT_FILENO, STDERR_FILENO) < 0 ||
       setvbuf(stdout, NULL, _IONBF, 0) || setvbuf(stderr, NULL, _IONBF, 0))
      return 2;
   reset_options();
   source_end = map_tail();
   targets_end = map_tail();
   inputs_end = map_tail();
   for (unsigned i = 0; i < COUNT(runs); i++)
      if (!strcmp(argv[1], runs[i].name)) {
         set_option("LG1XX_TRACE", runs[i].trace);
         if (runs[i].option)
            setenv(runs[i].option, runs[i].value, 1);
         runs[i].run();
         return 0;
      }
   for (unsigned i = 0; i < COUNT(guards); i++)
      if (!strcmp(argv[1], guards[i].name)) {
         uint8_t *dst = dirty_pixels();
         const uint64_t before = hash(pixels, sizeof(pixels));
         bool ok;

         set_option("LG1XX_TILE_MACRO_SWAP", guards[i].macro_swap);
         CASE("%s", guards[i].name);
         ok = lg1xx_detile_rgba8_pitch(source_end - guards[i].src_bytes, guards[i].src_bytes,
                                       guards[i].w, guards[i].h, guards[i].pitch_el, dst);
         put("result %d untouched %d", ok, hash(pixels, sizeof(pixels)) == before);
         finish();
         return 0;
      }
   return 2;
}
