#include <stdio.h>
#include <string.h>

#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "util/u_inlines.h"
#include "winsys_fake_kernel.h"

int run_layout(struct pipe_context *ctx, const char *mode);
uint64_t __real_lg1xx_surface_level_offset(const struct pipe_resource *, unsigned);
uint64_t __wrap_lg1xx_surface_level_offset(const struct pipe_resource *, unsigned);
uint64_t __real_lg1xx_surface_level_layer_stride(const struct pipe_resource *, unsigned);
uint64_t __wrap_lg1xx_surface_level_layer_stride(const struct pipe_resource *, unsigned);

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

static struct pipe_resource *
create(struct pipe_context *ctx, enum pipe_format format, unsigned last_level, unsigned bind)
{
   const struct pipe_resource templ = {
      .target = PIPE_TEXTURE_2D,
      .format = format,
      .width0 = 64,
      .height0 = 64,
      .depth0 = 1,
      .array_size = 1,
      .last_level = last_level,
      .bind = bind,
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
   const bool depth = strcmp(mode, "layout-depth") == 0;
   struct pipe_resource *res;
   int result = 0;

   if (!texture && !depth && strcmp(mode, "layout-mipmap") != 0)
      return 23;
   if (depth)
      res = create(ctx, PIPE_FORMAT_Z24_UNORM_S8_UINT, 0, PIPE_BIND_DEPTH_STENCIL);
   else
      res = create(ctx, PIPE_FORMAT_R8G8B8A8_UNORM, texture ? 3 : 2, PIPE_BIND_SAMPLER_VIEW);
   if (!res)
      return 21;

   if (texture) {
      result = draw_textured(ctx, res);
   } else if (depth) {
      struct pipe_surface surface = { .format = res->format, .texture = res };

      ctx->clear_depth_stencil(ctx, &surface, PIPE_CLEAR_DEPTHSTENCIL, 1.0, 0, 0, 0, 64, 64,
                               false);
   } else if (!ctx->generate_mipmap(ctx, res, res->format, 0, 2, 0, 0)) {
      result = 24;
   }
   pipe_resource_reference(&res, NULL);
   return result;
}
