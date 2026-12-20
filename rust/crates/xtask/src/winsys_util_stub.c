#include <stdint.h>
#include <stdlib.h>
#include <time.h>

#include "util/futex.h"
#include "util/os_time.h"

int64_t
os_time_get_nano(void)
{
   struct timespec ts;

   clock_gettime(CLOCK_MONOTONIC, &ts);
   return (int64_t)ts.tv_sec * INT64_C(1000000000) + ts.tv_nsec;
}

int
futex_wait(uint32_t *addr, int32_t value, const struct timespec *timeout)
{
   (void)addr;
   (void)value;
   (void)timeout;
   abort();
}

int
futex_wake(uint32_t *addr, int32_t count)
{
   (void)addr;
   (void)count;
   abort();
}
