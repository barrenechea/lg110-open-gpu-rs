#include <stdint.h>

#include "lg1xx_rs.h"

uint64_t __real_lg1xx_rs_device_va_alloc(const lg1xx_rs_device *dev,
                                         uint64_t size);

uint64_t
__wrap_lg1xx_rs_device_va_alloc(const lg1xx_rs_device *dev, uint64_t size)
{
   uint64_t va = __real_lg1xx_rs_device_va_alloc(dev, size);

   return va ? va + 0x8000 : 0;
}
