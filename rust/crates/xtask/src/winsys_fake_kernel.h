#ifndef WINSYS_FAKE_KERNEL_H
#define WINSYS_FAKE_KERNEL_H

#include <stddef.h>
#include <stdint.h>

#define FIRST_BO_HANDLE 0x81230501u
#define FIRST_CTX_ID 71u
#define FIRST_CS_SEQ 0x100000011ULL
#define MAX_CTX_GLOBAL_BOS 32u
#define CS_MAX_BOS 64u
#define TILING_ANSWER 0x12345678abcdefffULL
#define FAKE_NOW_NS 42000000123ULL
#define VA_OFFSET_ANSWER 0x200000ull
#define VA_MAX_ANSWER 0x3f8000000ull
#define HIGH_VA_OFFSET_ANSWER 0x300000000ull
#define HIGH_VA_MAX_ANSWER 0x3ffff0000ull
#define VA_ALIGNMENT_ANSWER 32768ull

/* LG1XX_VA_BASE in lg1xx_winsys.c. */
#define HIGH_VA_OFFSET_FALLBACK 0x100000000ull
/* The high_va_max fallback of lg1xx_query_dev_info and the high window end
 * of lg1xx_vamgr_init. */
#define VAMGR_HIGH_END(offset) (((offset) & ~0xffffffffull) + 0x100000000ull)

enum info_variant {
   INFO_NORMAL,
   INFO_BAD_ALIGN,
   INFO_ACCEL_ZERO,
   INFO_POSITIVE_DEV,
   INFO_ZERO_FIELDS,
   INFO_ZERO_VGPRS,
   INFO_EQUAL_MAX,
   INFO_IB_4,
   INFO_IB_32,
};

void fake_kernel_set_info(enum info_variant variant);
int fake_kernel_info_fd(void);
unsigned fake_kernel_close_count(void);
uint32_t fake_kernel_last_close(void);
void fake_kernel_fail_maps(unsigned count);
void fake_kernel_poison_maps(void);
void fake_kernel_set_next_seq(uint64_t seq);
void *fake_kernel_bo_map(uint32_t handle, size_t len);
void fake_kernel_check_fences(void);
unsigned fake_kernel_map_id(const void *addr);
int fake_kernel_open(void);
void fake_kernel_observe(const char *name, unsigned long long value);

#endif
