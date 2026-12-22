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
