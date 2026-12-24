#ifndef LIBDRM_FAKE_KERNEL_H
#define LIBDRM_FAKE_KERNEL_H

#include <semaphore.h>
#include <stdbool.h>
#include <stdint.h>

#include "gsgpu_drm.h"

#define RINGS 8

struct fake_kernel {
	int version_major;
	int version_minor;
	bool has_version_strings;
	uint32_t accel_working;
	struct drm_gsgpu_info_device device;
	bool is_dup_failing;
	int fail_after;
	int fail_count;
	int fail_errno;
	bool is_handle_zero;
	uint32_t metadata_size;
	uint64_t extra_domains;
	uint32_t idle_status;
	uint32_t reset_status;
	uint32_t hangs;
	uint64_t fence_status;
	uint32_t first_fence;
	bool is_mmap_failing;
	bool is_munmap_failing;
	int failing_whence;
	bool is_clock_failing;
	bool is_quiet;
	unsigned long slow_request;
	unsigned long paused_request;
	sem_t pause;
	bool is_dup_awaited;
	sem_t limit_start;
	sem_t resumption;
	uint32_t last_handle;
	unsigned refusal_count;
};

extern struct fake_kernel kernel;

void start_fake_kernel(void);
int open_node(unsigned minor, bool is_authenticated);
int open_other(void);
void fail_ioctl(int after, int count, int error);
int count_maps(void);

#endif
