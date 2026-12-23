#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "util/u_inlines.h"
#include "lg1xx_arena.h"
#include "lg1xx_context.h"
#include "lg1xx_readback.h"
#include "lg1xx_screen.h"
#include "lg1xx_state.h"
#include "lg1xx_surface.h"
#include "lg1xx_texture.h"
#include "winsys_fake_kernel.h"

int run_layout(struct pipe_context *ctx, const char *mode);
__typeof__(lg1xx_surface_level_offset) __real_lg1xx_surface_level_offset,
   __wrap_lg1xx_surface_level_offset;
__typeof__(lg1xx_surface_level_layer_stride) __real_lg1xx_surface_level_layer_stride,
   __wrap_lg1xx_surface_level_layer_stride;
__typeof__(lg1xx_surface_clear_zs_region_strided) __real_lg1xx_surface_clear_zs_region_strided,
   __wrap_lg1xx_surface_clear_zs_region_strided;
__typeof__(lg1xx_surface_mip_generate_layer) __real_lg1xx_surface_mip_generate_layer,
   __wrap_lg1xx_surface_mip_generate_layer;

__typeof__(lg1xx_texture_format_mapped) __real_lg1xx_texture_format_mapped,
   __wrap_lg1xx_texture_format_mapped;
__typeof__(lg1xx_texture_format_spec_note) __real_lg1xx_texture_format_spec_note,
   __wrap_lg1xx_texture_format_spec_note;
__typeof__(lg1xx_texture_image_format) __real_lg1xx_texture_image_format,
   __wrap_lg1xx_texture_image_format;
__typeof__(lg1xx_texture_srd_format) __real_lg1xx_texture_srd_format,
   __wrap_lg1xx_texture_srd_format;
__typeof__(lg1xx_texture_wrap) __real_lg1xx_texture_wrap, __wrap_lg1xx_texture_wrap;
__typeof__(lg1xx_texture_filter) __real_lg1xx_texture_filter, __wrap_lg1xx_texture_filter;
__typeof__(lg1xx_texture_last_level) __real_lg1xx_texture_last_level,
   __wrap_lg1xx_texture_last_level;
__typeof__(lg1xx_texture_mip_filter_word2) __real_lg1xx_texture_mip_filter_word2,
   __wrap_lg1xx_texture_mip_filter_word2;
__typeof__(lg1xx_texture_xy_filter_word2) __real_lg1xx_texture_xy_filter_word2,
   __wrap_lg1xx_texture_xy_filter_word2;
__typeof__(lg1xx_texture_pow2_pad) __real_lg1xx_texture_pow2_pad, __wrap_lg1xx_texture_pow2_pad;
__typeof__(lg1xx_cb_read) __real_lg1xx_cb_read, __wrap_lg1xx_cb_read;
__typeof__(lg1xx_cb_read_gated) __real_lg1xx_cb_read_gated, __wrap_lg1xx_cb_read_gated;

static uint64_t
hash_bytes(const uint8_t *bytes, uint64_t size)
{
   uint64_t hash = 0xcbf29ce484222325ull;

   for (uint64_t j = 0; j < size; j++)
      hash = (hash ^ bytes[j]) * 0x100000001b3ull;
   return hash;
}

static uint64_t
observe(const char *kind, unsigned argument, uint64_t value)
{
   char name[32];

   snprintf(name, sizeof(name), "layout_%s_%u", kind, argument);
   fake_kernel_observe(name, value);
   return value;
}

uint64_t
__wrap_lg1xx_surface_level_offset(const struct pipe_resource *res, unsigned level)
{
   return observe("offset", level, __real_lg1xx_surface_level_offset(res, level));
}

uint64_t
__wrap_lg1xx_surface_level_layer_stride(const struct pipe_resource *res, unsigned level)
{
   return observe("stride", level, __real_lg1xx_surface_level_layer_stride(res, level));
}

void
__wrap_lg1xx_surface_clear_zs_region_strided(uint8_t *map, uint64_t map_size,
                                             const struct pipe_resource *res,
                                             enum pipe_format format, unsigned level,
                                             unsigned first_layer, unsigned last_layer,
                                             unsigned clear_flags, double depth,
                                             unsigned stencil, unsigned dstx, unsigned dsty,
                                             unsigned width, unsigned height,
                                             unsigned stride_override,
                                             uint64_t layer_stride_override)
{
   fake_kernel_observe("layout_clear_size", map_size);
   fake_kernel_observe("layout_clear_level", level);
   fake_kernel_observe("layout_clear_layers", (uint64_t)first_layer << 32 | last_layer);
   fake_kernel_observe("layout_clear_stride", stride_override);
   fake_kernel_observe("layout_clear_layer_stride", layer_stride_override);
   __real_lg1xx_surface_clear_zs_region_strided(map, map_size, res, format, level, first_layer,
                                                last_layer, clear_flags, depth, stencil, dstx,
                                                dsty, width, height, stride_override,
                                                layer_stride_override);
}

void
__wrap_lg1xx_surface_mip_generate_layer(uint8_t *map, uint64_t map_size,
                                        uint64_t src_offset, unsigned src_stride,
                                        unsigned sw, unsigned sh,
                                        uint64_t dst_offset, unsigned dst_stride,
                                        unsigned dw, unsigned dh,
                                        enum pipe_format format)
{
   fake_kernel_observe("layout_mip_size", map_size);
   fake_kernel_observe("layout_mip_src", src_offset);
   fake_kernel_observe("layout_mip_src_stride", src_stride);
   fake_kernel_observe("layout_mip_src_extent", (uint64_t)sw << 32 | sh);
   fake_kernel_observe("layout_mip_dst", dst_offset);
   fake_kernel_observe("layout_mip_dst_stride", dst_stride);
   fake_kernel_observe("layout_mip_dst_extent", (uint64_t)dw << 32 | dh);
   fake_kernel_observe("layout_mip_format", format);
   __real_lg1xx_surface_mip_generate_layer(map, map_size, src_offset, src_stride, sw, sh,
                                           dst_offset, dst_stride, dw, dh, format);
}

bool
__wrap_lg1xx_texture_format_mapped(unsigned pipe_fmt)
{
   return observe("tex_mapped", pipe_fmt, __real_lg1xx_texture_format_mapped(pipe_fmt));
}

const char *
__wrap_lg1xx_texture_format_spec_note(unsigned pipe_fmt)
{
   const char *note = __real_lg1xx_texture_format_spec_note(pipe_fmt);

   observe("tex_note", pipe_fmt, hash_bytes((const uint8_t *)note, strlen(note) + 1));
   return note;
}

void
__wrap_lg1xx_texture_image_format(enum pipe_format fmt, uint32_t *out_dfmt, uint32_t *out_nfmt)
{
   __real_lg1xx_texture_image_format(fmt, out_dfmt, out_nfmt);
   observe("tex_image", fmt, (uint64_t)*out_dfmt << 32 | *out_nfmt);
}

uint32_t
__wrap_lg1xx_texture_srd_format(enum pipe_format fmt)
{
   return observe("tex_srd", fmt, __real_lg1xx_texture_srd_format(fmt));
}

uint32_t
__wrap_lg1xx_texture_wrap(enum pipe_tex_wrap w)
{
   return observe("tex_wrap", w, __real_lg1xx_texture_wrap(w));
}

uint32_t
__wrap_lg1xx_texture_filter(const struct pipe_sampler_state *s)
{
   return observe("tex_filter", s ? s->min_img_filter : 2, __real_lg1xx_texture_filter(s));
}

unsigned
__wrap_lg1xx_texture_last_level(const struct pipe_sampler_view *view)
{
   return observe("tex_last_level",
                  view->u.tex.first_level << 16 | view->u.tex.last_level << 8 |
                     view->texture->last_level,
                  __real_lg1xx_texture_last_level(view));
}

uint32_t
__wrap_lg1xx_texture_mip_filter_word2(enum pipe_tex_mipfilter mf)
{
   return observe("tex_mip_filter", mf, __real_lg1xx_texture_mip_filter_word2(mf));
}

uint32_t
__wrap_lg1xx_texture_xy_filter_word2(enum pipe_tex_filter mag, enum pipe_tex_filter min)
{
   return observe("tex_xy_filter", mag << 1 | min,
                  __real_lg1xx_texture_xy_filter_word2(mag, min));
}

uint32_t
__wrap_lg1xx_texture_pow2_pad(const struct pipe_resource *tex)
{
   return observe("tex_pow2_pad", tex->last_level, __real_lg1xx_texture_pow2_pad(tex));
}

static bool counts_sleeps;
static unsigned sleeps;
static uint32_t *late_word;
int __real_usleep(useconds_t usec);
int __wrap_usleep(useconds_t usec);

int
__wrap_usleep(useconds_t usec)
{
   if (late_word) {
      *late_word = 1;
      return 0;
   }
   if (!counts_sleeps)
      return __real_usleep(usec);
   sleeps++;
   return 0;
}

static void
fill_all_but_one_word(struct lg1xx_bo *bo)
{
   uint32_t *map = lg1xx_bo_map(bo);

   if (map == MAP_FAILED)
      return;
   for (uint64_t j = 0; j < lg1xx_bo_size(bo) / 4; j++)
      map[j] = 0xff000000u | j;
   late_word = &map[77];
   *late_word = 0;
}

static bool
observe_readback(bool settled, const struct lg1xx_cb_read_result *result)
{
   late_word = NULL;
   fake_kernel_observe("layout_read_nonzero", result->nonzero);
   fake_kernel_observe("layout_read_total", result->total);
   fake_kernel_observe("layout_read_elapsed", result->elapsed_ms);
   fake_kernel_observe("layout_read_flags",
                       result->fence_ok << 2 | result->settled << 1 | settled);
   return settled;
}

bool
__wrap_lg1xx_cb_read(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence, unsigned deadline_ms,
                     unsigned poll_ms, struct lg1xx_cb_read_result *out)
{
   fill_all_but_one_word(cb_bo);
   return observe_readback(__real_lg1xx_cb_read(cb_bo, fence, deadline_ms, poll_ms, out), out);
}

bool
__wrap_lg1xx_cb_read_gated(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence,
                           unsigned deadline_ms, unsigned poll_ms, const char *gate_opt,
                           const char *sentinel_opt, uint32_t sentinel,
                           struct lg1xx_cb_read_result *out)
{
   fill_all_but_one_word(cb_bo);
   return observe_readback(__real_lg1xx_cb_read_gated(cb_bo, fence, deadline_ms, poll_ms,
                                                      gate_opt, sentinel_opt, sentinel, out),
                           out);
}

struct depth_route {
   const char *mode;
   enum pipe_format format;
   unsigned level, first_layer, last_layer, flags;
   unsigned x, y, width, height;
   uint32_t stride;
   size_t word_at;
};

static const struct depth_route depth_routes[] = {
   { "layout-clear-level", PIPE_FORMAT_Z24_UNORM_S8_UINT, 1, 1, 1, PIPE_CLEAR_DEPTH,
     4, 2, 10, 12, 0, 0x6cd0 },
   { "layout-clear-padded", PIPE_FORMAT_Z24X8_UNORM, 0, 0, 1, PIPE_CLEAR_DEPTHSTENCIL,
     4, 2, 10, 12, 0, 0x210 },
   { "layout-clear-tiled", PIPE_FORMAT_Z24_UNORM_S8_UINT, 0, 1, 1, PIPE_CLEAR_DEPTHSTENCIL,
     0, 0, 48, 64, 0, 0x3000 },
   { "layout-clear-tiled-merge", PIPE_FORMAT_Z24_UNORM_S8_UINT, 0, 0, 0, PIPE_CLEAR_DEPTH,
     0, 0, 48, 64, 0, 0 },
   { "layout-clear-tiled-view", PIPE_FORMAT_Z24X8_UNORM, 0, 0, 0, PIPE_CLEAR_DEPTHSTENCIL,
     0, 0, 48, 64, 192, 0 },
   { "layout-clear-narrow", PIPE_FORMAT_Z24_UNORM_S8_UINT, 0, 0, 0, PIPE_CLEAR_DEPTHSTENCIL,
     0, 0, 48, 64, 160, 0 },
};

static int
clear_depth(struct pipe_context *ctx, const struct depth_route *route)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D_ARRAY,
      .format = PIPE_FORMAT_Z24_UNORM_S8_UINT,
      .width0 = 48,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 2,
      .last_level = 1,
      .bind = PIPE_BIND_DEPTH_STENCIL,
   };
   struct pipe_resource *res = ctx->screen->resource_create(ctx->screen, &templ);
   int result = 0;

   if (!res)
      return 21;

   struct lg1xx_bo *bo = lg1xx_resource(res)->bo;
   const uint64_t size = lg1xx_bo_size(bo);
   uint8_t *map = lg1xx_bo_map(bo);

   if (map == MAP_FAILED || route->word_at + sizeof(uint32_t) > size) {
      result = 25;
   } else {
      struct pipe_surface surface = {
         .format = route->format,
         .texture = res,
         .level = route->level,
         .first_layer = route->first_layer,
         .last_layer = route->last_layer,
      };
      uint32_t word;

      for (uint64_t j = 0; j < size; j++)
         map[j] = (uint8_t)(j * 37u + 11u);
      if (route->stride)
         lg1xx_resource(res)->stride = route->stride;
      ctx->clear_depth_stencil(ctx, &surface, route->flags, 0.25, 0xc3,
                               route->x, route->y, route->width, route->height, false);
      memcpy(&word, map + route->word_at, sizeof(word));
      fake_kernel_observe("layout_clear_word", word);
      fake_kernel_observe("layout_clear_hash", hash_bytes(map, size));
   }
   pipe_resource_reference(&res, NULL);
   return result;
}

static void
run_blit(struct pipe_context *ctx, struct pipe_resource *src, enum pipe_format src_format,
         unsigned src_level, const struct pipe_box *src_box, struct pipe_resource *dst,
         enum pipe_format dst_format, unsigned dst_level, const struct pipe_box *dst_box)
{
   const struct pipe_blit_info blit = {
      .src = { .resource = src, .level = src_level, .box = *src_box, .format = src_format },
      .dst = { .resource = dst, .level = dst_level, .box = *dst_box, .format = dst_format },
      .mask = PIPE_MASK_RGBA,
      .filter = PIPE_TEX_FILTER_NEAREST,
   };

   ctx->blit(ctx, &blit);
}

static uint8_t *
map_texels(struct pipe_context *ctx, struct pipe_resource *res, unsigned level,
           const struct pipe_box *box, struct pipe_transfer **transfer)
{
   uint8_t *texels = res->target == PIPE_BUFFER
                        ? ctx->buffer_map(ctx, res, level, PIPE_MAP_WRITE, box, transfer)
                        : ctx->texture_map(ctx, res, level, PIPE_MAP_WRITE, box, transfer);

   if (texels) {
      fake_kernel_observe("layout_access_stride", (*transfer)->stride);
      fake_kernel_observe("layout_access_layer_stride", (*transfer)->layer_stride);
   }
   return texels;
}

static int
access_level(struct pipe_context *ctx, const char *path)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D_ARRAY,
      .format = PIPE_FORMAT_R8G8B8A8_UNORM,
      .width0 = 64,
      .height0 = 32,
      .depth0 = 1,
      .array_size = 3,
      .last_level = 3,
      .bind = PIPE_BIND_SAMPLER_VIEW,
   };
   const struct pipe_box part1 = { .x = 3, .y = 1, .z = 1, .width = 5, .height = 3, .depth = 2 };
   const struct pipe_box part2 = { .x = 4, .y = 3, .z = 1, .width = 6, .height = 4, .depth = 2 };
   const struct pipe_box part3 = { .x = 1, .y = 1, .z = 0, .width = 5, .height = 3, .depth = 2 };
   const struct pipe_box wide3 = { .x = 1, .y = 0, .z = 1, .width = 6, .height = 4, .depth = 2 };
   const struct pipe_box upload3 = { .x = 2, .y = 1, .z = 1, .width = 4, .height = 2, .depth = 2 };
   const struct pipe_box small1 = { .x = 5, .y = 6, .z = 0, .width = 6, .height = 4, .depth = 2 };
   const struct pipe_box small2 = { .x = 2, .y = 1, .z = 0, .width = 5, .height = 3, .depth = 2 };
   const struct pipe_box large1 = { .x = 9, .y = 7, .z = 1, .width = 5, .height = 3, .depth = 2 };
   struct pipe_resource small_templ = templ;
   struct pipe_resource *res = ctx->screen->resource_create(ctx->screen, &templ);
   struct pipe_resource *small, *buffer;

   small_templ.width0 = 32;
   small_templ.last_level = 2;
   small = ctx->screen->resource_create(ctx->screen, &small_templ);
   buffer = pipe_buffer_create(ctx->screen, 0, PIPE_USAGE_DEFAULT, 1020);
   int result = 0;

   if (!res || !small || !buffer) {
      result = 21;
      goto out;
   }

   const uint64_t size = lg1xx_bo_size(lg1xx_resource(res)->bo);
   uint8_t *map = lg1xx_bo_map(lg1xx_resource(res)->bo);
   const uint64_t small_size = lg1xx_bo_size(lg1xx_resource(small)->bo);
   uint8_t *small_map = lg1xx_bo_map(lg1xx_resource(small)->bo);
   uint8_t *bytes = lg1xx_bo_map(lg1xx_resource(buffer)->bo);
   uint8_t data[256];

   if (map == MAP_FAILED || small_map == MAP_FAILED || bytes == MAP_FAILED) {
      result = 25;
      goto out;
   }
   for (uint64_t j = 0; j < size; j++)
      map[j] = (uint8_t)(j * 37u + (j >> 8) * 11u);
   for (uint64_t j = 0; j < small_size; j++)
      small_map[j] = (uint8_t)(j * 29u + 7u);
   for (unsigned j = 0; j < buffer->width0; j++)
      bytes[j] = (uint8_t)(j * 5u + 3u);
   for (unsigned j = 0; j < sizeof(data); j++)
      data[j] = (uint8_t)(j * 3u + 1u);
   counts_sleeps = true;

   if (strcmp(path, "subdata") == 0) {
      ctx->texture_subdata(ctx, res, 3, PIPE_MAP_WRITE, &upload3, data, 40, 96);
   } else if (strcmp(path, "map") == 0) {
      const struct {
         unsigned level;
         struct pipe_box box;
      } maps[] = {
         { 1, { .x = 4, .y = 2, .z = 1, .width = 8, .height = 4, .depth = 2 } },
         { 3, upload3 },
         { 0, { .x = 4, .y = 2, .z = 1, .width = 8, .height = 4, .depth = 1 } },
      };
      const struct pipe_box range = { .x = 5, .width = 8, .height = 1, .depth = 1 };
      struct pipe_transfer *transfer;
      uint8_t *texels;

      for (unsigned i = 0; i < ARRAY_SIZE(maps); i++) {
         const struct pipe_box *box = &maps[i].box;

         if (maps[i].level == 0)
            lg1xx_resource(res)->stride = 0x140;
         texels = map_texels(ctx, res, maps[i].level, box, &transfer);
         if (!texels) {
            result = 26;
            goto out;
         }
         for (int z = 0; z < box->depth; z++) {
            for (int y = 0; y < box->height; y++)
               memcpy(texels + z * transfer->layer_stride + y * transfer->stride,
                      data + z * 16 + y * 40, box->width * 4);
         }
         ctx->texture_unmap(ctx, transfer);
      }
      texels = map_texels(ctx, buffer, 0, &range, &transfer);
      if (!texels) {
         result = 26;
         goto out;
      }
      fake_kernel_observe("layout_access_buffer_at", texels - bytes);
      ctx->buffer_unmap(ctx, transfer);
   } else if (strcmp(path, "copy") == 0) {
      memset(map, 0, 4);
      memset(small_map, 0, 4);
      ctx->resource_copy_region(ctx, res, 3, 1, 1, 0, res, 1, &part1);
      ctx->resource_copy_region(ctx, res, 2, 4, 3, 1, res, 3, &wide3);
      ctx->resource_copy_region(ctx, small, 1, 5, 6, 0, res, 3, &wide3);
      ctx->resource_copy_region(ctx, res, 1, 9, 7, 1, small, 2, &small2);
      fake_kernel_observe("layout_access_small_hash", hash_bytes(small_map, small_size));
   } else if (strcmp(path, "buffer") == 0) {
      const struct pipe_box box = { .x = 1, .y = 1, .z = 0, .width = 6, .height = 3, .depth = 2 };
      const struct pipe_box base = { .x = 2, .y = 3, .z = 1, .width = 4, .height = 2, .depth = 1 };

      memset(map, 0, 4);
      ctx->image_copy_buffer(ctx, res, buffer, 16, 48, 0, 3, &upload3);
      ctx->image_copy_buffer(ctx, buffer, res, 512, 40, 0, 3, &box);
      ctx->image_copy_buffer(ctx, buffer, res, 800, 16, 0, 0, &base);
      fake_kernel_observe("layout_access_buffer", hash_bytes(bytes, buffer->width0));
   } else if (strcmp(path, "blit") == 0) {
      const struct pipe_box level0 = { .z = 1, .width = 64, .height = 32, .depth = 2 };
      const struct pipe_box block3 = { .z = 1, .width = 8, .height = 4, .depth = 2 };
      const struct pipe_box block1 = { .y = 11, .z = 1, .width = 8, .height = 4, .depth = 2 };
      const struct pipe_box level1 = { .z = 1, .width = 32, .height = 16, .depth = 2 };

      run_blit(ctx, res, res->format, 0, &level0, res, res->format, 1, &level1);
      memset(map, 0, 4);
      memset(small_map, 0, 4);
      run_blit(ctx, res, res->format, 1, &part1, res, res->format, 3, &part3);
      run_blit(ctx, res, res->format, 3, &wide3, res, res->format, 2, &part2);
      run_blit(ctx, res, PIPE_FORMAT_B8G8R8A8_UNORM, 3, &wide3, small, small->format, 1, &small1);
      run_blit(ctx, small, small->format, 2, &small2, res, res->format, 1, &large1);
      run_blit(ctx, res, PIPE_FORMAT_R8G8_B8G8_422_UNORM, 3, &block3, small,
               PIPE_FORMAT_R8G8_B8G8_422_UNORM, 1, &block1);
      fake_kernel_observe("layout_access_small_hash", hash_bytes(small_map, small_size));
   } else if (strcmp(path, "refuse") == 0) {
      const struct pipe_box src = { .width = 8, .height = 8, .depth = 1 };
      const struct pipe_box right = { .x = 2, .width = 4, .height = 4, .depth = 1 };
      const struct pipe_box deep = { .width = 8, .height = 8, .depth = 2 };
      const struct pipe_box mirrored = { .x = 16, .width = -8, .height = 8, .depth = 1 };
      const struct pipe_box dst = { .y = 8, .width = 4, .height = 4, .depth = 1 };
      const struct pipe_box scaled[] = {
         { .y = 8, .width = 8, .height = 4, .depth = 1 },
         { .y = 8, .width = 4, .height = 8, .depth = 1 },
      };

      run_blit(ctx, res, PIPE_FORMAT_R8_G8B8_420_UNORM, 0, &src, res, res->format, 0, &dst);
      run_blit(ctx, res, res->format, 0, &src, res, PIPE_FORMAT_R8_G8B8_420_UNORM, 0, &dst);
      for (unsigned i = 0; i < ARRAY_SIZE(scaled); i++) {
         run_blit(ctx, res, PIPE_FORMAT_R8G8_B8G8_422_UNORM, 0, &src, res, res->format, 0,
                  &scaled[i]);
         run_blit(ctx, res, res->format, 0, &src, res, PIPE_FORMAT_R8G8_B8G8_422_UNORM, 0,
                  &scaled[i]);
      }
      run_blit(ctx, res, PIPE_FORMAT_R8G8_B8G8_422_UNORM, 0, &right, res, res->format, 0, &dst);
      run_blit(ctx, res, res->format, 0, &dst, res, PIPE_FORMAT_R8G8_B8G8_422_UNORM, 0, &right);
      run_blit(ctx, res, res->format, 0, &deep, res, res->format, 0, &dst);
      run_blit(ctx, res, res->format, 0, &mirrored, res, res->format, 0, &dst);
   } else {
      result = 23;
   }
   fake_kernel_observe("layout_access_sleeps", sleeps);
   fake_kernel_observe("layout_access_size", size);
   fake_kernel_observe("layout_access_hash", hash_bytes(map, size));
out:
   pipe_resource_reference(&buffer, NULL);
   pipe_resource_reference(&small, NULL);
   pipe_resource_reference(&res, NULL);
   return result;
}

static int
generate_mipmap(struct pipe_context *ctx, enum pipe_format view_format)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D_ARRAY,
      .format = PIPE_FORMAT_R8G8B8A8_UNORM,
      .width0 = 48,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 4,
      .last_level = 3,
      .bind = PIPE_BIND_SAMPLER_VIEW,
   };
   struct pipe_resource *res = ctx->screen->resource_create(ctx->screen, &templ);
   int result = 0;

   if (!res)
      return 21;

   struct lg1xx_bo *bo = lg1xx_resource(res)->bo;
   const uint64_t size = lg1xx_bo_size(bo);
   uint8_t *map = lg1xx_bo_map(bo);

   if (map == MAP_FAILED) {
      result = 25;
   } else {
      for (uint64_t j = 0; j < size; j++)
         map[j] = (uint8_t)(j * 37u + 11u);
      for (unsigned base = 0; base < 2; base++)
         fake_kernel_observe("layout_mip_result",
                             ctx->generate_mipmap(ctx, res, view_format, base, base + 1, 1, 2));
      fake_kernel_observe("layout_mip_hash", hash_bytes(map, size));
   }
   pipe_resource_reference(&res, NULL);
   return result;
}

static struct pipe_resource *
create_texture(struct pipe_context *ctx, enum pipe_format format)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D,
      .format = format,
      .width0 = 64,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 1,
      .last_level = 3,
      .bind = PIPE_BIND_SAMPLER_VIEW,
   };

   return ctx->screen->resource_create(ctx->screen, &templ);
}

static int
draw_textured(struct pipe_context *ctx, struct pipe_resource *res, bool with_sampler,
              bool with_swizzle)
{
   const struct pipe_sampler_view templ = {
      .format = res->format,
      .target = res->target,
      .swizzle_r = with_swizzle ? PIPE_SWIZZLE_Z : PIPE_SWIZZLE_X,
      .swizzle_g = PIPE_SWIZZLE_Y,
      .swizzle_b = with_swizzle ? PIPE_SWIZZLE_X : PIPE_SWIZZLE_Z,
      .swizzle_a = with_swizzle ? PIPE_SWIZZLE_1 : PIPE_SWIZZLE_W,
      .u.tex.first_level = 1,
      .u.tex.last_level = res->last_level,
   };
   const struct pipe_sampler_state sampler_templ = {
      .wrap_s = PIPE_TEX_WRAP_CLAMP_TO_EDGE,
      .wrap_t = PIPE_TEX_WRAP_MIRROR_REPEAT,
      .wrap_r = PIPE_TEX_WRAP_CLAMP_TO_BORDER,
      .min_img_filter = PIPE_TEX_FILTER_LINEAR,
      .mag_img_filter = PIPE_TEX_FILTER_NEAREST,
      .min_mip_filter = PIPE_TEX_MIPFILTER_LINEAR,
   };
   const struct pipe_draw_info info = { .mode = MESA_PRIM_TRIANGLES, .instance_count = 1 };
   const struct pipe_draw_start_count_bias draw = { .count = 3 };
   struct pipe_sampler_view *view = ctx->create_sampler_view(ctx, res, &templ);
   void *sampler = NULL;

   if (!view)
      return 22;
   if (with_sampler) {
      sampler = ctx->create_sampler_state(ctx, &sampler_templ);
      ctx->bind_sampler_states(ctx, MESA_SHADER_FRAGMENT, 0, 1, &sampler);
   }
   ctx->set_sampler_views(ctx, MESA_SHADER_FRAGMENT, 0, 1, 0, &view);
   ctx->draw_vbo(ctx, &info, 0, NULL, &draw, 1);
   ctx->set_sampler_views(ctx, MESA_SHADER_FRAGMENT, 0, 1, 0, NULL);
   pipe_sampler_view_reference(&view, NULL);
   if (with_sampler) {
      ctx->bind_sampler_states(ctx, MESA_SHADER_FRAGMENT, 0, 1, (void *[]){ NULL });
      ctx->delete_sampler_state(ctx, sampler);
   }
   return 0;
}

static int
clear_and_draw(struct pipe_context *ctx)
{
   const union pipe_color_union color = { .f = { 0.25f, 0.5f, 0.75f, 1.0f } };
   const struct pipe_draw_info info = { .mode = MESA_PRIM_TRIANGLES, .instance_count = 1 };
   const struct pipe_draw_start_count_bias draw = { .count = 3 };

   ctx->clear(ctx, PIPE_CLEAR_COLOR0, ~0u, 255, NULL, &color, 1, 0);
   ctx->draw_vbo(ctx, &info, 0, NULL, &draw, 1);
   return 0;
}

static int
draw_attributes(struct pipe_context *ctx)
{
   static const uint32_t fs_code[] = { 0xf5000001, 0xf5000002, 0xf5000003 };
   static const uint32_t vs_code[] = { 1, 2, 3, 4, 0x55000005, 0x55000006 };
   static struct lg1xx_shader fs = {
      .code = fs_code,
      .code_size = sizeof(fs_code),
      .num_dwords = ARRAY_SIZE(fs_code),
      .config = { 0xf0, 0xf1, 0xf2, 0xf3 },
   };
   static struct lg1xx_shader vs = {
      .code = vs_code,
      .code_size = sizeof(vs_code),
      .num_dwords = ARRAY_SIZE(vs_code),
      .config = { 0x50, 0x51, 0x52, 0x53 },
   };
   const struct pipe_draw_info info = { .mode = MESA_PRIM_TRIANGLES, .instance_count = 1 };
   const struct pipe_draw_start_count_bias draw = { .count = 3 };
   struct pipe_vertex_element elements[4] = { 0 };
   struct pipe_vertex_buffer buffer = { 0 };
   void *layout;

   for (unsigned i = 0; i < ARRAY_SIZE(elements); i++) {
      elements[i].src_offset = 8 * i;
      elements[i].src_stride = 32;
      elements[i].src_format = i == 3 ? PIPE_FORMAT_R32G32B32_FLOAT : PIPE_FORMAT_R32G32_FLOAT;
   }
   buffer.buffer.resource =
      pipe_buffer_create(ctx->screen, PIPE_BIND_VERTEX_BUFFER, PIPE_USAGE_DEFAULT, 4096);
   if (!buffer.buffer.resource)
      return 21;
   layout = ctx->create_vertex_elements_state(ctx, ARRAY_SIZE(elements), elements);
   ctx->bind_vertex_elements_state(ctx, layout);
   ctx->set_vertex_buffers(ctx, 1, &buffer);
   ctx->bind_fs_state(ctx, &fs);
   ctx->bind_vs_state(ctx, &vs);
   ctx->draw_vbo(ctx, &info, 0, NULL, &draw, 1);
   ctx->bind_fs_state(ctx, NULL);
   ctx->bind_vs_state(ctx, NULL);
   ctx->set_vertex_buffers(ctx, 0, NULL);
   pipe_resource_reference(&buffer.buffer.resource, NULL);
   ctx->bind_vertex_elements_state(ctx, NULL);
   ctx->delete_vertex_elements_state(ctx, layout);
   return 0;
}

static int
import_and_draw(struct pipe_context *ctx)
{
   const uint32_t descriptor[] = { 0x010c3c00, 1 };
   uint32_t snapshot[0x4000];
   char path[32];
   int fd = memfd_create("arena", 0);

   for (unsigned i = 0; i < ARRAY_SIZE(snapshot); i++)
      snapshot[i] = i * 0x9e3779b1u;
   memcpy(&snapshot[0xe0 / 4], descriptor, sizeof(descriptor));
   snprintf(path, sizeof(path), "/proc/self/fd/%d", fd);
   if (fd < 0 || write(fd, snapshot, sizeof(snapshot)) != sizeof(snapshot) ||
       setenv("LG1XX_ARENA_IMPORT", path, 1))
      return 26;
   int result = draw_attributes(ctx);

   close(fd);
   return result;
}

static int
observe_arena(struct pipe_context *ctx, int result)
{
   static const unsigned offsets[] = {
      0xe0, 0xe8, 0xf0, 0xf8, 0x1700, 0x1708, 0x1710, 0x1720, 0x1730, 0x1738,
      0x2800, 0x2808, 0x2c00, 0x2c10,
   };
   const struct lg1xx_arena *arena = lg1xx_context(ctx)->arena;

   if (result || !arena)
      return result ? result : 27;
   for (unsigned i = 0; i < ARRAY_SIZE(offsets); i++) {
      uint64_t words;

      memcpy(&words, (const uint8_t *)arena->map + offsets[i], sizeof(words));
      observe("arena", offsets[i], words);
   }
   fake_kernel_observe("layout_arena_va", arena->va);
   fake_kernel_observe("layout_arena_hash", hash_bytes(arena->map, arena->size));
   return 0;
}

static int
observe_state(struct pipe_context *ctx, int result)
{
   const struct lg1xx_context *lg1xx = lg1xx_context(ctx);
   const struct {
      const char *name;
      struct lg1xx_bo *bo;
   } shaders[] = {
      { "layout_state_draw1_vs", lg1xx->draw1_vs_tex_bo },
      { "layout_state_draw1_fs", lg1xx->draw1_fs_tex_bo },
      { "layout_state_draw2_vs", lg1xx->draw2_vs_tex_bo },
      { "layout_state_draw2_fs", lg1xx->draw2_fs_tex_bo },
   };

   if (result || !lg1xx->arena)
      return result ? result : 27;
   fake_kernel_observe("layout_state_arena",
                       hash_bytes(lg1xx->arena->map, lg1xx->arena->size));
   for (unsigned i = 0; i < ARRAY_SIZE(shaders); i++) {
      const uint8_t *map = shaders[i].bo ? lg1xx_bo_map(shaders[i].bo) : NULL;

      if (map == MAP_FAILED)
         return 25;
      if (map)
         fake_kernel_observe(shaders[i].name, hash_bytes(map, lg1xx_bo_size(shaders[i].bo)));
   }
   return 0;
}

static struct pipe_resource *
create_target(struct pipe_context *ctx, enum pipe_format format, unsigned bind)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D,
      .format = format,
      .width0 = 100,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 1,
      .bind = bind,
   };

   return ctx->screen->resource_create(ctx->screen, &templ);
}

static int
observe_read(struct pipe_context *ctx, struct pipe_resource *res, const char *name)
{
   const struct pipe_box box = { .width = res->width0, .height = res->height0, .depth = 1 };
   struct pipe_transfer *transfer;
   const uint8_t *texels = ctx->texture_map(ctx, res, 0, PIPE_MAP_READ, &box, &transfer);

   if (!texels)
      return 26;
   fake_kernel_observe("layout_state_read_stride", transfer->stride);
   fake_kernel_observe(name, hash_bytes(texels, (uint64_t)transfer->stride * res->height0));
   ctx->texture_unmap(ctx, transfer);
   return 0;
}

static int
observe_ib(void)
{
   uint8_t text[8192];
   FILE *file = fopen(getenv("LG1XX_IB_DUMP_FILE"), "r");

   if (!file)
      return 28;
   size_t size = fread(text, 1, sizeof(text), file);

   fclose(file);
   fake_kernel_observe("layout_state_ib", hash_bytes(text, size));
   return 0;
}

static void
draw_with_state(struct pipe_context *ctx, struct pipe_resource *color, struct pipe_resource *depth)
{
   static const float vs_constants[] = {
      1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
   };
   static const float fs_constants[] = { 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32 };
   const struct pipe_constant_buffer vs_buffer = {
      .buffer_size = sizeof(vs_constants), .user_buffer = vs_constants,
   };
   const struct pipe_constant_buffer fs_buffer = {
      .buffer_size = sizeof(fs_constants), .user_buffer = fs_constants,
   };
   const struct pipe_framebuffer_state framebuffer = {
      .width = color->width0,
      .height = color->height0,
      .nr_cbufs = 1,
      .cbufs[0] = { .texture = color, .format = color->format },
      .zsbuf = { .texture = depth, .format = depth->format },
   };
   const struct pipe_blend_state blend_templ = {
      .rt[0] = {
         .blend_enable = 1,
         .rgb_func = PIPE_BLEND_ADD,
         .rgb_src_factor = PIPE_BLENDFACTOR_SRC_ALPHA,
         .rgb_dst_factor = PIPE_BLENDFACTOR_INV_SRC_ALPHA,
         .alpha_func = PIPE_BLEND_SUBTRACT,
         .alpha_src_factor = PIPE_BLENDFACTOR_ONE,
         .alpha_dst_factor = PIPE_BLENDFACTOR_DST_ALPHA,
         .colormask = PIPE_MASK_RGBA,
      },
   };
   const struct pipe_depth_stencil_alpha_state dsa_templ = {
      .depth_enabled = 1,
      .depth_writemask = 1,
      .depth_func = PIPE_FUNC_LEQUAL,
   };
   const struct pipe_rasterizer_state rasterizer_templ = { .cull_face = PIPE_FACE_BACK };
   const struct pipe_viewport_state viewport = {
      .scale = { 40.0f, -24.0f, 0.375f }, .translate = { 52.0f, 30.0f, 0.5f },
   };
   const struct pipe_draw_info info = { .mode = MESA_PRIM_TRIANGLES, .instance_count = 1 };
   const struct pipe_draw_start_count_bias draws[] = {
      { .start = 0, .count = 3 }, { .start = 6, .count = 9 },
   };
   void *blend = ctx->create_blend_state(ctx, &blend_templ);
   void *dsa = ctx->create_depth_stencil_alpha_state(ctx, &dsa_templ);
   void *rasterizer = ctx->create_rasterizer_state(ctx, &rasterizer_templ);

   ctx->set_framebuffer_state(ctx, &framebuffer);
   ctx->bind_blend_state(ctx, blend);
   ctx->bind_depth_stencil_alpha_state(ctx, dsa);
   ctx->bind_rasterizer_state(ctx, rasterizer);
   ctx->set_viewport_states(ctx, 0, 1, &viewport);
   ctx->set_constant_buffer(ctx, MESA_SHADER_VERTEX, 0, &vs_buffer);
   ctx->set_constant_buffer(ctx, MESA_SHADER_FRAGMENT, 0, &fs_buffer);
   ctx->draw_vbo(ctx, &info, 0, NULL, draws, ARRAY_SIZE(draws));
   ctx->set_constant_buffer(ctx, MESA_SHADER_VERTEX, 0, NULL);
   ctx->set_constant_buffer(ctx, MESA_SHADER_FRAGMENT, 0, NULL);
   ctx->bind_blend_state(ctx, NULL);
   ctx->bind_depth_stencil_alpha_state(ctx, NULL);
   ctx->bind_rasterizer_state(ctx, NULL);
   ctx->delete_blend_state(ctx, blend);
   ctx->delete_depth_stencil_alpha_state(ctx, dsa);
   ctx->delete_rasterizer_state(ctx, rasterizer);
}

static int
draw_and_present(struct pipe_context *ctx)
{
   const struct pipe_framebuffer_state no_framebuffer = { 0 };
   struct pipe_resource *color =
      create_target(ctx, PIPE_FORMAT_R8G8B8A8_UNORM, PIPE_BIND_RENDER_TARGET | PIPE_BIND_SCANOUT);
   struct pipe_resource *depth =
      create_target(ctx, PIPE_FORMAT_Z24_UNORM_S8_UINT, PIPE_BIND_DEPTH_STENCIL);
   int result = 21;

   if (color && depth) {
      struct lg1xx_resource *target = lg1xx_resource(color);
      const uint64_t size = lg1xx_bo_size(target->bo);
      const uint32_t stride = target->stride;
      uint32_t *map = lg1xx_bo_map(target->bo);

      if (map == MAP_FAILED) {
         result = 25;
         goto out;
      }
      for (uint64_t j = 0; j < size / 4; j++)
         map[j] = (uint32_t)j * 0x9e3779b1u;
      draw_with_state(ctx, color, depth);
      result = observe_state(ctx, 0);
      if (!result)
         result = observe_ib();
      if (!result)
         result = observe_read(ctx, color, "layout_state_read");
      target->stride = 0;
      if (!result)
         result = observe_read(ctx, color, "layout_state_read_no_stride");
      target->stride = stride;
      ctx->flush(ctx, NULL, 0);
      fake_kernel_observe("layout_state_present", hash_bytes((const uint8_t *)map, size));
      ctx->set_framebuffer_state(ctx, &no_framebuffer);
   }
out:
   pipe_resource_reference(&depth, NULL);
   pipe_resource_reference(&color, NULL);
   return result;
}

int
run_layout(struct pipe_context *ctx, const char *mode)
{
   enum pipe_format format = PIPE_FORMAT_R8G8B8A8_UNORM;
   struct pipe_resource *res;
   int result;

   for (unsigned i = 0; i < ARRAY_SIZE(depth_routes); i++) {
      if (strcmp(mode, depth_routes[i].mode) == 0)
         return clear_depth(ctx, &depth_routes[i]);
   }
   if (strcmp(mode, "layout-readback") == 0)
      return clear_and_draw(ctx);
   if (strcmp(mode, "layout-arena") == 0)
      return observe_arena(ctx, draw_attributes(ctx));
   if (strcmp(mode, "layout-arena-import") == 0)
      return observe_arena(ctx, import_and_draw(ctx));
   if (strcmp(mode, "layout-state") == 0)
      return draw_and_present(ctx);
   if (strncmp(mode, "layout-access-", 14) == 0)
      return access_level(ctx, mode + 14);
   if (strcmp(mode, "layout-mipmap") == 0)
      return generate_mipmap(ctx, PIPE_FORMAT_R8G8B8A8_SRGB);
   if (strcmp(mode, "layout-mipmap-integer") == 0)
      return generate_mipmap(ctx, PIPE_FORMAT_R8G8B8A8_UINT);
   if (strcmp(mode, "layout-mipmap-2x1") == 0)
      return generate_mipmap(ctx, PIPE_FORMAT_R8G8_B8G8_422_UNORM);
   if (strcmp(mode, "layout-texture-z16") == 0)
      format = PIPE_FORMAT_Z16_UNORM;
   else if (strcmp(mode, "layout-texture-depth") == 0)
      format = PIPE_FORMAT_Z24X8_UNORM;
   else if (strcmp(mode, "layout-texture") != 0 &&
            strcmp(mode, "layout-texture-swizzle") != 0 && strcmp(mode, "layout-arena-quad") != 0)
      return 23;
   res = create_texture(ctx, format);
   if (!res)
      return 21;

   result = draw_textured(ctx, res, format != PIPE_FORMAT_Z24X8_UNORM,
                          strcmp(mode, "layout-texture-swizzle") == 0);
   if (strcmp(mode, "layout-arena-quad") == 0)
      result = observe_arena(ctx, result);
   else
      result = observe_state(ctx, result);
   pipe_resource_reference(&res, NULL);
   return result;
}
