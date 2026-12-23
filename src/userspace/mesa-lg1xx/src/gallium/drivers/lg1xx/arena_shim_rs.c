/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "lg1xx_arena.h"

#include "lg1xx_rs.h"
#include "lg1xx_state.h"
#include "util/u_memory.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

#define LG1XX_ARENA_VBO_DESC_MAX 8u

_Static_assert(LG1XX_TEX_UNIT_IMG_SRD_OFF == LG1XX_ARENA_IMG_SRD_OFFSET,
               "unit0 image SRD offset must match LG1XX_ARENA_IMG_SRD_OFFSET");
_Static_assert(LG1XX_TEX_UNIT_SAMP_SRD_OFF == LG1XX_ARENA_SAMP_SRD_OFFSET,
               "unit0 sampler SRD offset must match LG1XX_ARENA_SAMP_SRD_OFFSET");
_Static_assert(LG1XX_TEX_UNIT_IMG_SRD_DWORDS * 4 == 0x20,
               "image SRD is 8 dwords");
_Static_assert(LG1XX_TEX_UNIT_SAMP_SRD_DWORDS * 4 == 0x10,
               "sampler SRD is 4 dwords");
_Static_assert(LG1XX_TEX_UNIT_SAMP_SRD_OFF - LG1XX_TEX_UNIT_IMG_SRD_OFF
                   + LG1XX_TEX_UNIT_SAMP_SRD_DWORDS * 4
               <= LG1XX_TEX_UNIT_SRD_STRIDE,
               "per-unit SRD block must fit in LG1XX_TEX_UNIT_SRD_STRIDE");

struct lg1xx_arena *
lg1xx_arena_create(struct lg1xx_winsys *ws, uint64_t size)
{
   struct lg1xx_arena *arena = CALLOC_STRUCT(lg1xx_arena);

   if (!arena)
      return NULL;

   arena->ws = ws;
   arena->size = size;

   arena->bo = lg1xx_bo_create(ws, size, 0, LG1XX_GEM_DOMAIN_GTT, 0);
   if (!arena->bo)
      goto fail;

   arena->map = lg1xx_bo_map(arena->bo);
   if (arena->map == MAP_FAILED)
      goto fail;

   memset(arena->map, 0, size);

   arena->va = lg1xx_bo_va_map(arena->bo,
                               lg1xx_winsys_va_alloc(ws, size),
                               0, size,
                               LG1XX_VM_PAGE_READABLE |
                               LG1XX_VM_PAGE_EXECUTABLE);
   if (!arena->va)
      goto fail;

   return arena;

fail:
   lg1xx_arena_destroy(arena);
   return NULL;
}

void
lg1xx_arena_destroy(struct lg1xx_arena *arena)
{
   if (!arena)
      return;

   if (arena->bo) {
      if (arena->va)
         lg1xx_bo_va_unmap(arena->bo, arena->va);
      if (arena->map && arena->map != MAP_FAILED)
         lg1xx_bo_unmap(arena->bo);
      lg1xx_bo_destroy(arena->bo);
   }

   FREE(arena);
}

uint64_t
lg1xx_arena_va(struct lg1xx_arena *arena)
{
   return arena->va;
}

struct lg1xx_bo *
lg1xx_arena_bo(struct lg1xx_arena *arena)
{
   return arena->bo;
}

uint64_t
lg1xx_arena_write_shader(struct lg1xx_arena *arena, uint64_t offset,
                         const struct lg1xx_shader *sh)
{
   return lg1xx_rs_arena_write_shader(arena->map, arena->size, arena->va, offset,
                                      sh->code, sh->code_size);
}

void
lg1xx_arena_write_shader_desc(struct lg1xx_arena *arena, uint64_t offset,
                              uint64_t target_va,
                              const struct lg1xx_shader *sh)
{
   lg1xx_rs_arena_write_shader_desc(arena->map, arena->size, offset, target_va,
                                    sh->config[1], sh->config[3]);
}

void
lg1xx_arena_rebase_imported(struct lg1xx_arena *arena)
{
   lg1xx_rs_arena_rebase_imported(arena->map, arena->size, arena->va);
}

void
lg1xx_arena_write_vbo_desc(struct lg1xx_arena *arena, uint64_t vbo_va,
                           uint32_t stride, uint32_t num_records,
                           uint32_t format)
{
   lg1xx_arena_write_vbo_descs(arena, &vbo_va, &stride, &num_records, &format, 1);
}

void
lg1xx_arena_write_vbo_descs(struct lg1xx_arena *arena,
                            const uint64_t *attr_base_va,
                            const uint32_t *attr_stride,
                            const uint32_t *attr_num_records,
                            const uint32_t *attr_format,
                            unsigned count)
{
   static bool warned = false;
   const bool chain =
      lg1xx_rs_vs_srd_allattr_chain(getenv("LG1XX_VS_SRD_SGPR_ALLATTR"),
                                    getenv("LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY"),
                                    getenv("LG1XX_VS_SRD_ALLATTR_SGPR_ONLY"));

   if (chain && count > LG1XX_ARENA_VBO_DESC_MAX && !warned) {
      warned = true;
      fprintf(stderr, "[lg1xx-reject] vbo-desc-count: count=%u > "
                      "LG1XX_ARENA_VBO_DESC_MAX=%u, clamped\n",
              count, LG1XX_ARENA_VBO_DESC_MAX);
   }
   lg1xx_rs_arena_write_vbo_descs(arena->map, arena->size, attr_base_va, attr_stride,
                                  attr_num_records, attr_format, count, chain);
}
