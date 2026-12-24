#include <malloc.h>
#include <pthread.h>
#include <semaphore.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include "gsgpu.h"
#include "gsgpu_drm.h"
#include "gsgpu_internal.h"
#include "libdrm_fake_kernel.h"
#include "libdrm_scenarios.h"

#define ID_TABLE "gsgpu.ids"

int report(const char *function, int result)
{
	int error = errno;

	printf("%s = %d", function, result);
	if (result < 0)
		printf(" errno %d", error);
	printf("\n");
	return result;
}

void dump(const char *name, const void *data, size_t size)
{
	const unsigned char *bytes = data;

	printf("%s:", name);
	for (size_t i = 0; i < size; i++)
		printf("%s%02x", i % 4 ? "" : " ", bytes[i]);
	printf("\n");
}

void require(bool condition)
{
	if (!condition)
		abort();
}

gsgpu_device_handle initialize(int fd)
{
	uint32_t major = 0xaaaaaaaa, minor = 0xbbbbbbbb;
	gsgpu_device_handle device = (gsgpu_device_handle)1;

	CALL(gsgpu_device_initialize, fd, &major, &minor, &device);
	printf("version %#x.%#x, %s\n", major, minor, device ? "device" : "no device");
	return device;
}

gsgpu_device_handle open_card(void)
{
	return initialize(open_node(CARD, true));
}

void interrupt_each_ioctl(void (*use)(gsgpu_device_handle), gsgpu_device_handle device)
{
	static const int errors[] = { EINTR, EAGAIN };

	for (size_t i = 0; i < COUNT(errors); i++) {
		int success_count = 0;

		do {
			fail_ioctl(success_count++, 2, errors[i]);
			use(device);
		} while (!kernel.fail_count);
	}
}

/* Reports the memory that repeated calls leave allocated after a first call. */
void report_leftover_memory(void (*use)(void *), void *argument)
{
	use(argument);
	size_t used = mallinfo2().uordblks;
	for (int i = 0; i < 10; i++)
		use(argument);
	printf("%zd bytes left\n", (ssize_t)(mallinfo2().uordblks - used));
}

pthread_t start_paused_call(unsigned long request, void *(*call)(void *), void *argument)
{
	pthread_t thread;

	require(!sem_init(&kernel.pause, 0, 0) && !sem_init(&kernel.limit_start, 0, 0) &&
		!sem_init(&kernel.resumption, 0, 0));
	kernel.paused_request = request;
	kernel.is_quiet = true;
	require(!pthread_create(&thread, NULL, call, argument));
	require(!sem_wait(&kernel.pause));
	return thread;
}

/* Starts the short limit after which a paused call goes on by itself. */
void start_resumption_limit(void)
{
	require(!sem_post(&kernel.limit_start));
}

/* Resumes a paused call and reports whether it was still paused. */
bool finish_paused_call(pthread_t thread)
{
	int unused;

	require(!sem_post(&kernel.resumption) && !sem_post(&kernel.limit_start));
	require(!pthread_join(thread, NULL));
	require(!sem_getvalue(&kernel.resumption, &unused));
	require(!sem_destroy(&kernel.pause) && !sem_destroy(&kernel.limit_start) &&
		!sem_destroy(&kernel.resumption));
	return !unused;
}

static void write_table(const char *text, size_t size)
{
	FILE *file = fopen(ID_TABLE, "w");

	require(file && fwrite(text, 1, size, file) == size && !fclose(file));
}

static void print_name(gsgpu_device_handle device)
{
	const char *name = gsgpu_get_marketing_name(device);

	if (name)
		printf("gsgpu_get_marketing_name = \"%s\"\n", name);
	else
		printf("no marketing name\n");
}

static void open_and_close(void)
{
	gsgpu_device_handle device = open_card();

	print_name(device);
	CALL(gsgpu_device_deinitialize, device);
	device = open_card();
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, NULL);
}

static void open_render_node(void)
{
	kernel.has_version_strings = true;
	CALL(gsgpu_device_deinitialize, initialize(open_node(RENDER, false)));
}

static void open_two_devices(void)
{
	gsgpu_device_handle first = open_card();
	gsgpu_device_handle second = initialize(open_node(OTHER_CARD, true));

	require(first != second);
	CALL(gsgpu_device_deinitialize, first);
	CALL(gsgpu_device_deinitialize, second);
}

static void open_names_with_one_hash(void)
{
	gsgpu_device_handle first = initialize(open_node(12, true));
	gsgpu_device_handle second = initialize(open_node(21, true));

	require(first != second);
	CALL(gsgpu_device_deinitialize, first);
	CALL(gsgpu_device_deinitialize, second);
}

static void open_partial_nodes(void)
{
	gsgpu_device_handle named = open_card();
	gsgpu_device_handle without_card = initialize(open_node(RENDER + 5, true));
	gsgpu_device_handle without_sysfs = initialize(open_node(7, true));
	gsgpu_device_handle without_device_node = initialize(open_node(70, true));

	require(named != without_card && without_card == without_sysfs);
	require(without_device_node != named && without_device_node != without_card);
	CALL(gsgpu_device_deinitialize, without_card);
	CALL(gsgpu_device_deinitialize, named);
	CALL(gsgpu_device_deinitialize, without_device_node);
	CALL(gsgpu_device_deinitialize, without_sysfs);
}

static void share_an_authenticated_device(void)
{
	gsgpu_device_handle card = open_card();
	gsgpu_device_handle render = initialize(open_node(RENDER, false));

	require(card == render);
	CALL(gsgpu_device_deinitialize, card);
	CALL(gsgpu_device_deinitialize, render);
}

static void share_a_device(void)
{
	gsgpu_device_handle render = initialize(open_node(RENDER, false));
	gsgpu_device_handle card = open_card();
	gsgpu_device_handle legacy = initialize(open_node(CARD, false));

	require(render == card && render == legacy);
	CALL(gsgpu_device_deinitialize, card);
	CALL(gsgpu_device_deinitialize, legacy);
	CALL(gsgpu_device_deinitialize, render);
	CALL(gsgpu_device_deinitialize, open_card());
}

static void authenticate_twice(void)
{
	gsgpu_device_handle device = initialize(open_node(RENDER, false));

	open_card();
	open_card();
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void share_devices_without_a_name(void)
{
	gsgpu_device_handle first = initialize(open_node(7, true));
	gsgpu_device_handle second = initialize(open_node(8, true));

	require(first == second);
	CALL(gsgpu_device_deinitialize, first);
	CALL(gsgpu_device_deinitialize, second);
}

static void open_bad_descriptors(void)
{
	initialize(-1);
	initialize(open_other());
}

static void open_with_failures(void)
{
	static const int steps[] = { 0, 3, 4 };
	int fd = open_node(CARD, true);

	for (size_t i = 0; i < COUNT(steps); i++) {
		fail_ioctl(steps[i], 1, EACCES);
		initialize(fd);
	}
	kernel.accel_working = 0;
	fail_ioctl(0, 0, 0);
	initialize(fd);
}

static void fail_the_second_authentication(void)
{
	gsgpu_device_handle device = open_card();

	fail_ioctl(1, 1, EPERM);
	open_card();
	CALL(gsgpu_device_deinitialize, device);
}

static void retry_interrupted_calls(void)
{
	fail_ioctl(0, 3, EINTR);
	gsgpu_device_handle device = open_card();
	uint32_t value = 0;

	fail_ioctl(0, 2, EAGAIN);
	CALL(gsgpu_query_info, device, GSGPU_INFO_ACCEL_WORKING, sizeof(value), &value);
	CALL(gsgpu_device_deinitialize, device);
}

static void refuse_the_version(void)
{
	fail_ioctl(1, 1, EACCES);
	open_card();
}

static void refuse_the_version_strings(void)
{
	setenv("LIBGL_DEBUG", "verbose", 1);
	fail_ioctl(2, 1, EACCES);
	open_card();
}

static void reject_other_versions(void)
{
	int fd = open_node(CARD, true);

	kernel.version_major = 2;
	initialize(fd);
	kernel.version_major = -1;
	initialize(fd);
	kernel.version_major = 0;
	kernel.version_minor = -2;
	CALL(gsgpu_device_deinitialize, initialize(fd));
}

static void fail_to_duplicate(void)
{
	kernel.is_dup_failing = true;
	open_card();
}

static void fail_to_duplicate_an_authenticated_card(void)
{
	gsgpu_device_handle device = initialize(open_node(RENDER, false));

	kernel.is_dup_failing = true;
	require(open_card() == device);
	CALL(gsgpu_device_deinitialize, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void allow_descriptors(int count)
{
	struct rlimit limit;

	require(!getrlimit(RLIMIT_NOFILE, &limit));
	limit.rlim_cur = count;
	require(!setrlimit(RLIMIT_NOFILE, &limit));
}

static void open_without_a_free_descriptor(void)
{
	gsgpu_device_handle device = open_card();
	int fd = open_node(CARD, true);

	allow_descriptors(fd + 1);
	require(!initialize(fd));
	CALL(gsgpu_device_deinitialize, device);
}

static void open_with_one_free_descriptor(void)
{
	int fd = open_node(CARD, true);

	allow_descriptors(fd + 2);
	gsgpu_device_handle first = initialize(fd);
	allow_descriptors(fd + 100);
	printf("again\n");
	gsgpu_device_handle second = initialize(fd);
	printf("same %d\n", first == second);
	CALL(gsgpu_device_deinitialize, first);
	CALL(gsgpu_device_deinitialize, second);
}

static void read_id_tables(void)
{
	static const char *const tables[] = {
		"",
		"# comment\n\n1.0.0",
		"1.0.0\n7A25,\t1,\tplain\n",
		"1.0.0\n# comment\n\n7A26,\t1,\tother\n7A25,\t2,\tother\n7a25,1,no newline",
		"7A25,\t1,\tversion line\n",
		"1.0.0\n7A25,\t1,\t \t\n",
		"1.0.0\n7A25,\t1\n",
		"1.0.0\n\n7A25\n",
		"1.0.0\n7A26\n,\n",
		"1.0.0\n7A25 ,\t1,\tblank after the id\n",
		"1.0.0\n7A25,\t1 ,\tblank after the revision\n",
		"1.0.0\n,,0x7A25,,+1,,\t name, rest\n",
		"1.0.0\n100007A25,1,wrapped\n",
		"1.0.0\n-FFFF85DB,1,negative\n",
		"1.0.0\nFFFFFFFFFFFFFFFFFFFF,1,overflow\n7A25,1,after\n",
		"1.0.0\n  7A25,1,CRLF\r\n",
		"1.0.0\n \n7A25,1,after a blank\n",
		"1.0.0\n7A25,1,\xff\xc3\n",
	};
	static const char with_nul[] = "1.0.0\n7A26\0,1,x\n7A25,1,a\0b\n";

	setenv("LIBGL_DEBUG", "a verbose b", 1);
	for (size_t i = 0; i < COUNT(tables); i++) {
		printf("table %zu\n", i);
		write_table(tables[i], strlen(tables[i]));
		gsgpu_device_handle device = open_card();
		print_name(device);
		CALL(gsgpu_device_deinitialize, device);
	}
	printf("table with NUL\n");
	write_table(with_nul, sizeof(with_nul) - 1);
	gsgpu_device_handle device = open_card();
	print_name(device);
	CALL(gsgpu_device_deinitialize, device);
}

static void read_no_id_table(void)
{
	setenv("LIBGL_DEBUG", "quiet", 1);
	unlink(ID_TABLE);
	gsgpu_device_handle device = open_card();
	print_name(device);
	CALL(gsgpu_device_deinitialize, device);

	mkdir(ID_TABLE, 0755);
	device = open_card();
	print_name(device);
	CALL(gsgpu_device_deinitialize, device);
	rmdir(ID_TABLE);
}

static void query_values(void)
{
	gsgpu_device_handle device = open_card();
	uint32_t words[4] = {}, version = 7, feature = 8, count = 9;
	int32_t crtc = 10;
	struct drm_gsgpu_info_hw_ip ip = {};

	for (int is_failing = 0; is_failing < 2; is_failing++) {
		fail_ioctl(0, is_failing ? 99 : 0, ENODEV);
		CALL(gsgpu_query_info, device, 0x1234, sizeof(words) - 1, words);
		DUMP(words);
		CALL(gsgpu_query_crtc_from_id, device, 0x80000001, &crtc);
		DUMP(crtc);
		CALL(gsgpu_read_mm_registers, device, 0x2004, 3, 0xffffffff, 5, words);
		DUMP(words);
		CALL(gsgpu_query_hw_ip_count, device, GSGPU_HW_IP_DMA, &count);
		DUMP(count);
		CALL(gsgpu_query_hw_ip_info, device, GSGPU_HW_IP_GFX, 2, &ip);
		DUMP(ip);
		CALL(gsgpu_query_firmware_version, device, 3, 4, 5, &version, &feature);
		DUMP(version);
		DUMP(feature);
		CALL(gsgpu_query_sensor_info, device, 6, sizeof(words), words);
		DUMP(words);
	}
	fail_ioctl(0, 0, 0);
	CALL(gsgpu_query_info, device, 1, 4, NULL);
	CALL(gsgpu_read_mm_registers, device, 1, 0x40000001, 0, 0, words);
	CALL(gsgpu_device_deinitialize, device);
}

static void query_heaps(void)
{
	static const struct {
		uint32_t heap, flags;
	} heaps[] = {
		{ GSGPU_GEM_DOMAIN_VRAM, 0 },
		{ GSGPU_GEM_DOMAIN_VRAM, GSGPU_GEM_CREATE_CPU_ACCESS_REQUIRED | 0x80000000 },
		{ GSGPU_GEM_DOMAIN_VRAM, ~GSGPU_GEM_CREATE_CPU_ACCESS_REQUIRED },
		{ GSGPU_GEM_DOMAIN_GTT, GSGPU_GEM_CREATE_CPU_ACCESS_REQUIRED },
		{ GSGPU_GEM_DOMAIN_CPU, 0 },
		{ GSGPU_GEM_DOMAIN_VRAM | GSGPU_GEM_DOMAIN_GTT, 0 },
		{ 0, 0 },
	};
	gsgpu_device_handle device = open_card();

	for (size_t i = 0; i < COUNT(heaps); i++)
		for (int step = 0; step < 3; step++) {
			struct gsgpu_heap_info info;

			memset(&info, 0xcc, sizeof(info));
			fail_ioctl(step, step < 2, ENODEV);
			CALL(gsgpu_query_heap_info, device, heaps[i].heap, heaps[i].flags, &info);
			DUMP(info);
		}
	CALL(gsgpu_device_deinitialize, device);
}

static void query_device_facts(void)
{
	gsgpu_device_handle device = open_card();
	struct gsgpu_gpu_info info;
	struct gsgpu_gds_resource_info gds;

	memset(&info, 0xcc, sizeof(info));
	memset(&gds, 0xcc, sizeof(gds));
	CALL(gsgpu_query_gpu_info, device, &info);
	DUMP(info);
	CALL(gsgpu_query_gpu_info, NULL, &info);
	CALL(gsgpu_query_gpu_info, device, NULL);
	printf("info inside the handle %d\n", !memcmp(&device->info, &info, sizeof(info)));

	CALL(gsgpu_query_gds_info, device, NULL);
	fail_ioctl(0, 1, ENODEV);
	CALL(gsgpu_query_gds_info, device, &gds);
	DUMP(gds);
	CALL(gsgpu_query_gds_info, device, &gds);
	DUMP(gds);
	CALL(gsgpu_device_deinitialize, device);
}

static const struct scenario scenarios[] = {
	SCENARIO(open_and_close),
	SCENARIO(open_render_node),
	SCENARIO(open_two_devices),
	SCENARIO(open_names_with_one_hash),
	SCENARIO(open_partial_nodes),
	SCENARIO(share_an_authenticated_device),
	SCENARIO(share_a_device),
	SCENARIO(authenticate_twice),
	SCENARIO(share_devices_without_a_name),
	SCENARIO(open_bad_descriptors),
	SCENARIO(open_with_failures),
	SCENARIO(fail_the_second_authentication),
	SCENARIO(retry_interrupted_calls),
	SCENARIO(refuse_the_version),
	SCENARIO(refuse_the_version_strings),
	SCENARIO(reject_other_versions),
	SCENARIO(fail_to_duplicate),
	SCENARIO(fail_to_duplicate_an_authenticated_card),
	SCENARIO(open_without_a_free_descriptor),
	SCENARIO(open_with_one_free_descriptor),
	SCENARIO(read_id_tables),
	SCENARIO(read_no_id_table),
	SCENARIO(query_values),
	SCENARIO(query_heaps),
	SCENARIO(query_device_facts),
};

static void reset_kernel(void)
{
	unsigned char *bytes = (unsigned char *)&kernel.device;

	kernel.version_major = 1;
	kernel.version_minor = 5;
	kernel.accel_working = 1;
	kernel.failing_whence = -1;
	for (size_t i = 0; i < sizeof(kernel.device); i++)
		bytes[i] = (unsigned char)(i * 11 + 5);
	kernel.device.device_id = 0x7a25;
	kernel.device.pci_rev = 1;
	kernel.device.virtual_address_offset = LOW_START;
	kernel.device.virtual_address_max = LOW_END;
	kernel.device.virtual_address_alignment = PAGE;
	kernel.device.high_va_offset = 0;
	kernel.device.high_va_max = 0;
}

static bool run_all(const struct scenario *scenarios, size_t count)
{
	static const char table[] = "# ids\n\n1.0.0\n7A25,\t1,\tLG110 test\n";

	for (size_t i = 0; i < count; i++) {
		int status;

		printf("== %s\n", scenarios[i].name);
		write_table(table, sizeof(table) - 1);
		pid_t child = fork();
		if (child < 0)
			return false;
		if (!child) {
			reset_kernel();
			alarm(60);
			scenarios[i].run();
			exit(0);
		}
		if (waitpid(child, &status, 0) != child)
			return false;
		if (WIFSIGNALED(status))
			printf("signal %d\n", WTERMSIG(status));
		else
			printf("exit %d\n", WEXITSTATUS(status));
	}
	return true;
}

int main(void)
{
	setvbuf(stdout, NULL, _IONBF, 0);
	start_fake_kernel();
	if (dup2(STDOUT_FILENO, STDERR_FILENO) < 0)
		return 1;
	return !run_all(scenarios, COUNT(scenarios)) ||
	       !run_all(buffer_scenarios, buffer_scenario_count) ||
	       !run_all(va_scenarios, va_scenario_count) ||
	       !run_all(cs_scenarios, cs_scenario_count);
}
