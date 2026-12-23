#ifndef LIBDRM_FAKE_KERNEL_H
#define LIBDRM_FAKE_KERNEL_H

#include <stdbool.h>
#include <stdint.h>

#include "gsgpu_drm.h"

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
};

extern struct fake_kernel kernel;

void start_fake_kernel(void);
int open_node(unsigned minor, bool is_authenticated);
int open_other(void);
void fail_ioctl(int after, int count, int error);

#endif
