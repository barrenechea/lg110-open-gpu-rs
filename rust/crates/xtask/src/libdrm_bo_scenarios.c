#include <inttypes.h>
#include <malloc.h>
#include <pthread.h>
#include <semaphore.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

#include "drm.h"
#include "gsgpu_drm.h"
#include "libdrm_fake_kernel.h"
#include "libdrm_scenarios.h"

#define UNTOUCHED ((void *)0x5a5a5a5a5a5a5a5a)
#define UNTOUCHED_WORD 0x5a5a5a5a
#define SIZE 0x12345
#define LARGE_SIZE UINT64_C(0x100012345)
#define FLINK gsgpu_bo_handle_type_gem_flink_name
#define KMS gsgpu_bo_handle_type_kms
#define DMA_BUF gsgpu_bo_handle_type_dma_buf_fd
#define ROUNDS 100

static gsgpu_bo_handle allocate_with(gsgpu_device_handle device, uint64_t size, uint32_t heap,
				     uint64_t flags)
{
	struct gsgpu_bo_alloc_request request = { size, UINT64_C(0x100008000), heap, flags };
	gsgpu_bo_handle buffer = UNTOUCHED;

	CALL(gsgpu_bo_alloc, device, &request, &buffer);
	printf("%s\n", buffer == UNTOUCHED ? "no buffer" : "a buffer");
	return buffer;
}

static gsgpu_bo_handle allocate(gsgpu_device_handle device)
{
	return allocate_with(device, SIZE, GSGPU_GEM_DOMAIN_GTT, 0);
}

static uint32_t export(gsgpu_bo_handle buffer, enum gsgpu_bo_handle_type type)
{
	uint32_t shared = UNTOUCHED_WORD;

	CALL(gsgpu_bo_export, buffer, type, &shared);
	printf("shared %#x\n", shared);
	return shared;
}

static gsgpu_bo_handle import(gsgpu_device_handle device, enum gsgpu_bo_handle_type type,
			      uint32_t shared)
{
	struct gsgpu_bo_import_result result = { UNTOUCHED, UNTOUCHED_WORD };

	CALL(gsgpu_bo_import, device, type, shared, &result);
	printf("%s of %#" PRIx64 "\n", result.buf_handle == UNTOUCHED ? "no buffer" : "a buffer",
	       result.alloc_size);
	return result.buf_handle;
}

static void print_same(gsgpu_bo_handle first, gsgpu_bo_handle second)
{
	printf("%s\n", first == second ? "the same buffer" : "another buffer");
}

static uint32_t create_object(int fd)
{
	union drm_gsgpu_gem_create create = { .in = { .bo_size = LARGE_SIZE } };

	require(!ioctl(fd, DRM_IOCTL_GSGPU_GEM_CREATE, &create));
	return create.out.handle;
}

static int export_object(int fd, uint32_t handle)
{
	struct drm_prime_handle prime = { .handle = handle, .fd = -1 };

	require(!ioctl(fd, DRM_IOCTL_PRIME_HANDLE_TO_FD, &prime));
	return prime.fd;
}

static uint32_t name_object(int fd, uint32_t handle)
{
	struct drm_gem_flink flink = { .handle = handle };

	require(!ioctl(fd, DRM_IOCTL_GEM_FLINK, &flink));
	return flink.name;
}

/* Opens a device twice, so that its flink descriptor is another one. */
static gsgpu_device_handle open_with_a_second_descriptor(void)
{
	gsgpu_device_handle device = initialize(open_node(RENDER, false));

	require(open_card() == device);
	return device;
}

static void allocate_buffers(void)
{
	gsgpu_device_handle device = open_card();

	allocate_with(device, SIZE, 0, 0);
	allocate_with(device, SIZE, GSGPU_GEM_DOMAIN_CPU, 0);
	allocate_with(device, SIZE, GSGPU_GEM_DOMAIN_GDS, 0);
	gsgpu_bo_handle first = allocate_with(device, SIZE, GSGPU_GEM_DOMAIN_GTT, 0);
	gsgpu_bo_handle second = allocate_with(device, UINT64_C(0x123456789000),
					       GSGPU_GEM_DOMAIN_VRAM | GSGPU_GEM_DOMAIN_CPU |
						       0x80000000,
					       UINT64_C(0x8000000000000005));
	fail_ioctl(0, 1, EACCES);
	allocate(device);
	CALL(gsgpu_bo_free, first);
	first = allocate(device);
	CALL(gsgpu_bo_free, second);
	CALL(gsgpu_bo_free, first);
	CALL(gsgpu_device_deinitialize, device);
}

static void describe(gsgpu_bo_handle buffer)
{
	struct gsgpu_bo_info info;

	memset(&info, 0xcc, sizeof(info));
	CALL(gsgpu_bo_query_info, buffer, &info);
	DUMP(info);
}

static void describe_buffers(void)
{
	static const uint32_t sizes[] = { 0, 5, 256, 257, UINT32_MAX };
	gsgpu_device_handle device = open_card();
	gsgpu_bo_handle buffer = allocate_with(device, LARGE_SIZE, GSGPU_GEM_DOMAIN_VRAM,
					       UINT64_C(0x700000004));
	struct gsgpu_bo_metadata metadata = { .flags = UINT64_C(0x1122334455667788),
					      .tiling_info = UINT64_C(0x99aabbccddeeff00) };

	for (size_t i = 0; i < sizeof(metadata.umd_metadata); i++)
		((unsigned char *)metadata.umd_metadata)[i] = (unsigned char)(i * 13 + 1);
	for (size_t i = 0; i < COUNT(sizes); i++) {
		metadata.size_metadata = sizes[i];
		CALL(gsgpu_bo_set_metadata, buffer, &metadata);
		describe(buffer);
	}
	metadata.size_metadata = 8;
	fail_ioctl(0, 1, EACCES);
	CALL(gsgpu_bo_set_metadata, buffer, &metadata);
	for (int step = 0; step < 2; step++) {
		fail_ioctl(step, 1, EACCES);
		describe(buffer);
	}
	kernel.metadata_size = 257;
	describe(buffer);
	kernel.metadata_size = 0;
	kernel.extra_domains = UINT64_C(1) << 32;
	describe(buffer);
	kernel.is_handle_zero = true;
	buffer = allocate(device);
	describe(buffer);
	CALL(gsgpu_bo_set_metadata, buffer, &metadata);
}

static void *map(gsgpu_bo_handle buffer)
{
	void *address = UNTOUCHED;

	CALL(gsgpu_bo_cpu_map, buffer, &address);
	printf("%s\n", address == UNTOUCHED ? "no map" : "a map");
	return address;
}

static void map_buffers(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_bo_handle buffer = allocate(device);
	gsgpu_bo_handle other = allocate(device);

	CALL(gsgpu_bo_cpu_unmap, buffer);
	uint32_t *words = map(buffer);
	require(map(buffer) == words);
	require(map(other) != words);
	words[0] = 0x12345678;
	CALL(gsgpu_bo_cpu_unmap, buffer);
	DUMP(words[0]);
	CALL(gsgpu_bo_cpu_unmap, buffer);
	CALL(gsgpu_bo_cpu_unmap, buffer);
	words = map(buffer);
	DUMP(words[0]);

	map(buffer);
	CALL(gsgpu_bo_free, buffer);
	kernel.is_munmap_failing = true;
	CALL(gsgpu_bo_free, other);
	buffer = allocate(device);
	map(buffer);
	CALL(gsgpu_bo_cpu_unmap, buffer);
	CALL(gsgpu_bo_cpu_unmap, buffer);
	kernel.is_munmap_failing = false;

	fail_ioctl(0, 1, EACCES);
	map(buffer);
	kernel.is_mmap_failing = true;
	map(buffer);
	kernel.is_mmap_failing = false;
	map(buffer);
	CALL(gsgpu_bo_free, buffer);

	buffer = allocate_with(device, 0, GSGPU_GEM_DOMAIN_GTT, 0);
	map(buffer);
	CALL(gsgpu_bo_free, buffer);
	buffer = allocate_with(device, UINT64_C(0x100002345), GSGPU_GEM_DOMAIN_GTT, 0);
	map(buffer);
	CALL(gsgpu_bo_free, buffer);

	buffer = allocate(device);
	words = map(buffer);
	CALL(gsgpu_bo_free, import(device, FLINK, export(buffer, FLINK)));
	words[0] = 0x23456789;
	DUMP(words[0]);
	CALL(gsgpu_bo_cpu_unmap, buffer);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, device);
}

static void export_buffers(void)
{
	static const enum gsgpu_bo_handle_type types[] = { FLINK, KMS, DMA_BUF, 3 };
	gsgpu_device_handle device = open_card();

	for (size_t i = 0; i < COUNT(types); i++) {
		gsgpu_bo_handle buffer = allocate(device);

		fail_ioctl(0, 1, EACCES);
		export(buffer, types[i]);
		fail_ioctl(0, 0, 0);
		export(buffer, types[i]);
		export(buffer, types[i]);
		CALL(gsgpu_bo_free, buffer);
	}
	CALL(gsgpu_device_deinitialize, device);
}

static void import_twice(gsgpu_device_handle device, enum gsgpu_bo_handle_type type,
			 uint32_t shared)
{
	fail_ioctl(0, 1, EACCES);
	import(device, type, shared);
	gsgpu_bo_handle first = import(device, type, shared);
	gsgpu_bo_handle second = import(device, type, shared);
	print_same(first, second);
	CALL(gsgpu_bo_free, first);
	CALL(gsgpu_bo_free, second);
}

static gsgpu_bo_handle import_with_a_failing_seek(gsgpu_device_handle device, int dma_buf,
						  int whence)
{
	kernel.failing_whence = whence;
	gsgpu_bo_handle buffer = import(device, DMA_BUF, dma_buf);
	kernel.failing_whence = -1;
	return buffer;
}

static void import_buffers(void)
{
	gsgpu_device_handle device = open_card();
	int peer = open_node(CARD, true);
	int other_card = open_node(OTHER_CARD, true);
	uint32_t object = create_object(peer);
	int dma_buf = export_object(peer, object);

	import_twice(device, FLINK, name_object(peer, object));
	import_twice(device, DMA_BUF, dma_buf);
	name_object(other_card, create_object(other_card));
	import(device, FLINK, name_object(other_card, create_object(other_card)));
	import(device, FLINK, 0);
	import(device, DMA_BUF, open_other());
	import(device, DMA_BUF, UINT32_MAX);
	import(device, KMS, 1);
	import(device, 3, 1);

	import_with_a_failing_seek(device, dma_buf, SEEK_END);
	fail_ioctl(1, 1, EIO);
	import_with_a_failing_seek(device, dma_buf, SEEK_END);
	gsgpu_bo_handle live = import_with_a_failing_seek(device, dma_buf, SEEK_SET);
	import_with_a_failing_seek(device, dma_buf, SEEK_END);
	print_same(live, import(device, DMA_BUF, dma_buf));
	import(device, FLINK, 0);
	import_with_a_failing_seek(device, dma_buf, SEEK_END);

	gsgpu_bo_handle buffer = allocate(device);
	uint32_t name = export(buffer, FLINK);
	gsgpu_bo_handle by_name = import(device, FLINK, name);
	gsgpu_bo_handle by_dma_buf = import(device, DMA_BUF, export(buffer, DMA_BUF));
	print_same(buffer, by_name);
	print_same(buffer, by_dma_buf);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_bo_free, by_name);
	CALL(gsgpu_bo_free, by_dma_buf);
	import(device, FLINK, name);
	CALL(gsgpu_device_deinitialize, device);
}

static void import_own_buffers(void)
{
	int fd = open_node(CARD, true);
	gsgpu_device_handle device = initialize(fd);
	gsgpu_bo_handle buffer = allocate(device);

	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	buffer = allocate(device);
	import(device, FLINK, export(buffer, FLINK));
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x10000, LARGE_SIZE, &buffer);
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x10000, LARGE_SIZE, &buffer);
	export(buffer, KMS);
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	buffer = allocate(device);
	export(buffer, KMS);
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	buffer = allocate(device);
	fail_ioctl(0, 1, EACCES);
	export(buffer, DMA_BUF);
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));

	int peer = open_node(CARD, true);
	buffer = import(device, FLINK, name_object(peer, create_object(peer)));
	print_same(buffer, import(device, DMA_BUF, export_object(fd, kernel.last_handle)));
	CALL(gsgpu_device_deinitialize, device);
}

static void share_names_through_a_second_descriptor(void)
{
	gsgpu_device_handle device = open_with_a_second_descriptor();
	int peer = open_node(CARD, true);

	for (int step = 0; step < 4; step++) {
		gsgpu_bo_handle buffer = allocate(device);

		fail_ioctl(step, 1, EACCES);
		export(buffer, FLINK);
		fail_ioctl(0, 0, 0);
		export(buffer, FLINK);
		CALL(gsgpu_bo_free, buffer);
	}
	for (int step = 0; step < 4; step++) {
		uint32_t name = name_object(peer, create_object(peer));

		fail_ioctl(step, 1, EACCES);
		import(device, FLINK, name);
		fail_ioctl(0, 0, 0);
		gsgpu_bo_handle buffer = import(device, FLINK, name);
		export(buffer, FLINK);
		CALL(gsgpu_bo_free, buffer);
	}
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void share_after_failures(gsgpu_device_handle device, int peer, int error)
{
	for (int step = 0; step < 4; step++) {
		gsgpu_bo_handle buffer = allocate(device);

		fail_ioctl(step, 2, error);
		export(buffer, FLINK);
		CALL(gsgpu_bo_free, buffer);
	}
	for (int step = 0; step < 3; step++) {
		uint32_t name = name_object(peer, create_object(peer));

		fail_ioctl(step, 2, error);
		CALL(gsgpu_bo_free, import(device, FLINK, name));
	}

	gsgpu_bo_handle buffer = allocate(device);
	fail_ioctl(0, 2, error);
	int dma_buf = export(buffer, DMA_BUF);
	fail_ioctl(0, 2, error);
	CALL(gsgpu_bo_free, import(device, DMA_BUF, dma_buf));
	CALL(gsgpu_bo_free, buffer);
}

static void interrupt_shared_buffers(void)
{
	gsgpu_device_handle device = open_with_a_second_descriptor();
	int peer = open_node(CARD, true);

	share_after_failures(device, peer, EINTR);
	share_after_failures(device, peer, EAGAIN);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void keep_buffers_of_two_devices_apart(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_device_handle other = initialize(open_node(OTHER_CARD, true));
	int peer = open_node(OTHER_CARD, true);
	gsgpu_bo_handle buffer = allocate(device);
	uint32_t object = create_object(peer);
	uint32_t name = name_object(peer, object);

	require(export(buffer, FLINK) == name);
	export(buffer, KMS);
	gsgpu_bo_handle by_dma_buf = import(other, DMA_BUF, export_object(peer, object));
	gsgpu_bo_handle by_name = import(other, FLINK, name);
	print_same(buffer, by_dma_buf);
	print_same(buffer, by_name);
	CALL(gsgpu_bo_free, by_name);
	CALL(gsgpu_bo_free, by_dma_buf);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, other);
	CALL(gsgpu_device_deinitialize, device);
}

static void replace_the_second_descriptor(void)
{
	gsgpu_device_handle device = open_with_a_second_descriptor();
	gsgpu_bo_handle buffer = allocate(device);

	require(open_card() == device);
	export(buffer, FLINK);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void export_names_without_a_second_descriptor(void)
{
	gsgpu_device_handle device = initialize(open_node(RENDER, false));
	int peer = open_node(CARD, true);

	export(allocate(device), FLINK);
	import(device, FLINK, name_object(peer, create_object(peer)));
	kernel.is_dup_failing = true;
	require(open_card() == device);
	export(allocate(device), FLINK);
	import(device, FLINK, name_object(peer, create_object(peer)));
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

struct twins {
	uint32_t name;
	int dma_buf;
	gsgpu_bo_handle older;
	gsgpu_bo_handle newer;
};

static struct twins import_twins(gsgpu_device_handle device, int peer)
{
	uint32_t object = create_object(peer);
	struct twins twins = { .name = name_object(peer, object),
			       .dma_buf = export_object(peer, object) };

	twins.older = import(device, DMA_BUF, twins.dma_buf);
	twins.newer = import(device, FLINK, twins.name);
	print_same(twins.older, twins.newer);
	return twins;
}

static void free_one_twin(gsgpu_device_handle device, int peer, bool is_older_first)
{
	struct twins twins = import_twins(device, peer);
	gsgpu_bo_handle again = import(device, DMA_BUF, twins.dma_buf);

	print_same(again, twins.newer);
	CALL(gsgpu_bo_free, again);
	CALL(gsgpu_bo_free, is_older_first ? twins.older : twins.newer);
	gsgpu_bo_handle left = is_older_first ? twins.newer : twins.older;
	again = import(device, DMA_BUF, twins.dma_buf);
	print_same(again, left);
	CALL(gsgpu_bo_free, again);
	CALL(gsgpu_bo_free, left);
}

static void free_one_named_twin(gsgpu_device_handle device, int peer, bool is_older_first)
{
	struct twins twins = import_twins(device, peer);

	export(twins.older, FLINK);
	export(twins.newer, FLINK);
	gsgpu_bo_handle again = import(device, FLINK, twins.name);
	print_same(again, twins.older);
	CALL(gsgpu_bo_free, again);
	CALL(gsgpu_bo_free, is_older_first ? twins.older : twins.newer);
	gsgpu_bo_handle left = is_older_first ? twins.newer : twins.older;
	again = import(device, FLINK, twins.name);
	print_same(again, left);
	CALL(gsgpu_bo_free, again);
	CALL(gsgpu_bo_free, left);
}

static void export_the_older_twin(gsgpu_device_handle device, int peer,
				  enum gsgpu_bo_handle_type type)
{
	struct twins twins = import_twins(device, peer);

	export(twins.older, type);
	gsgpu_bo_handle again = import(device, DMA_BUF, twins.dma_buf);
	print_same(again, twins.older);
	CALL(gsgpu_bo_free, again);
	CALL(gsgpu_bo_free, twins.newer);
	CALL(gsgpu_bo_free, twins.older);
}

static void import_one_object_twice(void)
{
	gsgpu_device_handle device = open_with_a_second_descriptor();
	int peer = open_node(CARD, true);

	for (int is_older_first = 0; is_older_first < 2; is_older_first++) {
		free_one_twin(device, peer, is_older_first);
		free_one_named_twin(device, peer, is_older_first);
	}
	export_the_older_twin(device, peer, KMS);
	export_the_older_twin(device, peer, DMA_BUF);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void wait_for(gsgpu_bo_handle buffer, uint64_t timeout)
{
	bool busy;

	memset(&busy, 0xcc, sizeof(busy));
	CALL(gsgpu_bo_wait_for_idle, buffer, timeout, &busy);
	DUMP(busy);
}

static void wait_for_buffers(void)
{
	static const uint64_t timeouts[] = { 0, 5, UINT64_C(6000000000000000000),
					     GSGPU_TIMEOUT_INFINITE, GSGPU_TIMEOUT_INFINITE - 1 };
	static const uint32_t statuses[] = { 0, 1, 256 };
	gsgpu_bo_handle buffer = allocate(open_card());

	for (size_t i = 0; i < COUNT(timeouts); i++)
		wait_for(buffer, timeouts[i]);
	for (size_t i = 0; i < COUNT(statuses); i++) {
		kernel.idle_status = statuses[i];
		wait_for(buffer, 7);
	}
	fail_ioctl(0, 1, ETIME);
	wait_for(buffer, 7);
	kernel.is_clock_failing = true;
	wait_for(buffer, 7);
	wait_for(buffer, GSGPU_TIMEOUT_INFINITE);
}

static void use_user_memory(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_bo_handle buffer = UNTOUCHED;

	fail_ioctl(0, 1, EFAULT);
	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x7000000000, LARGE_SIZE, &buffer);
	require(buffer == UNTOUCHED);
	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x7000000000, LARGE_SIZE, &buffer);
	map(buffer);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, device);
}

static void close_a_device_with_live_buffers(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_bo_handle buffer = allocate(device);
	gsgpu_bo_list_handle list;

	CALL(gsgpu_bo_list_create, device, 1, &buffer, NULL, &list);
	CALL(gsgpu_device_deinitialize, device);
}

static void list_buffers(void)
{
	const uint32_t too_many = UINT32_MAX / 8 + 1;
	gsgpu_device_handle device = open_card();
	gsgpu_bo_handle buffers[] = { allocate(device), allocate(device), allocate(device) };
	uint8_t priorities[] = { 3, 200, 0 };
	gsgpu_bo_list_handle first = UNTOUCHED, second = UNTOUCHED;

	CALL(gsgpu_bo_list_create, device, 0, buffers, priorities, &first);
	CALL(gsgpu_bo_list_create, device, too_many, buffers, priorities, &first);
	require(first == UNTOUCHED);
	fail_ioctl(0, 1, EACCES);
	CALL(gsgpu_bo_list_create, device, 1, buffers, priorities, &first);
	printf("%s\n", first == UNTOUCHED ? "result untouched" : "result written");
	CALL(gsgpu_bo_list_create, device, 3, buffers, priorities, &first);
	CALL(gsgpu_bo_list_create, device, 2, buffers, NULL, &second);

	CALL(gsgpu_bo_list_update, second, 0, buffers, priorities);
	CALL(gsgpu_bo_list_update, second, too_many, buffers, priorities);
	fail_ioctl(0, 1, EACCES);
	CALL(gsgpu_bo_list_update, second, 1, buffers, priorities);
	CALL(gsgpu_bo_list_update, second, 2, buffers + 1, priorities + 1);
	CALL(gsgpu_bo_list_update, second, 1, buffers, NULL);

	fail_ioctl(0, 1, EACCES);
	CALL(gsgpu_bo_list_destroy, first);
	CALL(gsgpu_bo_list_destroy, first);
	CALL(gsgpu_bo_list_destroy, second);
}

static void use_every_command(gsgpu_device_handle device)
{
	gsgpu_bo_handle buffers[] = { allocate(device), UNTOUCHED };
	struct gsgpu_bo_metadata metadata = { .flags = 1 };
	gsgpu_bo_list_handle list;

	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x10000, SIZE, &buffers[1]);
	CALL(gsgpu_bo_set_metadata, buffers[0], &metadata);
	describe(buffers[0]);
	map(buffers[0]);
	CALL(gsgpu_bo_cpu_unmap, buffers[0]);
	wait_for(buffers[0], 5);
	CALL(gsgpu_bo_va_op, buffers[0], 0, SIZE, 0x200000, 0, GSGPU_VA_OP_MAP);
	CALL(gsgpu_bo_va_op, buffers[0], 0, SIZE, 0x200000, 0, GSGPU_VA_OP_UNMAP);
	CALL(gsgpu_bo_list_create, device, 2, buffers, NULL, &list);
	CALL(gsgpu_bo_list_update, list, 1, buffers, NULL);
	CALL(gsgpu_bo_list_destroy, list);
	CALL(gsgpu_bo_free, buffers[1]);
	CALL(gsgpu_bo_free, buffers[0]);
}

static void use_buffers_beside_a_second_descriptor(void)
{
	gsgpu_device_handle device = open_with_a_second_descriptor();
	gsgpu_bo_handle buffer = allocate(device);
	int peer = open_node(CARD, true);

	export(buffer, DMA_BUF);
	import_with_a_failing_seek(device, export_object(peer, create_object(peer)), SEEK_END);
	use_every_command(device);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void interrupt_every_command(void)
{
	static const int errors[] = { EINTR, EAGAIN };
	gsgpu_device_handle device = open_card();

	for (size_t i = 0; i < COUNT(errors); i++) {
		int success_count = 0;

		do {
			fail_ioctl(success_count++, 2, errors[i]);
			use_every_command(device);
		} while (!kernel.fail_count);
	}
	CALL(gsgpu_device_deinitialize, device);
}

static void use_and_free_buffers(gsgpu_device_handle device, uint32_t peer_name)
{
	gsgpu_bo_handle buffers[] = { allocate(device), UNTOUCHED };
	gsgpu_bo_list_handle list;

	CALL(gsgpu_create_bo_from_user_mem, device, (void *)0x10000, SIZE, &buffers[1]);
	uint32_t name = export(buffers[0], FLINK);
	int dma_buf = export(buffers[0], DMA_BUF);
	CALL(gsgpu_bo_free, import(device, FLINK, name));
	CALL(gsgpu_bo_free, import(device, DMA_BUF, dma_buf));
	require(!close(dma_buf));
	map(buffers[0]);
	CALL(gsgpu_bo_list_create, device, 2, buffers, NULL, &list);
	CALL(gsgpu_bo_list_update, list, 1, buffers, NULL);
	CALL(gsgpu_bo_list_destroy, list);
	CALL(gsgpu_bo_free, import(device, FLINK, peer_name));

	fail_ioctl(0, 1, EACCES);
	allocate(device);
	fail_ioctl(0, 1, EACCES);
	import(device, FLINK, peer_name);
	fail_ioctl(0, 1, EACCES);
	CALL(gsgpu_bo_list_create, device, 2, buffers, NULL, &list);
	CALL(gsgpu_bo_free, buffers[1]);
	CALL(gsgpu_bo_free, buffers[0]);
}

static void free_all_memory(void)
{
	gsgpu_device_handle device = open_card();
	int peer = open_node(CARD, true);
	uint32_t peer_name = name_object(peer, create_object(peer));

	use_and_free_buffers(device, peer_name);
	size_t used = mallinfo2().uordblks;
	for (int i = 0; i < 10; i++)
		use_and_free_buffers(device, peer_name);
	printf("%zd bytes left\n", (ssize_t)(mallinfo2().uordblks - used));
	CALL(gsgpu_device_deinitialize, device);
}

static void query_size_alignment(void)
{
	struct gsgpu_buffer_size_alignments alignments;

	CALL(gsgpu_query_buffer_size_alignment, open_card(), &alignments);
	DUMP(alignments);
}

struct shared_device {
	gsgpu_device_handle device;
	gsgpu_bo_handle buffer;
	uint32_t name;
	int dma_buf;
	int result;
};

static void *export_names(void *argument)
{
	const struct shared_device *shared = argument;

	for (int i = 0; i < ROUNDS; i++) {
		struct gsgpu_bo_alloc_request request = { SIZE, 0, GSGPU_GEM_DOMAIN_GTT, 0 };
		gsgpu_bo_handle buffer;
		uint32_t name;

		require(!gsgpu_bo_alloc(shared->device, &request, &buffer));
		require(!gsgpu_bo_export(buffer, FLINK, &name));
		require(!gsgpu_bo_free(buffer));
	}
	return NULL;
}

static void *import_names(void *argument)
{
	const struct shared_device *shared = argument;

	for (int i = 0; i < ROUNDS; i++) {
		struct gsgpu_bo_import_result result;

		require(!gsgpu_bo_import(shared->device, FLINK, shared->name, &result));
		usleep(5000);
		require(!gsgpu_bo_free(result.buf_handle));
	}
	return NULL;
}

static void *import_and_free(void *argument)
{
	const struct shared_device *shared = argument;

	for (int i = 0; i < ROUNDS; i++) {
		struct gsgpu_bo_import_result result;
		struct gsgpu_bo_info info;

		require(!gsgpu_bo_import(shared->device, DMA_BUF, shared->dma_buf, &result));
		require(!gsgpu_bo_query_info(result.buf_handle, &info));
		require(!gsgpu_bo_free(result.buf_handle));
	}
	return NULL;
}

static void *map_and_unmap(void *argument)
{
	const struct shared_device *shared = argument;

	for (int i = 0; i < ROUNDS; i++) {
		void *address;

		require(!gsgpu_bo_cpu_map(shared->buffer, &address));
		usleep(1000);
		require(!gsgpu_bo_cpu_unmap(shared->buffer));
	}
	return NULL;
}

static void run_at_once(void *(*first)(void *), void *(*second)(void *),
			unsigned long slow_request, struct shared_device *shared)
{
	pthread_t threads[2];

	kernel.is_quiet = true;
	kernel.slow_request = slow_request;
	kernel.refusal_count = 0;
	require(!pthread_create(&threads[0], NULL, first, shared));
	require(!pthread_create(&threads[1], NULL, second, shared));
	for (int i = 0; i < 2; i++)
		require(!pthread_join(threads[i], NULL));
	printf("%u refused calls, %d maps left\n", kernel.refusal_count, count_maps());
}

static void export_and_import_at_once(void)
{
	struct shared_device shared = { .device = open_with_a_second_descriptor() };
	int peer = open_node(CARD, true);

	shared.name = name_object(peer, create_object(peer));
	run_at_once(export_names, import_names, DRM_IOCTL_GEM_FLINK, &shared);
}

static void import_names_at_once(void)
{
	struct shared_device shared = { .device = open_with_a_second_descriptor() };
	int peer = open_node(CARD, true);

	shared.name = name_object(peer, create_object(peer));
	run_at_once(import_names, import_names, DRM_IOCTL_GEM_OPEN, &shared);
}

static void import_and_free_at_once(void)
{
	struct shared_device shared = { .device = open_card() };
	int peer = open_node(CARD, true);

	shared.dma_buf = export_object(peer, create_object(peer));
	run_at_once(import_and_free, import_and_free, DRM_IOCTL_PRIME_FD_TO_HANDLE, &shared);
	run_at_once(import_and_free, import_and_free, DRM_IOCTL_GEM_CLOSE, &shared);
}

static void map_at_once(void)
{
	struct shared_device shared = { .device = open_card() };

	shared.buffer = allocate(shared.device);
	run_at_once(map_and_unmap, map_and_unmap, DRM_IOCTL_GSGPU_GEM_MMAP, &shared);
}

static void *export_one_name(void *argument)
{
	struct shared_device *shared = argument;
	uint32_t name;

	shared->result = gsgpu_bo_export(shared->buffer, FLINK, &name);
	return NULL;
}

static void *import_one_name(void *argument)
{
	struct shared_device *shared = argument;
	struct gsgpu_bo_import_result result;

	shared->result = gsgpu_bo_import(shared->device, FLINK, shared->name, &result);
	return NULL;
}

static void *wait_for_one_buffer(void *argument)
{
	struct shared_device *shared = argument;
	bool busy;

	shared->result = gsgpu_bo_wait_for_idle(shared->buffer, GSGPU_TIMEOUT_INFINITE, &busy);
	return NULL;
}

static pthread_t start_paused_call(unsigned long request, void *(*call)(void *),
				   struct shared_device *shared)
{
	pthread_t thread;

	require(!sem_init(&kernel.pause, 0, 0) && !sem_init(&kernel.duplication, 0, 0) &&
		!sem_init(&kernel.resumption, 0, 0));
	kernel.paused_request = request;
	kernel.is_quiet = true;
	require(!pthread_create(&thread, NULL, call, shared));
	require(!sem_wait(&kernel.pause));
	return thread;
}

/* Resumes a paused call and reports whether it was still paused. */
static bool finish_paused_call(pthread_t thread)
{
	int unused;

	require(!sem_post(&kernel.resumption));
	require(!pthread_join(thread, NULL));
	require(!sem_getvalue(&kernel.resumption, &unused));
	require(!sem_destroy(&kernel.pause) && !sem_destroy(&kernel.duplication) &&
		!sem_destroy(&kernel.resumption));
	return !unused;
}

static int replace_the_descriptor_at(unsigned long request, int fd, void *(*call)(void *),
				     struct shared_device *shared)
{
	pthread_t thread = start_paused_call(request, call, shared);
	gsgpu_device_handle device;
	uint32_t major, minor;

	require(!gsgpu_device_initialize(fd, &major, &minor, &device));
	finish_paused_call(thread);
	return shared->result;
}

static void use_a_buffer_during_a_wait(void)
{
	struct shared_device shared = { .device = open_card() };
	struct gsgpu_bo_import_result result;
	void *address;

	shared.buffer = allocate(shared.device);
	kernel.refusal_count = 0;
	pthread_t thread = start_paused_call(DRM_IOCTL_GSGPU_GEM_WAIT_IDLE, wait_for_one_buffer,
					     &shared);
	require(!gsgpu_bo_cpu_map(shared.buffer, &address));
	require(!gsgpu_bo_cpu_unmap(shared.buffer));
	require(!gsgpu_bo_export(shared.buffer, FLINK, &shared.name));
	require(!gsgpu_bo_import(shared.device, FLINK, shared.name, &result));
	require(!gsgpu_bo_free(result.buf_handle));
	require(!sem_post(&kernel.duplication));
	bool is_waiting = finish_paused_call(thread);
	printf("the wait gives %d %s the other calls, %u refused calls\n", shared.result,
	       is_waiting ? "after" : "before", kernel.refusal_count);
}

static void use_a_buffer_during_an_import(void)
{
	struct shared_device shared = { .device = open_with_a_second_descriptor() };
	int peer = open_node(CARD, true);
	uint32_t names[] = { name_object(peer, create_object(peer)),
			     name_object(peer, create_object(peer)) };
	uint32_t name;

	shared.buffer = allocate(shared.device);
	kernel.refusal_count = 0;
	for (int i = 0; i < 2; i++) {
		shared.name = names[i];
		pthread_t thread = start_paused_call(DRM_IOCTL_GEM_OPEN, import_one_name, &shared);
		require(!sem_post(&kernel.duplication));
		int result = i ? gsgpu_bo_free(shared.buffer) :
				 gsgpu_bo_export(shared.buffer, FLINK, &name);
		finish_paused_call(thread);
		printf("the %s gives %d, the import %d, %u refused calls\n", i ? "free" : "export",
		       result, shared.result, kernel.refusal_count);
	}
}

static void replace_the_descriptor_during_a_call(void)
{
	struct shared_device shared = { .device = open_with_a_second_descriptor() };
	int peer = open_node(CARD, true);
	int second = open_node(CARD, true);
	int third = open_node(CARD, true);
	int fourth = open_node(CARD, true);
	gsgpu_bo_handle other = allocate(shared.device);

	shared.buffer = allocate(shared.device);
	shared.name = name_object(peer, create_object(peer));
	kernel.refusal_count = 0;
	int exported = replace_the_descriptor_at(DRM_IOCTL_PRIME_FD_TO_HANDLE, second,
						 export_one_name, &shared);
	int imported = replace_the_descriptor_at(DRM_IOCTL_GEM_OPEN, third, import_one_name,
						 &shared);
	shared.buffer = other;
	int named = replace_the_descriptor_at(DRM_IOCTL_GEM_FLINK, fourth, export_one_name,
					      &shared);
	printf("the exports give %d and %d, the import %d, %u refused calls\n", exported, named,
	       imported, kernel.refusal_count);
}

const struct scenario buffer_scenarios[] = {
	SCENARIO(allocate_buffers),
	SCENARIO(describe_buffers),
	SCENARIO(map_buffers),
	SCENARIO(export_buffers),
	SCENARIO(import_buffers),
	SCENARIO(import_own_buffers),
	SCENARIO(share_names_through_a_second_descriptor),
	SCENARIO(interrupt_shared_buffers),
	SCENARIO(keep_buffers_of_two_devices_apart),
	SCENARIO(replace_the_second_descriptor),
	SCENARIO(export_names_without_a_second_descriptor),
	SCENARIO(import_one_object_twice),
	SCENARIO(wait_for_buffers),
	SCENARIO(use_user_memory),
	SCENARIO(close_a_device_with_live_buffers),
	SCENARIO(list_buffers),
	SCENARIO(use_buffers_beside_a_second_descriptor),
	SCENARIO(interrupt_every_command),
	SCENARIO(free_all_memory),
	SCENARIO(query_size_alignment),
	SCENARIO(export_and_import_at_once),
	SCENARIO(import_names_at_once),
	SCENARIO(import_and_free_at_once),
	SCENARIO(map_at_once),
	SCENARIO(use_a_buffer_during_a_wait),
	SCENARIO(use_a_buffer_during_an_import),
	SCENARIO(replace_the_descriptor_during_a_call),
};
const size_t buffer_scenario_count = COUNT(buffer_scenarios);
