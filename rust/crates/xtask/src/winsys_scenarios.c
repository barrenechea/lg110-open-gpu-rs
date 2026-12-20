#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <unistd.h>

#include "lg1xx_winsys.h"
#include "winsys_fake_kernel.h"

#define HIGH_RESERVE_VA (VA_MAX_ANSWER - 0x8000000ull)
#define HIGH_RESERVE_SIZE 0x30000ull

static void
observe_fd_is_dup(int passed_fd, int ws_fd)
{
   struct stat passed;
   struct stat own;
   int is_dup = ws_fd != passed_fd && fstat(passed_fd, &passed) == 0 &&
                fstat(ws_fd, &own) == 0 && passed.st_dev == own.st_dev &&
                passed.st_ino == own.st_ino &&
                lseek(passed_fd, 1, SEEK_SET) == 1 &&
                lseek(ws_fd, 0, SEEK_CUR) == 1;

   if (lseek(passed_fd, 0, SEEK_SET) != 0)
      exit(2);
   fake_kernel_observe("ws_fd_dup", (unsigned long long)is_dup);
}

static int passed_fd = -1;

static struct lg1xx_winsys *
create_or_exit(void)
{
   struct lg1xx_winsys *ws;
   int ws_fd;
   int flags;

   passed_fd = fake_kernel_open();
   ws = lg1xx_winsys_create(passed_fd);
   if (!ws) {
      fprintf(stderr, "create returned NULL\n");
      exit(2);
   }
   ws_fd = lg1xx_winsys_fd(ws);
   observe_fd_is_dup(passed_fd, ws_fd);
   fake_kernel_observe("ws_get_fd_same",
                       (unsigned long long)(lg1xx_winsys_get_fd(ws) == ws_fd));
   flags = fcntl(ws_fd, F_GETFD);
   fake_kernel_observe("ws_fd_cloexec",
                       (unsigned long long)(flags >= 0 && (flags & FD_CLOEXEC)));
   return ws;
}

static void
destroy_and_observe(struct lg1xx_winsys *ws)
{
   int fd = lg1xx_winsys_fd(ws);

   lg1xx_winsys_destroy(ws);
   fake_kernel_observe("ws_fd_closed",
                       (unsigned long long)(fcntl(fd, F_GETFD) == -1));
   fake_kernel_observe("ws_passed_fd_open",
                       (unsigned long long)(fcntl(passed_fd, F_GETFD) != -1));
}

static void
observe_device_info(struct lg1xx_winsys *ws)
{
   const struct lg1xx_device_info *info = lg1xx_winsys_get_device_info(ws);

#define DEVICE_INFO_FIELD(field)                                              \
   fake_kernel_observe("info_" #field, info->field);
#include "winsys_device_info_fields.h"
#undef DEVICE_INFO_FIELD
}

static void
scenario_create_destroy(void)
{
   struct lg1xx_winsys *ws = create_or_exit();

   observe_device_info(ws);
   destroy_and_observe(ws);
}

static void
scenario_create_bad_fd(void)
{
   fake_kernel_observe("create_bad_fd_null",
                       (unsigned long long)(lg1xx_winsys_create(-1) == NULL));
}

static void
observe_create_failure(struct lg1xx_winsys *ws)
{
   int caller_open = fcntl(passed_fd, F_GETFD) != -1;

   fake_kernel_observe("create_null", (unsigned long long)(ws == NULL));
   fake_kernel_observe("caller_open", (unsigned long long)caller_open);
}

static void
scenario_create_dup_fail(void)
{
   struct rlimit saved;
   struct rlimit limited;
   struct lg1xx_winsys *ws;

   passed_fd = fake_kernel_open();
   if (fcntl(STDIN_FILENO, F_GETFD) == -1) {
      perror("check fd 0");
      exit(2);
   }
   if (getrlimit(RLIMIT_NOFILE, &saved) != 0) {
      perror("get RLIMIT_NOFILE");
      exit(2);
   }
   limited = saved;
   limited.rlim_cur = 1;
   if (setrlimit(RLIMIT_NOFILE, &limited) != 0) {
      perror("lower RLIMIT_NOFILE");
      exit(2);
   }
   ws = lg1xx_winsys_create(passed_fd);
   if (setrlimit(RLIMIT_NOFILE, &saved) != 0) {
      perror("restore RLIMIT_NOFILE");
      exit(2);
   }
   observe_create_failure(ws);
}

static void
scenario_create_bad_align(void)
{
   fake_kernel_set_info(INFO_BAD_ALIGN);
   passed_fd = fake_kernel_open();
   struct lg1xx_winsys *ws = lg1xx_winsys_create(passed_fd);
   int fd = fake_kernel_info_fd();
   int closed = fd >= 0 && fd != passed_fd && fcntl(fd, F_GETFD) == -1 &&
                errno == EBADF;

   observe_create_failure(ws);
   fake_kernel_observe("private_closed", closed);
}

static void
scenario_info_accel_zero(void)
{
   fake_kernel_set_info(INFO_ACCEL_ZERO);
   scenario_create_destroy();
}

static void
scenario_info_positive_dev(void)
{
   fake_kernel_set_info(INFO_POSITIVE_DEV);
   scenario_create_destroy();
}

static void
scenario_info_zero_fields(void)
{
   fake_kernel_set_info(INFO_ZERO_FIELDS);
   scenario_create_destroy();
}

static void
scenario_vmid(void)
{
   struct lg1xx_winsys *ws = create_or_exit();

   fake_kernel_observe("vmid_0_reserve",
                       (unsigned long long)lg1xx_winsys_reserve_vmid(ws));
   fake_kernel_observe("vmid_1_reserve",
                       (unsigned long long)lg1xx_winsys_reserve_vmid(ws));
   lg1xx_winsys_unreserve_vmid(ws);
   lg1xx_winsys_unreserve_vmid(ws);
   destroy_and_observe(ws);
}

static void
scenario_vmid_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();

   fake_kernel_observe("vmid_0_reserve",
                       (unsigned long long)lg1xx_winsys_reserve_vmid(ws));
   destroy_and_observe(ws);
}

static void
observe_va_alloc(struct lg1xx_winsys *ws, unsigned index, uint64_t size)
{
   char name[64];

   snprintf(name, sizeof(name), "va_%u_alloc_%llx", index,
            (unsigned long long)size);
   fake_kernel_observe(name, lg1xx_winsys_va_alloc(ws, size));
}

static void
observe_va_reserve(struct lg1xx_winsys *ws, unsigned index, uint64_t va,
                   uint64_t size)
{
   char name[64];

   snprintf(name, sizeof(name), "va_%u_reserve_%llx", index,
            (unsigned long long)size);
   fake_kernel_observe(name, lg1xx_winsys_va_reserve(ws, va, size));
}

static void
scenario_info_zero_vgprs(void)
{
   fake_kernel_set_info(INFO_ZERO_VGPRS);
   scenario_create_destroy();
}

static void
scenario_info_equal_max(void)
{
   struct lg1xx_winsys *ws;

   fake_kernel_set_info(INFO_EQUAL_MAX);
   ws = create_or_exit();
   observe_device_info(ws);
   fake_kernel_observe("high_ceiling_matches",
                       lg1xx_winsys_get_device_info(ws)->high_va_max ==
                          VAMGR_HIGH_END(HIGH_VA_OFFSET_ANSWER));
   observe_va_reserve(ws, 0, VA_MAX_ANSWER, VA_ALIGNMENT_ANSWER);
   destroy_and_observe(ws);
}

static void
scenario_va(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   uint64_t end = HIGH_RESERVE_VA + HIGH_RESERVE_SIZE;
   uint64_t last_page = VA_MAX_ANSWER - VA_ALIGNMENT_ANSWER;
   uint64_t wide_size = (uint64_t)UINT32_MAX + 2;

   observe_va_alloc(ws, 0, 1);
   observe_va_alloc(ws, 1, 0x4000);
   observe_va_alloc(ws, 2, 0x100000);
   observe_va_alloc(ws, 3, 0xc0000000ull);
   observe_va_reserve(ws, 4, HIGH_RESERVE_VA, HIGH_RESERVE_SIZE);
   observe_va_reserve(ws, 5, HIGH_RESERVE_VA, HIGH_RESERVE_SIZE);
   observe_va_reserve(ws, 6, HIGH_RESERVE_VA + 0x41000, 0x4000);
   observe_va_reserve(ws, 7, VA_OFFSET_ANSWER, 0x4000);
   observe_va_alloc(ws, 8, 0x4000);
   observe_va_reserve(ws, 9, VA_MAX_ANSWER, 0x8000);
   observe_va_alloc(ws, 10, 0);
   observe_va_alloc(ws, 11, VA_MAX_ANSWER - HIGH_VA_OFFSET_ANSWER);
   observe_va_reserve(ws, 12, end - VA_ALIGNMENT_ANSWER, 0x4000);
   observe_va_reserve(ws, 13, end, 0x4000);
   observe_va_alloc(ws, 14, wide_size);
   observe_va_reserve(ws, 15, last_page, wide_size);
   observe_va_reserve(ws, 16, last_page, VA_ALIGNMENT_ANSWER);
   destroy_and_observe(ws);
}

static void
scenario_va_unclamped(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   uint64_t high_end = VAMGR_HIGH_END(HIGH_VA_OFFSET_FALLBACK);

   observe_va_reserve(ws, 0, high_end - 0x4000, 0x4000);
   observe_va_reserve(ws, 1, high_end, 0x4000);
   observe_va_alloc(ws, 2, 0x4000);
   destroy_and_observe(ws);
}

static void
scenario_null_guards(void)
{
   fake_kernel_observe("null_fd", (unsigned long long)lg1xx_winsys_fd(NULL));
   lg1xx_winsys_destroy(NULL);
   fake_kernel_observe("null_va_alloc", lg1xx_winsys_va_alloc(NULL, 0x4000));
   fake_kernel_observe("null_va_reserve",
                       lg1xx_winsys_va_reserve(NULL, HIGH_RESERVE_VA, 0x4000));
}

static const struct {
   const char *name;
   void (*run)(void);
} scenarios[] = {
   { "create_destroy", scenario_create_destroy },
   { "create_bad_fd", scenario_create_bad_fd },
   { "info_all_fail", scenario_create_destroy },
   { "info_accel_fail", scenario_create_destroy },
   { "info_dev_fail", scenario_create_destroy },
   { "info_hwip_fail", scenario_create_destroy },
   { "info_vram_fail", scenario_create_destroy },
   { "info_eintr", scenario_create_destroy },
   { "info_eagain", scenario_create_destroy },
   { "vmid", scenario_vmid },
   { "vmid_fail", scenario_vmid_fail },
   { "vmid_eintr", scenario_vmid_fail },
   { "unreserve_fail", scenario_vmid },
   { "va", scenario_va },
   { "va_unclamped", scenario_va_unclamped },
   { "null_guards", scenario_null_guards },
   { "create_dup_fail", scenario_create_dup_fail },
   { "create_bad_align", scenario_create_bad_align },
   { "info_accel_zero", scenario_info_accel_zero },
   { "info_positive_dev", scenario_info_positive_dev },
   { "info_zero_fields", scenario_info_zero_fields },
   { "info_equal_max", scenario_info_equal_max },
   { "info_zero_vgprs", scenario_info_zero_vgprs },
};

int
main(int argc, char **argv)
{
   if (argc != 2) {
      fprintf(stderr, "usage: %s <scenario>\n", argv[0]);
      return 2;
   }
   for (size_t i = 0; i < sizeof(scenarios) / sizeof(scenarios[0]); i++) {
      if (strcmp(argv[1], scenarios[i].name) == 0) {
         scenarios[i].run();
         return 0;
      }
   }
   fprintf(stderr, "unknown scenario %s\n", argv[1]);
   return 2;
}
