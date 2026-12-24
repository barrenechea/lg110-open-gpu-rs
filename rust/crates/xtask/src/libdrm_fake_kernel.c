#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <time.h>
#include <unistd.h>

#include "drm.h"
#include "libdrm_fake_kernel.h"

#define DRM_MAJOR 226
#define CARD_MINORS 64
#define RENDER_MINOR 128
#define MAX_NODES 64
#define FIRST_DESCRIPTOR 100
#define MAX_HANDLES 256
#define MAX_OBJECTS 512
#define MAX_LISTS 8
#define MAX_CONTEXTS 8
#define FIRST_SEQUENCE (UINT64_C(1) << 32)
#define MAX_MAPS 8
#define FIRST_NAME 0x1000
#define PAGE UINT64_C(0x4000)
#define FIRST_MAP_OFFSET (UINT64_C(1) << 32)
#define MAP_STRIDE UINT64_C(0x20000)
#define NODE_SIZE (UINT64_C(1) << 34)
#define DMA_BUF_MAGIC 0x6675622d616d64
#define SYSFS "/sys/dev/char/"
#define REAL(name) ((__typeof__(&name))dlsym(RTLD_NEXT, #name))

struct node {
	dev_t device;
	ino_t inode;
	unsigned minor;
	bool is_authenticated;
	struct handle {
		struct object *object;
		bool is_registered;
	} handles[MAX_HANDLES];
	struct context {
		bool is_live;
		uint16_t submit_counts[GSGPU_HW_IP_NUM][RINGS];
	} contexts[MAX_CONTEXTS];
};

struct object {
	unsigned device;
	uint64_t size;
	uint32_t name;
	bool is_user_memory;
	struct drm_gsgpu_gem_create_in request;
	struct drm_gsgpu_gem_metadata metadata;
};

struct dma_buf {
	uint64_t magic;
	uint64_t object;
};

struct fake_kernel kernel;

static struct node nodes[MAX_NODES];
static int node_count;
static struct object objects[MAX_OBJECTS];
static int object_count;
static uint32_t name_counts[RENDER_MINOR];
static bool lists[MAX_LISTS];
static struct {
	void *address;
	off_t offset;
} maps[MAX_MAPS];
static pthread_mutex_t kernel_mutex = PTHREAD_MUTEX_INITIALIZER;

static void __attribute__((format(printf, 1, 2))) say(const char *format, ...)
{
	va_list arguments;

	if (kernel.is_quiet)
		return;
	va_start(arguments, format);
	vprintf(format, arguments);
	va_end(arguments);
}

static int fail(int error)
{
	errno = error;
	return -1;
}

static int number(int fd)
{
	return fd < 0 ? fd : fd - FIRST_DESCRIPTOR + 3;
}

static void add_sysfs_node(const char *directory, const char *name)
{
	char path[64];

	mkdir("sys", 0755);
	snprintf(path, sizeof(path), "sys/%s", directory);
	mkdir(path, 0755);
	snprintf(path, sizeof(path), "sys/%s/%s", directory, name);
	int fd = creat(path, 0644);
	if (fd < 0 || REAL(close)(fd))
		abort();
}

void start_fake_kernel(void)
{
	/* Descriptors the caller left open would change the numbers in the output. */
	int last;
	do {
		last = open("/dev/null", O_RDONLY);
		if (last < 0)
			abort();
	} while (last < FIRST_DESCRIPTOR);
	for (int fd = FIRST_DESCRIPTOR; fd < 2 * FIRST_DESCRIPTOR; fd++)
		REAL(close)(fd);
	add_sysfs_node("0", "card0");
	add_sysfs_node("0", "renderD128");
	add_sysfs_node("1", "card1");
	add_sysfs_node("5", "renderD133");
	add_sysfs_node("12", "card12");
	add_sysfs_node("21", "card21");
	add_sysfs_node("70", "card70");
}

int open_node(unsigned minor, bool is_authenticated)
{
	struct stat status;
	int fd = memfd_create("node", 0);

	if (fd < 0 || node_count == MAX_NODES || REAL(fstat)(fd, &status) || ftruncate(fd, NODE_SIZE))
		abort();
	nodes[node_count++] = (struct node){ .device = status.st_dev,
					     .inode = status.st_ino,
					     .minor = minor,
					     .is_authenticated = is_authenticated };
	printf("open minor %u = %d\n", minor, number(fd));
	return fd;
}

int open_other(void)
{
	int fd = memfd_create("other", 0);

	printf("open other = %d\n", number(fd));
	return fd;
}

void fail_ioctl(int after, int count, int error)
{
	kernel.fail_after = after;
	kernel.fail_count = count;
	kernel.fail_errno = error;
}

int count_maps(void)
{
	int count = 0;

	for (int i = 0; i < MAX_MAPS; i++)
		count += maps[i].address != NULL;
	return count;
}

static struct node *find_node(int fd)
{
	struct stat status;
	int saved = errno;
	struct node *found = NULL;

	if (!REAL(fstat)(fd, &status))
		for (int i = 0; i < node_count; i++)
			if (nodes[i].device == status.st_dev && nodes[i].inode == status.st_ino)
				found = &nodes[i];
	errno = saved;
	return found;
}

static struct object *find_dma_buf(int fd)
{
	struct dma_buf dma_buf = {};
	int saved = errno;
	bool is_found = pread(fd, &dma_buf, sizeof(dma_buf), 0) == sizeof(dma_buf) &&
			dma_buf.magic == DMA_BUF_MAGIC;

	errno = saved;
	return is_found ? &objects[dma_buf.object] : NULL;
}

int fstat(int fd, struct stat *status)
{
	const struct node *node = find_node(fd);
	int result = REAL(fstat)(fd, status);

	if (node) {
		status->st_mode = S_IFCHR | 0660;
		status->st_rdev = makedev(DRM_MAJOR, node->minor);
	}
	return result;
}

static bool sysfs_directory(const char *path, char *directory, size_t size)
{
	unsigned major, minor;

	if (sscanf(path, SYSFS "%u:%u/device/drm", &major, &minor) != 2 || major != DRM_MAJOR)
		return false;
	snprintf(directory, size, "sys/%u", minor % RENDER_MINOR);
	return true;
}

/* Refuses a sysfs path, as only a stat may ask for one. */
int access(const char *path, int mode)
{
	unsigned minor;

	if (sscanf(path, "/dev/dri/card%u", &minor) == 1 && minor < CARD_MINORS)
		return 0;
	if (sscanf(path, "/dev/dri/renderD%u", &minor) == 1 && minor >= RENDER_MINOR)
		return 0;
	if (!strncmp(path, SYSFS, strlen(SYSFS)) || !strncmp(path, "/dev/dri/", 9))
		return fail(ENOENT);
	return REAL(access)(path, mode);
}

int stat(const char *restrict path, struct stat *restrict status)
{
	char directory[32];

	if (sysfs_directory(path, directory, sizeof(directory)))
		path = directory;
	return REAL(stat)(path, status);
}

DIR *opendir(const char *path)
{
	char directory[32];

	if (sysfs_directory(path, directory, sizeof(directory)))
		path = directory;
	return REAL(opendir)(path);
}

int dup(int fd)
{
	int result = kernel.is_dup_failing ? -1 : REAL(dup)(fd);

	say("  dup(%d) = %d\n", number(fd), number(result));
	if (kernel.is_dup_awaited) {
		kernel.is_dup_awaited = false;
		sem_post(&kernel.limit_start);
	}
	return result;
}

int close(int fd)
{
	if (find_node(fd) || find_dma_buf(fd))
		say("  close(%d)\n", number(fd));
	int result = REAL(close)(fd);
	int code = errno;
	if (result) {
		say("  close(%d) fails\n", number(fd));
		errno = code;
	}
	return result;
}

off_t lseek(int fd, off_t offset, int whence)
{
	bool is_failing = whence == kernel.failing_whence;

	if (!find_dma_buf(fd))
		return REAL(lseek)(fd, offset, whence);
	say("  lseek(%d, %jd, %d)%s\n", number(fd), (intmax_t)offset, whence,
	    is_failing ? " fails" : "");
	if (is_failing)
		return fail(ESPIPE);
	return REAL(lseek)(fd, offset, whence);
}

static void *map_node(void *address, size_t length, int protection, int flags, int fd,
		      off_t offset)
{
	say("  mmap(%p, %#zx, %d, %d, %d, %#jx)%s\n", address, length, protection, flags,
	    number(fd), (intmax_t)offset, kernel.is_mmap_failing ? " fails" : "");
	if (kernel.is_mmap_failing) {
		errno = EACCES;
		return MAP_FAILED;
	}
	void *result = REAL(mmap)(address, length, protection, flags, fd, offset);
	if (result == MAP_FAILED)
		return result;
	for (int i = 0; i < MAX_MAPS; i++)
		if (!maps[i].address) {
			maps[i].address = result;
			maps[i].offset = offset;
			return result;
		}
	abort();
}

void *mmap(void *address, size_t length, int protection, int flags, int fd, off_t offset)
{
	if (!find_node(fd))
		return REAL(mmap)(address, length, protection, flags, fd, offset);
	pthread_mutex_lock(&kernel_mutex);
	void *result = map_node(address, length, protection, flags, fd, offset);
	pthread_mutex_unlock(&kernel_mutex);
	return result;
}

static int unmap_node(void *address, size_t length)
{
	for (int i = 0; address && i < MAX_MAPS; i++)
		if (maps[i].address == address) {
			say("  munmap(the map of %#jx, %#zx)%s\n", (intmax_t)maps[i].offset, length,
			    kernel.is_munmap_failing ? " fails" : "");
			if (kernel.is_munmap_failing)
				return fail(ENOMEM);
			maps[i].address = NULL;
			return REAL(munmap)(address, length);
		}
	say("  munmap(no live map, %#zx)\n", length);
	kernel.refusal_count++;
	return REAL(munmap)(address, length);
}

int munmap(void *address, size_t length)
{
	pthread_mutex_lock(&kernel_mutex);
	int result = unmap_node(address, length);
	pthread_mutex_unlock(&kernel_mutex);
	return result;
}

int clock_gettime(clockid_t clock, struct timespec *time)
{
	static int read_count;

	if (clock != CLOCK_MONOTONIC)
		return REAL(clock_gettime)(clock, time);
	if (kernel.is_clock_failing)
		return fail(EINVAL);
	*time = (struct timespec){ .tv_sec = 5000000000, .tv_nsec = 123456789 + read_count++ };
	return 0;
}

static void fill(void *data, size_t size, uint32_t seed)
{
	unsigned char *bytes = data;

	for (size_t i = 0; i < size; i++)
		bytes[i] = (unsigned char)(seed * 31 + i * 7 + 1);
}

static int answer_info(const struct drm_gsgpu_info *info)
{
	const uint32_t *words = (const uint32_t *)&info->mode_crtc;
	unsigned char answer[1024];
	size_t size = info->return_size < sizeof(answer) ? info->return_size : sizeof(answer);
	void *result = (void *)(uintptr_t)info->return_pointer;

	say(" INFO query=%#x size=%u request=%x,%x,%x,%x", info->query, info->return_size,
	    words[0], words[1], words[2], words[3]);
	if (!result)
		return fail(EFAULT);
	fill(answer, sizeof(answer), info->query + words[0] + words[1] + words[2] + words[3]);
	if (info->query == GSGPU_INFO_ACCEL_WORKING)
		memcpy(answer, &kernel.accel_working, sizeof(kernel.accel_working));
	if (info->query == GSGPU_INFO_DEV_INFO)
		memcpy(answer, &kernel.device, sizeof(kernel.device));
	memcpy(result, answer, size);
	return 0;
}

static void answer_string(char *string, __kernel_size_t *length, const char *text)
{
	if (string)
		memcpy(string, text, strlen(text) < *length ? strlen(text) : *length);
	*length = strlen(text);
}

static int answer_version(struct drm_version *version)
{
	say(" VERSION name=%zu%s date=%zu%s desc=%zu%s", (size_t)version->name_len,
	    version->name ? "+" : "", (size_t)version->date_len, version->date ? "+" : "",
	    (size_t)version->desc_len, version->desc ? "+" : "");
	version->version_major = kernel.version_major;
	version->version_minor = kernel.version_minor;
	version->version_patchlevel = 9;
	answer_string(version->name, &version->name_len, kernel.has_version_strings ? "gsgpu" : "");
	answer_string(version->date, &version->date_len, kernel.has_version_strings ? "2026" : "");
	answer_string(version->desc, &version->desc_len, kernel.has_version_strings ? "LG" : "");
	return 0;
}

static unsigned device_of(const struct node *node)
{
	return node->minor % RENDER_MINOR;
}

static struct object *find_object(struct node *node, uint32_t handle)
{
	return handle < MAX_HANDLES ? node->handles[handle].object : NULL;
}

static uint32_t add_handle(struct node *node, struct object *object)
{
	for (uint32_t handle = 1; handle < MAX_HANDLES; handle++)
		if (!node->handles[handle].object) {
			node->handles[handle] = (struct handle){ .object = object };
			kernel.last_handle = handle;
			say(" gives handle %u", handle);
			return handle;
		}
	abort();
}

static struct object *add_object(struct node *node, uint64_t size)
{
	struct object *object = &objects[object_count++];

	if (object_count == MAX_OBJECTS)
		abort();
	object->device = device_of(node);
	object->size = (size + PAGE - 1) / PAGE * PAGE;
	return object;
}

static int answer_create(struct node *node, union drm_gsgpu_gem_create *create)
{
	struct drm_gsgpu_gem_create_in request = create->in;

	say(" GEM_CREATE size=%#" PRIx64 " alignment=%#" PRIx64 " domains=%#" PRIx64
	    " flags=%#" PRIx64, (uint64_t)request.bo_size, (uint64_t)request.alignment,
	    (uint64_t)request.domains, (uint64_t)request.domain_flags);
	struct object *object = add_object(node, request.bo_size);
	object->request = request;
	uint32_t handle = add_handle(node, object);
	memset(create, 0, sizeof(*create));
	create->out.handle = kernel.is_handle_zero ? 0 : handle;
	return 0;
}

static int answer_user_memory(struct node *node, struct drm_gsgpu_gem_userptr *memory)
{
	say(" GEM_USERPTR address=%#" PRIx64 " size=%#" PRIx64 " flags=%#x", (uint64_t)memory->addr,
	    (uint64_t)memory->size, memory->flags);
	struct object *object = add_object(node, memory->size);
	object->is_user_memory = true;
	memory->handle = add_handle(node, object);
	return 0;
}

static bool has_handle(const struct object *object)
{
	for (int i = 0; i < node_count; i++)
		for (int handle = 0; handle < MAX_HANDLES; handle++)
			if (nodes[i].handles[handle].object == object)
				return true;
	return false;
}

static int answer_close(struct node *node, const struct drm_gem_close *close)
{
	struct object *object = find_object(node, close->handle);

	say(" GEM_CLOSE handle=%u pad=%u", close->handle, close->pad);
	if (!object)
		return fail(EINVAL);
	node->handles[close->handle] = (struct handle){};
	if (!has_handle(object))
		object->name = 0;
	return 0;
}

static int answer_flink(struct node *node, struct drm_gem_flink *flink)
{
	struct object *object = find_object(node, flink->handle);

	say(" GEM_FLINK handle=%u name=%u", flink->handle, flink->name);
	if (!node->is_authenticated)
		return fail(EACCES);
	if (!object)
		return fail(ENOENT);
	if (!object->name)
		object->name = FIRST_NAME + name_counts[object->device]++;
	flink->name = object->name;
	return 0;
}

static int answer_open(struct node *node, struct drm_gem_open *open)
{
	say(" GEM_OPEN name=%#x handle=%u size=%#" PRIx64, open->name, open->handle,
	    (uint64_t)open->size);
	if (!node->is_authenticated)
		return fail(EACCES);
	for (int i = 0; i < object_count; i++)
		if (open->name && objects[i].name == open->name &&
		    objects[i].device == device_of(node)) {
			open->handle = add_handle(node, &objects[i]);
			open->size = objects[i].size;
			return 0;
		}
	return fail(ENOENT);
}

static int answer_prime_export(struct node *node, struct drm_prime_handle *prime)
{
	struct object *object = find_object(node, prime->handle);

	say(" PRIME_HANDLE_TO_FD handle=%u flags=%#x fd=%d", prime->handle, prime->flags, prime->fd);
	if (!object)
		return fail(ENOENT);
	struct dma_buf dma_buf = { DMA_BUF_MAGIC, object - objects };
	if (object->size < sizeof(dma_buf))
		abort();
	prime->fd = memfd_create("dma-buf", MFD_CLOEXEC);
	if (prime->fd < 0 || pwrite(prime->fd, &dma_buf, sizeof(dma_buf), 0) != sizeof(dma_buf) ||
	    ftruncate(prime->fd, object->size))
		abort();
	node->handles[prime->handle].is_registered = true;
	say(" gives %d", number(prime->fd));
	return 0;
}

static int answer_prime_import(struct node *node, struct drm_prime_handle *prime)
{
	struct object *object = find_dma_buf(prime->fd);
	uint32_t found = 0;

	say(" PRIME_FD_TO_HANDLE handle=%u flags=%#x fd=%d", prime->handle, prime->flags,
	    number(prime->fd));
	if (!object)
		return fail(fcntl(prime->fd, F_GETFD) == -1 ? EBADF : EINVAL);
	if (object->device != device_of(node))
		abort();
	for (uint32_t handle = 1; handle < MAX_HANDLES; handle++)
		if (node->handles[handle].object == object && node->handles[handle].is_registered) {
			/* The kernel would answer either of the two (drm_prime.c). */
			if (found)
				abort();
			found = handle;
		}
	if (!found) {
		found = add_handle(node, object);
		node->handles[found].is_registered = true;
	}
	prime->handle = found;
	return 0;
}

static int answer_metadata(struct node *node, struct drm_gsgpu_gem_metadata *metadata)
{
	struct object *object = find_object(node, metadata->handle);
	const unsigned char *bytes = (const unsigned char *)metadata->data.data;
	uint32_t hash = 2166136261;

	for (size_t i = 0; i < sizeof(metadata->data.data); i++)
		hash = (hash ^ bytes[i]) * 16777619;
	say(" GEM_METADATA handle=%u op=%u flags=%#" PRIx64 " tiling=%#" PRIx64 " size=%u hash=%#x",
	    metadata->handle, metadata->op, (uint64_t)metadata->data.flags,
	    (uint64_t)metadata->data.tiling_info, metadata->data.data_size_bytes, hash);
	if (!object)
		return fail(ENOENT);
	if (metadata->op == GSGPU_GEM_METADATA_OP_SET_METADATA) {
		if (!metadata->data.data_size_bytes)
			metadata->data.flags = object->metadata.data.flags;
		object->metadata = *metadata;
		return 0;
	}
	metadata->data = object->metadata.data;
	fill((char *)metadata->data.data + metadata->data.data_size_bytes,
	     sizeof(metadata->data.data) - metadata->data.data_size_bytes, 3);
	if (kernel.metadata_size)
		metadata->data.data_size_bytes = kernel.metadata_size;
	return 0;
}

static int answer_op(struct node *node, const struct drm_gsgpu_gem_op *op)
{
	struct object *object = find_object(node, op->handle);
	struct drm_gsgpu_gem_create_in *created = (void *)(uintptr_t)op->value;

	say(" GEM_OP handle=%u op=%u", op->handle, op->op);
	if (!object)
		return fail(ENOENT);
	*created = object->request;
	created->bo_size = object->size;
	created->domains |= kernel.extra_domains;
	return 0;
}

static int answer_mmap(struct node *node, union drm_gsgpu_gem_mmap *map)
{
	struct object *object = find_object(node, map->in.handle);
	uint32_t handle = map->in.handle;

	say(" GEM_MMAP handle=%u pad=%u", handle, map->in._pad);
	if (!object)
		return fail(ENOENT);
	if (object->is_user_memory)
		return fail(EPERM);
	map->out.addr_ptr = FIRST_MAP_OFFSET + handle * MAP_STRIDE;
	return 0;
}

static int answer_wait_idle(struct node *node, union drm_gsgpu_gem_wait_idle *wait)
{
	say(" GEM_WAIT_IDLE handle=%u flags=%u timeout=%" PRIu64, wait->in.handle, wait->in.flags,
	    (uint64_t)wait->in.timeout);
	if (!find_object(node, wait->in.handle))
		return fail(ENOENT);
	memset(wait, 0, sizeof(*wait));
	wait->out.status = kernel.idle_status;
	return 0;
}

static int answer_va(struct node *node, const struct drm_gsgpu_gem_va *va)
{
	say(" GEM_VA handle=%u pad=%u operation=%u flags=%#x address=%#" PRIx64 " offset=%#" PRIx64
	    " size=%#" PRIx64, va->handle, va->_pad, va->operation, va->flags,
	    (uint64_t)va->va_address, (uint64_t)va->offset_in_bo, (uint64_t)va->map_size);
	if (va->operation == GSGPU_VA_OP_CLEAR || va->flags & GSGPU_VM_PAGE_PRT)
		return 0;
	return find_object(node, va->handle) ? 0 : fail(ENOENT);
}

static int answer_list(union drm_gsgpu_bo_list *list)
{
	const struct drm_gsgpu_bo_list_entry *entries = (void *)(uintptr_t)list->in.bo_info_ptr;
	uint32_t handle = list->in.list_handle;

	say(" BO_LIST operation=%u handle=%u number=%u entry=%u%s", list->in.operation, handle,
	    list->in.bo_number, list->in.bo_info_size, entries ? "" : " no entries");
	for (uint32_t i = 0; entries && i < list->in.bo_number; i++)
		say(" %u:%u", entries[i].bo_handle, entries[i].bo_priority);
	switch (list->in.operation) {
	case GSGPU_BO_LIST_OP_CREATE:
		for (handle = 1; handle < MAX_LISTS && lists[handle]; handle++)
			;
		if (handle == MAX_LISTS)
			abort();
		lists[handle] = true;
		break;
	case GSGPU_BO_LIST_OP_DESTROY:
		if (handle < MAX_LISTS)
			lists[handle] = false;
		handle = 0;
		break;
	default:
		if (handle >= MAX_LISTS || !lists[handle])
			return fail(ENOENT);
	}
	memset(list, 0, sizeof(*list));
	list->out.list_handle = handle;
	return 0;
}

static struct context *find_context(struct node *node, uint32_t id)
{
	return id < MAX_CONTEXTS && node->contexts[id].is_live ? &node->contexts[id] : NULL;
}

static int answer_context(struct node *node, union drm_gsgpu_ctx *context)
{
	struct drm_gsgpu_ctx_in request = context->in;
	uint32_t id;

	say(" CTX op=%u flags=%u ctx=%u priority=%d", request.op, request.flags, request.ctx_id,
	    request.priority);
	switch (request.op) {
	case GSGPU_CTX_OP_ALLOC_CTX:
		for (id = 1; id < MAX_CONTEXTS && node->contexts[id].is_live; id++)
			;
		if (id == MAX_CONTEXTS)
			abort();
		node->contexts[id] = (struct context){ .is_live = true };
		context->out.alloc.ctx_id = id;
		return 0;
	case GSGPU_CTX_OP_FREE_CTX:
		if (!find_context(node, request.ctx_id))
			return fail(EINVAL);
		node->contexts[request.ctx_id].is_live = false;
		return 0;
	case GSGPU_CTX_OP_QUERY_STATE:
		if (!find_context(node, request.ctx_id))
			return fail(EINVAL);
		context->out.state.flags = 0;
		context->out.state.hangs = kernel.hangs;
		context->out.state.reset_status = kernel.reset_status;
		return 0;
	default:
		return fail(EINVAL);
	}
}

static int answer_submit(struct node *node, union drm_gsgpu_cs *cs)
{
	const uint64_t *chunks = (void *)(uintptr_t)cs->in.chunks;
	struct context *context = find_context(node, cs->in.ctx_id);
	uint32_t id = cs->in.ctx_id, type = 0, ring = 0;
	bool is_refused = !context;

	say(" CS ctx=%u list=%u chunks=%u pad=%u", id, cs->in.bo_list_handle, cs->in.num_chunks,
	    cs->in._pad);
	for (uint32_t i = 0; i < cs->in.num_chunks; i++) {
		const struct drm_gsgpu_cs_chunk *chunk = (void *)(uintptr_t)chunks[i];
		const uint32_t *words = (void *)(uintptr_t)chunk->chunk_data;
		const struct drm_gsgpu_cs_chunk_ib *ib = (const void *)words;

		say("\n    chunk %u length=%u:", chunk->chunk_id, chunk->length_dw);
		for (uint32_t word = 0; word < chunk->length_dw; word++)
			say(" %x", words[word]);
		if (chunk->chunk_id == GSGPU_CHUNK_ID_IB) {
			type = ib->ip_type;
			ring = ib->ring;
			is_refused |= ib->ip_instance || type >= GSGPU_HW_IP_NUM || ring >= RINGS;
		}
	}
	if (is_refused)
		return fail(EINVAL);
	memset(cs, 0, sizeof(*cs));
	cs->out.handle = FIRST_SEQUENCE + ((uint64_t)id << 24 | type << 20 | ring << 16) +
			 ++context->submit_counts[type][ring];
	return 0;
}

static int answer_wait(union drm_gsgpu_wait_cs *wait)
{
	say(" WAIT_CS handle=%#" PRIx64 " timeout=%" PRIu64 " type=%u instance=%u ring=%u ctx=%u",
	    (uint64_t)wait->in.handle, (uint64_t)wait->in.timeout, wait->in.ip_type,
	    wait->in.ip_instance, wait->in.ring, wait->in.ctx_id);
	memset(wait, 0, sizeof(*wait));
	wait->out.status = kernel.fence_status;
	return 0;
}

static int answer_wait_fences(union drm_gsgpu_wait_fences *wait)
{
	const struct drm_gsgpu_fence *fences = (void *)(uintptr_t)wait->in.fences;

	say(" WAIT_FENCES count=%u all=%u timeout=%" PRIu64, wait->in.fence_count, wait->in.wait_all,
	    (uint64_t)wait->in.timeout_ns);
	for (uint32_t i = 0; i < wait->in.fence_count; i++)
		say(" %u:%u:%u:%u:%#" PRIx64, fences[i].ctx_id, fences[i].ip_type,
		    fences[i].ip_instance, fences[i].ring, (uint64_t)fences[i].seq_no);
	memset(wait, 0, sizeof(*wait));
	wait->out.status = kernel.fence_status;
	wait->out.first_signaled = kernel.first_fence;
	return 0;
}

static int answer(int fd, unsigned long request, void *argument)
{
	struct node *node = find_node(fd);

	if (!node)
		return fail(fcntl(fd, F_GETFD) == -1 ? EBADF : ENOTTY);
	if (kernel.fail_after > 0)
		kernel.fail_after--;
	else if (kernel.fail_count > 0) {
		kernel.fail_count--;
		return fail(kernel.fail_errno);
	}
	switch (request) {
	case DRM_IOCTL_VERSION:
		return answer_version(argument);
	case DRM_IOCTL_GET_CLIENT: {
		struct drm_client *client = argument;

		say(" GET_CLIENT idx=%d auth=%d pid=%lu uid=%lu magic=%lu iocs=%lu", client->idx,
		    client->auth, client->pid, client->uid, client->magic, client->iocs);
		client->auth = node->is_authenticated;
		return 0;
	}
	case DRM_IOCTL_GSGPU_INFO:
		return answer_info(argument);
	case DRM_IOCTL_GEM_CLOSE:
		return answer_close(node, argument);
	case DRM_IOCTL_GEM_FLINK:
		return answer_flink(node, argument);
	case DRM_IOCTL_GEM_OPEN:
		return answer_open(node, argument);
	case DRM_IOCTL_PRIME_HANDLE_TO_FD:
		return answer_prime_export(node, argument);
	case DRM_IOCTL_PRIME_FD_TO_HANDLE:
		return answer_prime_import(node, argument);
	case DRM_IOCTL_GSGPU_GEM_CREATE:
		return answer_create(node, argument);
	case DRM_IOCTL_GSGPU_GEM_USERPTR:
		return answer_user_memory(node, argument);
	case DRM_IOCTL_GSGPU_GEM_METADATA:
		return answer_metadata(node, argument);
	case DRM_IOCTL_GSGPU_GEM_OP:
		return answer_op(node, argument);
	case DRM_IOCTL_GSGPU_GEM_MMAP:
		return answer_mmap(node, argument);
	case DRM_IOCTL_GSGPU_GEM_WAIT_IDLE:
		return answer_wait_idle(node, argument);
	/* libdrm asks for both directions, the header for one. */
	case DRM_IOWR(DRM_COMMAND_BASE + DRM_GSGPU_GEM_VA, struct drm_gsgpu_gem_va):
		return answer_va(node, argument);
	case DRM_IOCTL_GSGPU_BO_LIST:
		return answer_list(argument);
	case DRM_IOCTL_GSGPU_CTX:
		return answer_context(node, argument);
	case DRM_IOCTL_GSGPU_CS:
		return answer_submit(node, argument);
	case DRM_IOCTL_GSGPU_WAIT_CS:
		return answer_wait(argument);
	case DRM_IOCTL_GSGPU_WAIT_FENCES:
		return answer_wait_fences(argument);
	default:
		say(" unknown");
		return fail(EINVAL);
	}
}

static void delay(unsigned long request)
{
	if (request == kernel.slow_request)
		usleep(1000);
}

static void wait_up_to(sem_t *semaphore, time_t seconds)
{
	struct timespec end;

	if (REAL(clock_gettime)(CLOCK_MONOTONIC, &end))
		abort();
	end.tv_sec += seconds;
	sem_clockwait(semaphore, CLOCK_MONOTONIC, &end);
}

/* Holds a call until the scenario resumes it or a time limit ends. */
static void wait_for_resumption(void)
{
	kernel.paused_request = 0;
	kernel.is_dup_awaited = true;
	sem_post(&kernel.pause);
	wait_up_to(&kernel.limit_start, 5);
	wait_up_to(&kernel.resumption, 1);
}

int ioctl(int fd, unsigned long request, ...)
{
	va_list arguments;
	void *argument;
	int result;

	va_start(arguments, request);
	argument = va_arg(arguments, void *);
	va_end(arguments);
	delay(request);
	pthread_mutex_lock(&kernel_mutex);
	say("  ioctl(%d, %#lx)", number(fd), request);
	result = answer(fd, request, argument);
	int saved = errno;
	kernel.refusal_count += result != 0;
	pthread_mutex_unlock(&kernel_mutex);
	delay(request);
	if (request == kernel.paused_request)
		wait_for_resumption();
	if (result)
		say(" = %d errno %d\n", result, saved);
	else
		say(" = 0\n");
	errno = saved;
	return result;
}
