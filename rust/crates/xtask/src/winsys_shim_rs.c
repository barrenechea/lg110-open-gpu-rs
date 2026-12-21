#include <stddef.h>
#include <stdint.h>

#include "lg1xx_rs.h"
#include "lg1xx_winsys.h"

#define SAME_FIELD(type, field)                                               \
   _Static_assert(offsetof(struct lg1xx_##type, field) ==                     \
                     offsetof(struct lg1xx_rs_##type, field),                 \
                  "offsetof " #field);                                       \
   _Static_assert(                                                            \
      __builtin_types_compatible_p(                                           \
         __typeof__(((struct lg1xx_##type *)0)->field),                       \
         __typeof__(((struct lg1xx_rs_##type *)0)->field)),                   \
      "type " #field)

_Static_assert(sizeof(struct lg1xx_device_info) ==
                  sizeof(struct lg1xx_rs_device_info),
               "sizeof device info");
_Static_assert(_Alignof(struct lg1xx_device_info) ==
                  _Alignof(struct lg1xx_rs_device_info),
               "alignof device info");
#define DEVICE_INFO_FIELD(field) SAME_FIELD(device_info, field);
#include "winsys_device_info_fields.h"
#undef DEVICE_INFO_FIELD

_Static_assert(sizeof(struct lg1xx_submit_sync) ==
                  sizeof(struct lg1xx_rs_submit_sync),
               "sizeof submit sync");
_Static_assert(_Alignof(struct lg1xx_submit_sync) ==
                  _Alignof(struct lg1xx_rs_submit_sync),
               "alignof submit sync");
SAME_FIELD(submit_sync, syncobj_in);
SAME_FIELD(submit_sync, num_syncobj_in);
SAME_FIELD(submit_sync, syncobj_out);
SAME_FIELD(submit_sync, num_syncobj_out);

_Static_assert(sizeof(struct lg1xx_bo_info) == sizeof(struct lg1xx_rs_bo_info),
               "sizeof bo info");
_Static_assert(_Alignof(struct lg1xx_bo_info) == _Alignof(struct lg1xx_rs_bo_info),
               "alignof bo info");
SAME_FIELD(bo_info, size);
SAME_FIELD(bo_info, alignment);
SAME_FIELD(bo_info, domains);
SAME_FIELD(bo_info, flags);
#undef SAME_FIELD

struct lg1xx_winsys *
lg1xx_winsys_create(int fd)
{
   return (struct lg1xx_winsys *)lg1xx_rs_device_new(fd);
}

void
lg1xx_winsys_destroy(struct lg1xx_winsys *ws)
{
   lg1xx_rs_device_destroy((lg1xx_rs_device *)ws);
}

int
lg1xx_winsys_fd(struct lg1xx_winsys *ws)
{
   return lg1xx_rs_device_fd((const lg1xx_rs_device *)ws);
}

int
lg1xx_winsys_get_fd(struct lg1xx_winsys *ws)
{
   return lg1xx_rs_device_fd((const lg1xx_rs_device *)ws);
}

const struct lg1xx_device_info *
lg1xx_winsys_get_device_info(struct lg1xx_winsys *ws)
{
   return (const struct lg1xx_device_info *)lg1xx_rs_device_info(
      (const lg1xx_rs_device *)ws);
}

int
lg1xx_winsys_reserve_vmid(struct lg1xx_winsys *ws)
{
   return lg1xx_rs_device_reserve_vmid((const lg1xx_rs_device *)ws);
}

void
lg1xx_winsys_unreserve_vmid(struct lg1xx_winsys *ws)
{
   lg1xx_rs_device_unreserve_vmid((const lg1xx_rs_device *)ws);
}

uint64_t
lg1xx_winsys_va_alloc(struct lg1xx_winsys *ws, uint64_t size)
{
   return lg1xx_rs_device_va_alloc((const lg1xx_rs_device *)ws, size);
}

uint64_t
lg1xx_winsys_va_reserve(struct lg1xx_winsys *ws, uint64_t va, uint64_t size)
{
   return lg1xx_rs_device_va_reserve((const lg1xx_rs_device *)ws, va, size);
}

struct lg1xx_bo *
lg1xx_bo_create(struct lg1xx_winsys *ws, uint64_t size, uint64_t alignment,
                uint64_t domains, uint64_t flags)
{
   return (struct lg1xx_bo *)lg1xx_rs_bo_create(
      (const lg1xx_rs_device *)ws, size, alignment, domains, flags);
}

struct lg1xx_bo *
lg1xx_bo_from_handle(struct lg1xx_winsys *ws, uint32_t handle)
{
   return (struct lg1xx_bo *)lg1xx_rs_bo_from_handle(
      (const lg1xx_rs_device *)ws, handle);
}

void
lg1xx_bo_destroy(struct lg1xx_bo *bo)
{
   lg1xx_rs_bo_destroy((lg1xx_rs_bo *)bo);
}

void
lg1xx_bo_reference(struct lg1xx_bo **dst, struct lg1xx_bo *src)
{
   lg1xx_rs_bo *slot = (lg1xx_rs_bo *)*dst;

   lg1xx_rs_bo_reference(&slot, (lg1xx_rs_bo *)src);
   *dst = (struct lg1xx_bo *)slot;
}

uint32_t
lg1xx_bo_handle(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_handle((const lg1xx_rs_bo *)bo);
}

uint64_t
lg1xx_bo_size(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_size((const lg1xx_rs_bo *)bo);
}

struct lg1xx_winsys *
lg1xx_bo_winsys(struct lg1xx_bo *bo)
{
   return (struct lg1xx_winsys *)lg1xx_rs_bo_winsys((const lg1xx_rs_bo *)bo);
}

uint64_t
lg1xx_bo_va_map(struct lg1xx_bo *bo, uint64_t va_address,
                uint64_t offset_in_bo, uint64_t map_size, uint32_t flags)
{
   return lg1xx_rs_bo_va_map((lg1xx_rs_bo *)bo, va_address, offset_in_bo,
                            map_size, flags);
}

void
lg1xx_bo_va_unmap(struct lg1xx_bo *bo, uint64_t va_address)
{
   lg1xx_rs_bo_va_unmap((lg1xx_rs_bo *)bo, va_address);
}

uint64_t
lg1xx_bo_va(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_va((const lg1xx_rs_bo *)bo);
}

void *
lg1xx_bo_map(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_map((const lg1xx_rs_bo *)bo);
}

void *
lg1xx_bo_map_fresh(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_map_fresh((const lg1xx_rs_bo *)bo);
}

void
lg1xx_bo_unmap(struct lg1xx_bo *bo)
{
   lg1xx_rs_bo_unmap((const lg1xx_rs_bo *)bo);
}

int
lg1xx_bo_export_fd(struct lg1xx_bo *bo)
{
   return lg1xx_rs_bo_export_fd((const lg1xx_rs_bo *)bo);
}

struct lg1xx_bo *
lg1xx_bo_import_fd(struct lg1xx_winsys *ws, int fd)
{
   return (struct lg1xx_bo *)lg1xx_rs_bo_import_fd(
      (const lg1xx_rs_device *)ws, fd);
}

int
lg1xx_bo_query_info(struct lg1xx_bo *bo, struct lg1xx_bo_info *info)
{
   return lg1xx_rs_bo_query_info((const lg1xx_rs_bo *)bo,
                                 (struct lg1xx_rs_bo_info *)info);
}

int
lg1xx_bo_set_metadata_full(struct lg1xx_bo *bo, uint64_t flags,
                           uint64_t tiling_info, uint32_t size_metadata,
                           const uint32_t *umd_metadata)
{
   return lg1xx_rs_bo_set_metadata_full((const lg1xx_rs_bo *)bo, flags,
                                        tiling_info, size_metadata, umd_metadata);
}

int
lg1xx_bo_set_metadata(struct lg1xx_bo *bo, uint64_t tiling_info)
{
   return lg1xx_rs_bo_set_metadata((const lg1xx_rs_bo *)bo, tiling_info);
}

int
lg1xx_bo_get_tiling(struct lg1xx_bo *bo, uint64_t *tiling_info)
{
   return lg1xx_rs_bo_get_tiling((const lg1xx_rs_bo *)bo, tiling_info);
}

int
lg1xx_bo_wait_idle(struct lg1xx_bo *bo, uint64_t timeout_ns)
{
   return lg1xx_rs_bo_wait_idle((const lg1xx_rs_bo *)bo, timeout_ns);
}

uint64_t
lg1xx_read_wait_deadline_ns(void)
{
   return lg1xx_rs_read_wait_deadline_ns();
}

struct lg1xx_ctx *
lg1xx_ctx_create(struct lg1xx_winsys *ws, bool skip_fixed_va)
{
   return (struct lg1xx_ctx *)lg1xx_rs_ctx_create(
      (const lg1xx_rs_device *)ws, skip_fixed_va);
}

void
lg1xx_ctx_destroy(struct lg1xx_ctx *ctx)
{
   lg1xx_rs_ctx_destroy((lg1xx_rs_ctx *)ctx);
}

uint32_t
lg1xx_ctx_id(struct lg1xx_ctx *ctx)
{
   return lg1xx_rs_ctx_id((const lg1xx_rs_ctx *)ctx);
}

struct lg1xx_winsys *
lg1xx_ctx_winsys(struct lg1xx_ctx *ctx)
{
   return (struct lg1xx_winsys *)lg1xx_rs_ctx_winsys((const lg1xx_rs_ctx *)ctx);
}

void
lg1xx_ctx_bo_list_add(struct lg1xx_ctx *ctx, struct lg1xx_bo *bo)
{
   lg1xx_rs_ctx_bo_list_add((lg1xx_rs_ctx *)ctx, (lg1xx_rs_bo *)bo);
}

uint32_t
lg1xx_ctx_bo_list_create(struct lg1xx_ctx *ctx)
{
   return lg1xx_rs_ctx_bo_list_create((lg1xx_rs_ctx *)ctx);
}

struct lg1xx_fence *
lg1xx_winsys_last_submit_fence(struct lg1xx_winsys *ws)
{
   return (struct lg1xx_fence *)lg1xx_rs_device_last_submit_fence(
      (const lg1xx_rs_device *)ws);
}

int
lg1xx_winsys_export_signalled_sync_file(struct lg1xx_winsys *ws)
{
   return lg1xx_rs_device_export_signalled_sync_file((const lg1xx_rs_device *)ws);
}

int
lg1xx_syncobj_create(struct lg1xx_winsys *ws, uint32_t flags)
{
   return lg1xx_rs_device_syncobj_create((const lg1xx_rs_device *)ws, flags);
}

void
lg1xx_syncobj_destroy(struct lg1xx_winsys *ws, uint32_t handle)
{
   lg1xx_rs_device_syncobj_destroy((const lg1xx_rs_device *)ws, handle);
}

int
lg1xx_syncobj_import_sync_file(struct lg1xx_winsys *ws, int sync_file_fd)
{
   return lg1xx_rs_device_syncobj_import_sync_file((const lg1xx_rs_device *)ws,
                                                    sync_file_fd);
}

int
lg1xx_syncobj_export_sync_file(struct lg1xx_winsys *ws, uint32_t handle)
{
   return lg1xx_rs_device_syncobj_export_sync_file((const lg1xx_rs_device *)ws,
                                                    handle);
}

struct lg1xx_fence *
lg1xx_fence_create(struct lg1xx_ctx *ctx, uint64_t seq)
{
   return (struct lg1xx_fence *)lg1xx_rs_fence_create(
      (const lg1xx_rs_ctx *)ctx, seq);
}

void
lg1xx_fence_destroy(struct lg1xx_fence *fence)
{
   lg1xx_rs_fence_destroy((lg1xx_rs_fence *)fence);
}

void
lg1xx_fence_reference(struct lg1xx_fence **dst, struct lg1xx_fence *src)
{
   lg1xx_rs_fence *slot = (lg1xx_rs_fence *)*dst;

   lg1xx_rs_fence_reference(&slot, (lg1xx_rs_fence *)src);
   *dst = (struct lg1xx_fence *)slot;
}

void
lg1xx_fence_set_ip_type(struct lg1xx_fence *fence, uint32_t ip_type)
{
   lg1xx_rs_fence_set_ip_type((lg1xx_rs_fence *)fence, ip_type);
}

bool
lg1xx_fence_wait(struct lg1xx_fence *fence, uint64_t timeout_ns)
{
   return lg1xx_rs_fence_wait((const lg1xx_rs_fence *)fence, timeout_ns);
}

uint64_t
lg1xx_fence_get_seq(const struct lg1xx_fence *fence)
{
   return lg1xx_rs_fence_get_seq((const lg1xx_rs_fence *)fence);
}

int
lg1xx_fence_export_sync_file(struct lg1xx_fence *fence)
{
   return lg1xx_rs_fence_export_sync_file((const lg1xx_rs_fence *)fence);
}

int
lg1xx_fence_export_syncobj(struct lg1xx_fence *fence)
{
   return lg1xx_rs_fence_export_syncobj((const lg1xx_rs_fence *)fence);
}

int
lg1xx_fence_export_syncobj_fd(struct lg1xx_fence *fence)
{
   return lg1xx_rs_fence_export_syncobj_fd((const lg1xx_rs_fence *)fence);
}

struct lg1xx_cs *
lg1xx_cs_create(struct lg1xx_winsys *ws, struct lg1xx_ctx *ctx)
{
   return (struct lg1xx_cs *)lg1xx_rs_cs_create(
      (const lg1xx_rs_device *)ws, (const lg1xx_rs_ctx *)ctx);
}

void
lg1xx_cs_destroy(struct lg1xx_cs *cs)
{
   lg1xx_rs_cs_destroy((lg1xx_rs_cs *)cs);
}

bool
lg1xx_cs_add_dword(struct lg1xx_cs *cs, uint32_t dword)
{
   return lg1xx_rs_cs_add_dword((lg1xx_rs_cs *)cs, dword);
}

void
lg1xx_cs_add_bo(struct lg1xx_cs *cs, struct lg1xx_bo *bo)
{
   lg1xx_rs_cs_add_bo((lg1xx_rs_cs *)cs, (lg1xx_rs_bo *)bo);
}

void
lg1xx_cs_set_ip_type(struct lg1xx_cs *cs, uint32_t ip_type)
{
   lg1xx_rs_cs_set_ip_type((lg1xx_rs_cs *)cs, ip_type);
}

void
lg1xx_cs_set_fence_offset(struct lg1xx_cs *cs, uint32_t offset)
{
   lg1xx_rs_cs_set_fence_offset((lg1xx_rs_cs *)cs, offset);
}

void
lg1xx_cs_set_ib_flags(struct lg1xx_cs *cs, uint32_t flags)
{
   lg1xx_rs_cs_set_ib_flags((lg1xx_rs_cs *)cs, flags);
}

unsigned
lg1xx_cs_used_dw(struct lg1xx_cs *cs)
{
   return lg1xx_rs_cs_used_dw((const lg1xx_rs_cs *)cs);
}

uint64_t
lg1xx_cs_flush(struct lg1xx_cs *cs)
{
   return lg1xx_rs_cs_flush((lg1xx_rs_cs *)cs);
}

uint64_t
lg1xx_cs_read_fence(struct lg1xx_cs *cs)
{
   return lg1xx_rs_cs_read_fence((const lg1xx_rs_cs *)cs);
}

struct lg1xx_submit *
lg1xx_submit_create(struct lg1xx_ctx *ctx)
{
   return (struct lg1xx_submit *)lg1xx_rs_submit_create((const lg1xx_rs_ctx *)ctx);
}

void
lg1xx_submit_destroy(struct lg1xx_submit *submit)
{
   lg1xx_rs_submit_destroy((lg1xx_rs_submit *)submit);
}

uint64_t
lg1xx_submit_gfx(struct lg1xx_submit *submit, const uint32_t *ib, unsigned num_dw,
                 struct lg1xx_bo *const *bos, unsigned num_bos)
{
   return lg1xx_rs_submit_gfx((lg1xx_rs_submit *)submit, ib, num_dw,
                              (lg1xx_rs_bo *const *)bos, num_bos);
}

uint64_t
lg1xx_submit_gfx_sync(struct lg1xx_submit *submit, const uint32_t *ib,
                      unsigned num_dw, struct lg1xx_bo *const *bos,
                      unsigned num_bos, const struct lg1xx_submit_sync *sync)
{
   return lg1xx_rs_submit_gfx_sync((lg1xx_rs_submit *)submit, ib, num_dw,
                                   (lg1xx_rs_bo *const *)bos, num_bos,
                                   (const struct lg1xx_rs_submit_sync *)sync);
}

uint64_t
lg1xx_submit_xdma(struct lg1xx_submit *submit, const uint32_t *ib, unsigned num_dw,
                  struct lg1xx_bo *const *bos, unsigned num_bos)
{
   return lg1xx_rs_submit_xdma((lg1xx_rs_submit *)submit, ib, num_dw,
                               (lg1xx_rs_bo *const *)bos, num_bos);
}

uint64_t
lg1xx_submit_read_fence(struct lg1xx_submit *submit, uint32_t ip_type)
{
   return lg1xx_rs_submit_read_fence((const lg1xx_rs_submit *)submit, ip_type);
}

uint64_t
lg1xx_submit_last_seq(struct lg1xx_submit *submit)
{
   return lg1xx_rs_submit_last_seq((const lg1xx_rs_submit *)submit);
}
