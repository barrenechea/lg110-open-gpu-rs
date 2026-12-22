#include <stdio.h>
#include <string.h>

#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "util/u_inlines.h"
#include "lg1xx_screen.h"
#include "lg1xx_surface.h"
#include "winsys_fake_kernel.h"

int run_layout(struct pipe_context *ctx, const char *mode);
__typeof__(lg1xx_surface_level_offset) __real_lg1xx_surface_level_offset,
   __wrap_lg1xx_surface_level_offset;
__typeof__(lg1xx_surface_level_layer_stride) __real_lg1xx_surface_level_layer_stride,
   __wrap_lg1xx_surface_level_layer_stride;
__typeof__(lg1xx_surface_clear_zs_region_strided) __real_lg1xx_surface_clear_zs_region_strided,
   __wrap_lg1xx_surface_clear_zs_region_strided;

static uint64_t
observe(const char *kind, unsigned level, uint64_t value)
{
   char name[32];

   snprintf(name, sizeof(name), "layout_%s_%u", kind, level);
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
      uint64_t hash = 0xcbf29ce484222325ull;
      uint32_t word;

      for (uint64_t j = 0; j < size; j++)
         map[j] = (uint8_t)(j * 37u + 11u);
      if (route->stride)
         lg1xx_resource(res)->stride = route->stride;
      ctx->clear_depth_stencil(ctx, &surface, route->flags, 0.25, 0xc3,
                               route->x, route->y, route->width, route->height, false);
      memcpy(&word, map + route->word_at, sizeof(word));
      for (uint64_t j = 0; j < size; j++)
         hash = (hash ^ map[j]) * 0x100000001b3ull;
      fake_kernel_observe("layout_clear_word", word);
      fake_kernel_observe("layout_clear_hash", hash);
   }
   pipe_resource_reference(&res, NULL);
   return result;
}

static struct pipe_resource *
create_color(struct pipe_context *ctx, unsigned last_level)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D,
      .format = PIPE_FORMAT_R8G8B8A8_UNORM,
      .width0 = 64,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 1,
      .last_level = last_level,
      .bind = PIPE_BIND_SAMPLER_VIEW,
   };

   return ctx->screen->resource_create(ctx->screen, &templ);
}

static int
draw_textured(struct pipe_context *ctx, struct pipe_resource *res)
{
   const struct pipe_sampler_view templ = {
      .format = res->format,
      .target = res->target,
      .swizzle_r = PIPE_SWIZZLE_X,
      .swizzle_g = PIPE_SWIZZLE_Y,
      .swizzle_b = PIPE_SWIZZLE_Z,
      .swizzle_a = PIPE_SWIZZLE_W,
      .u.tex.first_level = 1,
      .u.tex.last_level = res->last_level,
   };
   const struct pipe_draw_info info = { .mode = MESA_PRIM_TRIANGLES, .instance_count = 1 };
   const struct pipe_draw_start_count_bias draw = { .count = 3 };
   struct pipe_sampler_view *view = ctx->create_sampler_view(ctx, res, &templ);

   if (!view)
      return 22;
   ctx->set_sampler_views(ctx, MESA_SHADER_FRAGMENT, 0, 1, 0, &view);
   ctx->draw_vbo(ctx, &info, 0, NULL, &draw, 1);
   ctx->set_sampler_views(ctx, MESA_SHADER_FRAGMENT, 0, 1, 0, NULL);
   pipe_sampler_view_reference(&view, NULL);
   return 0;
}

int
run_layout(struct pipe_context *ctx, const char *mode)
{
   const bool texture = strcmp(mode, "layout-texture") == 0;
   struct pipe_resource *res;
   int result = 0;

   for (unsigned i = 0; i < ARRAY_SIZE(depth_routes); i++) {
      if (strcmp(mode, depth_routes[i].mode) == 0)
         return clear_depth(ctx, &depth_routes[i]);
   }
   if (!texture && strcmp(mode, "layout-mipmap") != 0)
      return 23;
   res = create_color(ctx, texture ? 3 : 2);
   if (!res)
      return 21;

   if (texture) {
      result = draw_textured(ctx, res);
   } else if (!ctx->generate_mipmap(ctx, res, res->format, 0, 2, 0, 0)) {
      result = 24;
   }
   pipe_resource_reference(&res, NULL);
   return result;
}
