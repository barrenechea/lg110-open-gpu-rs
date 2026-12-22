/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "pipe/p_state.h"

#include "lg1xx_rs.h"
#include "lg1xx_surface.h"

#define SAME_SIZE(field)                                                      \
   _Static_assert(                                                            \
      sizeof(((struct pipe_resource *)0)->field) ==                           \
         sizeof(((struct lg1xx_rs_resource_layout *)0)->field),               \
      "sizeof " #field)

SAME_SIZE(width0);
SAME_SIZE(height0);
SAME_SIZE(depth0);
SAME_SIZE(array_size);

static struct lg1xx_rs_resource_layout
resource_layout(const struct pipe_resource *res)
{
   return (struct lg1xx_rs_resource_layout){
      .width0 = res->width0,
      .height0 = res->height0,
      .depth0 = res->depth0,
      .array_size = res->array_size,
      .target = res->target,
      .block_width = util_format_get_blockwidth(res->format),
      .block_height = util_format_get_blockheight(res->format),
      .block_size = util_format_get_blocksize(res->format),
   };
}

uint64_t
lg1xx_surface_level_offset(const struct pipe_resource *res, unsigned level)
{
   const struct lg1xx_rs_resource_layout layout = resource_layout(res);

   return lg1xx_rs_resource_level_offset(&layout, level);
}

uint64_t
lg1xx_surface_level_layer_stride(const struct pipe_resource *res, unsigned level)
{
   const struct lg1xx_rs_resource_layout layout = resource_layout(res);

   return lg1xx_rs_resource_level_layer_stride(&layout, level);
}

void
lg1xx_surface_clear_zs_region_strided(uint8_t *map, uint64_t map_size,
                                      const struct pipe_resource *res,
                                      enum pipe_format format, unsigned level,
                                      unsigned first_layer, unsigned last_layer,
                                      unsigned clear_flags, double depth, unsigned stencil,
                                      unsigned dstx, unsigned dsty,
                                      unsigned width, unsigned height,
                                      unsigned stride_override,
                                      uint64_t layer_stride_override)
{
   const struct lg1xx_rs_resource_layout layout = resource_layout(res);

   lg1xx_rs_clear_zs_region_strided(map, map_size, &layout, format, level, first_layer,
                                    last_layer, clear_flags, depth, stencil, dstx, dsty,
                                    width, height, stride_override, layer_stride_override);
}
