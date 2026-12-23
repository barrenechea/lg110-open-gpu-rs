/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "lg1xx_rs.h"
#include "lg1xx_state.h"
#include "lg1xx_texture.h"

bool
lg1xx_texture_format_mapped(unsigned pipe_fmt)
{
   return lg1xx_rs_texture_format_mapped(pipe_fmt);
}

const char *
lg1xx_texture_format_spec_note(unsigned pipe_fmt)
{
   return lg1xx_rs_texture_format_spec_note(pipe_fmt);
}

void
lg1xx_texture_image_format(enum pipe_format fmt,
                           uint32_t *out_dfmt, uint32_t *out_nfmt)
{
   lg1xx_rs_texture_image_format(fmt, out_dfmt, out_nfmt);
}

uint32_t
lg1xx_texture_srd_format(enum pipe_format fmt)
{
   return lg1xx_rs_texture_srd_format(fmt);
}

uint32_t
lg1xx_texture_wrap(enum pipe_tex_wrap w)
{
   return lg1xx_rs_texture_wrap(w);
}

uint32_t
lg1xx_texture_filter(const struct pipe_sampler_state *s)
{
   return s ? lg1xx_rs_texture_filter(s->min_img_filter) : 0;
}

unsigned
lg1xx_texture_last_level(const struct pipe_sampler_view *view)
{
   if (!view)
      return 0;
   return lg1xx_rs_texture_last_level(view->u.tex.first_level, view->u.tex.last_level,
                                      view->texture ? view->texture->last_level : UINT8_MAX);
}

uint32_t
lg1xx_texture_mip_filter_word2(enum pipe_tex_mipfilter mf)
{
   return lg1xx_rs_texture_mip_filter_word2(mf);
}

uint32_t
lg1xx_texture_xy_filter_word2(enum pipe_tex_filter mag, enum pipe_tex_filter min)
{
   return lg1xx_rs_texture_xy_filter_word2(mag, min);
}

uint32_t
lg1xx_texture_pow2_pad(const struct pipe_resource *tex)
{
   return tex ? lg1xx_rs_texture_pow2_pad(tex->last_level) : 0;
}
