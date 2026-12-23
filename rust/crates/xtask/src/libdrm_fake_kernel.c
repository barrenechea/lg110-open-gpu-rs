#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

#include "drm.h"
#include "libdrm_fake_kernel.h"

#define DRM_MAJOR 226
#define CARD_MINORS 64
#define RENDER_MINOR 128
#define MAX_NODES 64
#define FIRST_DESCRIPTOR 100
#define SYSFS "/sys/dev/char/"
#define REAL(name) ((__typeof__(&name))dlsym(RTLD_NEXT, #name))

struct node {
	dev_t device;
	ino_t inode;
	unsigned minor;
	bool is_authenticated;
};

struct fake_kernel kernel;

static struct node nodes[MAX_NODES];
static int node_count;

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

	if (fd < 0 || node_count == MAX_NODES || REAL(fstat)(fd, &status))
		abort();
	nodes[node_count++] = (struct node){ status.st_dev, status.st_ino, minor, is_authenticated };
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

static const struct node *find_node(int fd)
{
	struct stat status;
	int saved = errno;
	const struct node *found = NULL;

	if (!REAL(fstat)(fd, &status))
		for (int i = 0; i < node_count; i++)
			if (nodes[i].device == status.st_dev && nodes[i].inode == status.st_ino)
				found = &nodes[i];
	errno = saved;
	return found;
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
	if (!strncmp(path, SYSFS, strlen(SYSFS)) || !strncmp(path, "/dev/dri/", 9)) {
		errno = ENOENT;
		return -1;
	}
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

	printf("  dup(%d) = %d\n", number(fd), number(result));
	return result;
}

int close(int fd)
{
	if (find_node(fd))
		printf("  close(%d)\n", number(fd));
	return REAL(close)(fd);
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

	printf(" INFO query=%#x size=%u request=%x,%x,%x,%x", info->query, info->return_size,
	       words[0], words[1], words[2], words[3]);
	if (!result) {
		errno = EFAULT;
		return -1;
	}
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
	printf(" VERSION name=%zu%s date=%zu%s desc=%zu%s", (size_t)version->name_len,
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

static int answer(int fd, unsigned long request, void *argument)
{
	const struct node *node = find_node(fd);

	if (!node) {
		errno = fcntl(fd, F_GETFD) == -1 ? EBADF : ENOTTY;
		return -1;
	}
	if (kernel.fail_after > 0)
		kernel.fail_after--;
	else if (kernel.fail_count > 0) {
		kernel.fail_count--;
		errno = kernel.fail_errno;
		return -1;
	}
	switch (request) {
	case DRM_IOCTL_VERSION:
		return answer_version(argument);
	case DRM_IOCTL_GET_CLIENT: {
		struct drm_client *client = argument;

		printf(" GET_CLIENT idx=%d auth=%d pid=%lu uid=%lu magic=%lu iocs=%lu", client->idx,
		       client->auth, client->pid, client->uid, client->magic, client->iocs);
		client->auth = node->is_authenticated;
		return 0;
	}
	case DRM_IOCTL_GSGPU_INFO:
		return answer_info(argument);
	default:
		printf(" unknown");
		errno = EINVAL;
		return -1;
	}
}

int ioctl(int fd, unsigned long request, ...)
{
	va_list arguments;
	void *argument;
	int result;

	va_start(arguments, request);
	argument = va_arg(arguments, void *);
	va_end(arguments);
	printf("  ioctl(%d, %#lx)", number(fd), request);
	result = answer(fd, request, argument);
	int saved = errno;
	if (result)
		printf(" = %d errno %d\n", result, saved);
	else
		printf(" = 0\n");
	errno = saved;
	return result;
}
