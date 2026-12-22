#include "pipe/p_state.h"
#include "lg1xx_surface.h"

const char lg1xx_surface_c_side = 1;

uint64_t
lg1xx_surface_level_offset(const struct pipe_resource *res, unsigned level)
{
   return lg1xx_resource_level_offset(res, level);
}

uint64_t
lg1xx_surface_level_layer_stride(const struct pipe_resource *res, unsigned level)
{
   return lg1xx_resource_level_layer_stride(res, level);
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
   (void)map_size;
   lg1xx_clear_zs_region_strided(map, res, format, level, first_layer, last_layer, clear_flags,
                                 depth, stencil, dstx, dsty, width, height, stride_override,
                                 layer_stride_override);
}

void
lg1xx_surface_mip_generate_layer(uint8_t *map, uint64_t map_size,
                                 uint64_t src_offset, unsigned src_stride,
                                 unsigned sw, unsigned sh,
                                 uint64_t dst_offset, unsigned dst_stride,
                                 unsigned dw, unsigned dh,
                                 enum pipe_format format)
{
   (void)map_size;
   lg1xx_mip_generate_layer(map + src_offset, src_stride, sw, sh, map + dst_offset, dst_stride,
                            dw, dh, format);
}
