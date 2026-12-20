#include <stddef.h>
#include <stdint.h>

#include "lg1xx_rs.h"
#include "lg1xx_winsys.h"

#define SAME_DEVICE_INFO_FIELD(field)                                         \
   _Static_assert(offsetof(struct lg1xx_device_info, field) ==               \
                     offsetof(struct lg1xx_rs_device_info, field),           \
                  "offsetof " #field);                                       \
   _Static_assert(                                                            \
      __builtin_types_compatible_p(                                           \
         __typeof__(((struct lg1xx_device_info *)0)->field),                 \
         __typeof__(((struct lg1xx_rs_device_info *)0)->field)),             \
      "type " #field)

_Static_assert(sizeof(struct lg1xx_device_info) ==
                  sizeof(struct lg1xx_rs_device_info),
               "sizeof device info");
_Static_assert(_Alignof(struct lg1xx_device_info) ==
                  _Alignof(struct lg1xx_rs_device_info),
               "alignof device info");
#define DEVICE_INFO_FIELD(field) SAME_DEVICE_INFO_FIELD(field);
#include "winsys_device_info_fields.h"
#undef DEVICE_INFO_FIELD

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
