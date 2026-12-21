#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <unistd.h>

#include "drm-uapi/loonggpu_drm.h"
#include "lg1xx_winsys.h"
#include "winsys_fake_kernel.h"

#define HIGH_RESERVE_VA (VA_MAX_ANSWER - 0x8000000ull)
#define HIGH_RESERVE_SIZE 0x30000ull
#define WRAPPED_HANDLE 0xa4560723u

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
create_with_fd(int fd)
{
   struct lg1xx_winsys *ws = lg1xx_winsys_create(fd);

   if (!ws) {
      fprintf(stderr, "create returned NULL for fd %d\n", fd);
      exit(2);
   }
   return ws;
}

static struct lg1xx_winsys *
create_or_exit(void)
{
   struct lg1xx_winsys *ws;
   int ws_fd;
   int flags;

   passed_fd = fake_kernel_open();
   ws = create_with_fd(passed_fd);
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
#include <winsys_device_info_fields.h>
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

static struct lg1xx_bo *
create_bo_a(struct lg1xx_winsys *ws)
{
   return lg1xx_bo_create(ws, 0x100004000ull, 0, 0x100000002ull, 0x200000004ull);
}

static struct lg1xx_bo *
wrap_or_exit(struct lg1xx_winsys *ws, uint32_t handle)
{
   struct lg1xx_bo *bo = lg1xx_bo_from_handle(ws, handle);

   if (!bo) {
      fprintf(stderr, "failed to wrap handle %u\n", handle);
      exit(2);
   }
   return bo;
}

static void
scenario_bo_lifetime(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *a = create_bo_a(ws);
   struct lg1xx_bo *b = lg1xx_bo_create(ws, 0x40000, 0x100000000ull, 4, 8);
   struct lg1xx_bo *slot = NULL;

   if (!a || !b) {
      fprintf(stderr, "BO creation failed\n");
      exit(2);
   }
   uint32_t a_handle = lg1xx_bo_handle(a);
   uint32_t b_handle = lg1xx_bo_handle(b);
   fake_kernel_observe("a_handle", a_handle);
   fake_kernel_observe("a_size", lg1xx_bo_size(a));
   fake_kernel_observe("a_owner", lg1xx_bo_winsys(a) == ws);
   fake_kernel_observe("a_va", lg1xx_bo_va(a));
   fake_kernel_observe("b_handle", b_handle);
   if (a_handle != FIRST_BO_HANDLE || b_handle != FIRST_BO_HANDLE + 1) {
      fprintf(stderr, "unexpected BO handles %u and %u\n", a_handle, b_handle);
      exit(2);
   }

   lg1xx_bo_reference(&slot, a);
   if (slot != a) {
      fprintf(stderr, "slot did not retain A\n");
      exit(2);
   }
   lg1xx_bo_destroy(a);
   if (fake_kernel_close_count() != 0) {
      fprintf(stderr, "premature close before replacement\n");
      exit(2);
   }
   struct lg1xx_bo *retained = slot;
   lg1xx_bo_reference(&slot, slot);
   if (fake_kernel_close_count() != 0 || slot != retained) {
      fprintf(stderr, "self-assignment lost the last reference\n");
      exit(2);
   }
   fake_kernel_observe("retained_handle", lg1xx_bo_handle(slot));
   lg1xx_bo_reference(&slot, b);
   if (slot != b || fake_kernel_close_count() != 1 ||
       fake_kernel_last_close() != a_handle) {
      fprintf(stderr, "replacement must retain B and close A\n");
      exit(2);
   }
   lg1xx_bo_destroy(b);
   if (fake_kernel_close_count() != 1) {
      fprintf(stderr, "premature close before clearing slot\n");
      exit(2);
   }
   fake_kernel_observe("retained_b_handle", lg1xx_bo_handle(slot));
   lg1xx_bo_reference(&slot, NULL);
   fake_kernel_observe("slot_empty", slot == NULL);

   struct lg1xx_bo *wrapped = wrap_or_exit(ws, WRAPPED_HANDLE);
   fake_kernel_observe("wrapped_handle", lg1xx_bo_handle(wrapped));
   fake_kernel_observe("wrapped_size", lg1xx_bo_size(wrapped));
   fake_kernel_observe("wrapped_va", lg1xx_bo_va(wrapped));
   fake_kernel_observe("wrapped_owner", lg1xx_bo_winsys(wrapped) == ws);
   lg1xx_bo_destroy(wrapped);
   lg1xx_bo_destroy(wrap_or_exit(ws, 0));
   lg1xx_bo_destroy(NULL);
   destroy_and_observe(ws);
}

static void
scenario_bo_create_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = create_bo_a(ws);

   fake_kernel_observe("create_failed", bo == NULL);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
observe_rc(const char *name, int rc)
{
   fake_kernel_observe(name, (unsigned long long)rc);
}

static void
scenario_bo_metadata(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = wrap_or_exit(ws, WRAPPED_HANDLE);
   struct lg1xx_bo *zero = wrap_or_exit(ws, 0);
   uint32_t data[65];
   uint64_t tiling = 0xfeed;

   for (size_t i = 0; i < sizeof(data); i++)
      ((unsigned char *)data)[i] = (unsigned char)(1 + i % 255);
   observe_rc("set_simple", lg1xx_bo_set_metadata(bo, 0x100000011ull));
   observe_rc("set_empty",
              lg1xx_bo_set_metadata_full(bo, 0, 0x200000022ull, 0, data));
   observe_rc("set_empty_null", lg1xx_bo_set_metadata_full(
      bo, 0xa000000aaull, 0x300000033ull, 0, NULL));
   observe_rc("set_partial", lg1xx_bo_set_metadata_full(
      bo, 0x400000044ull, 0x500000055ull, 7, data));
   observe_rc("set_full", lg1xx_bo_set_metadata_full(
      bo, 0x600000066ull, 0x700000077ull, 256, data));
   observe_rc("set_large", lg1xx_bo_set_metadata_full(
      bo, 0x800000088ull, 0x900000099ull, 257, data));
   observe_rc("set_null", lg1xx_bo_set_metadata_full(NULL, 0, 1, 7, data));

   int rc = lg1xx_bo_get_tiling(bo, &tiling);
   observe_rc("get_rc", rc);
   fake_kernel_observe("get_value", tiling);
   if (tiling != (rc ? 0xfeed : TILING_ANSWER)) {
      fprintf(stderr, "unexpected tiling after GET\n");
      exit(2);
   }
   observe_rc("get_null", lg1xx_bo_get_tiling(bo, NULL));
   tiling = 0xcc77;
   observe_rc("get_zero", lg1xx_bo_get_tiling(zero, &tiling));
   fake_kernel_observe("get_zero_value", tiling);
   if (tiling != 0xcc77) {
      fprintf(stderr, "zero handle GET changed tiling\n");
      exit(2);
   }
   lg1xx_bo_destroy(zero);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_bo_wait(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = wrap_or_exit(ws, WRAPPED_HANDLE);
   uint64_t read_default = lg1xx_read_wait_deadline_ns();

   fake_kernel_observe("read_default", read_default);
   if (setenv("LG1XX_READ_WAIT_MS", "0x11", 1) != 0) {
      perror("set LG1XX_READ_WAIT_MS");
      exit(2);
   }
   uint64_t read_override = lg1xx_read_wait_deadline_ns();
   fake_kernel_observe("read_override", read_override);
   if (read_default != FAKE_NOW_NS + 3000000000ull ||
       read_override != FAKE_NOW_NS + 17000000ull) {
      fprintf(stderr, "unexpected read deadline\n");
      exit(2);
   }
   observe_rc("wait_default", lg1xx_bo_wait_idle(bo, 0));
   observe_rc("wait_explicit", lg1xx_bo_wait_idle(bo, 0x100000055ull));
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

enum { MAP_SIZE_A = 0x20000, MAP_SIZE_B = 0x30017 };

static struct lg1xx_bo *
create_map_bo(struct lg1xx_winsys *ws, size_t size)
{
   struct lg1xx_bo *bo = lg1xx_bo_create(ws, size, 0, 4, 0);

   if (!bo) {
      fprintf(stderr, "map BO creation failed\n");
      exit(2);
   }
   return bo;
}

static void
require_map_id(const void *ptr, unsigned expected)
{
   unsigned id = fake_kernel_map_id(ptr);

   if (id != expected || !ptr || ptr == MAP_FAILED) {
      fprintf(stderr, "expected map id %u, got %u\n", expected, id);
      exit(2);
   }
}

static void
release_fresh(void *ptr, size_t size)
{
   if (munmap(ptr, size) != 0) {
      perror("munmap fresh");
      exit(2);
   }
}

static void
scenario_map_cache(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *b = create_map_bo(ws, MAP_SIZE_B);
   struct lg1xx_bo *a = create_map_bo(ws, MAP_SIZE_A);
   void *cached = lg1xx_bo_map(a);
   void *again = lg1xx_bo_map(a);
   void *fresh = lg1xx_bo_map_fresh(a);
   void *other = lg1xx_bo_map(b);

   require_map_id(cached, 1);
   require_map_id(again, 1);
   require_map_id(fresh, 2);
   require_map_id(other, 3);

   volatile unsigned char *x = cached;
   volatile unsigned char *y = other;
   volatile unsigned char *view = fresh;
   x[0] = 0x11;
   x[MAP_SIZE_A - 1] = 0x22;
   y[0] = 0x33;
   y[MAP_SIZE_B - 1] = 0x44;
   int shared = view[0] == 0x11 && view[MAP_SIZE_A - 1] == 0x22;
   view[0] = 0x55;
   fake_kernel_observe("shared_bytes", shared && x[0] == 0x55);
   fake_kernel_observe("isolated", y[0] == 0x33 && y[MAP_SIZE_B - 1] == 0x44);

   lg1xx_bo_unmap(a);
   require_map_id(cached, 0);
   lg1xx_bo_unmap(a);
   require_map_id(cached, 0);
   void *remapped = lg1xx_bo_map(a);
   require_map_id(remapped, 4);
   x = remapped;
   fake_kernel_observe("remap_bytes", x[0] == 0x55 && x[MAP_SIZE_A - 1] == 0x22);

   lg1xx_bo_destroy(b);
   lg1xx_bo_destroy(a);
   require_map_id(fresh, 2);
   fake_kernel_observe("fresh_survives",
                       view[0] == 0x55 && view[MAP_SIZE_A - 1] == 0x22);
   release_fresh(fresh, MAP_SIZE_A);
   fake_kernel_observe("null_fresh", lg1xx_bo_map_fresh(NULL) == MAP_FAILED);
   destroy_and_observe(ws);
}

static void
set_map_retry(const char *value)
{
   if (setenv("LG1XX_MAP_RETRY", value, 1) != 0) {
      perror("set LG1XX_MAP_RETRY");
      exit(2);
   }
}

static void
scenario_map_retry(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = create_map_bo(ws, MAP_SIZE_A);

   fake_kernel_fail_maps(3);
   fake_kernel_observe("default_failed", lg1xx_bo_map(bo) == MAP_FAILED);
   fake_kernel_fail_maps(0);
   require_map_id(lg1xx_bo_map(bo), 1);
   lg1xx_bo_unmap(bo);
   set_map_retry("  +2tail");
   fake_kernel_fail_maps(2);
   fake_kernel_observe("override_failed", lg1xx_bo_map(bo) == MAP_FAILED);
   set_map_retry("0");
   fake_kernel_fail_maps(1);
   fake_kernel_observe("clamped_failed", lg1xx_bo_map(bo) == MAP_FAILED);
   set_map_retry("4");
   fake_kernel_fail_maps(3);
   require_map_id(lg1xx_bo_map(bo), 2);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_map_ioctl_retry(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = create_map_bo(ws, MAP_SIZE_A);

   require_map_id(lg1xx_bo_map(bo), 1);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_map_fresh_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = create_map_bo(ws, MAP_SIZE_B);

   fake_kernel_observe("fresh_ioctl_failed", lg1xx_bo_map_fresh(bo) == MAP_FAILED);
   fake_kernel_fail_maps(1);
   fake_kernel_observe("fresh_map_failed", lg1xx_bo_map_fresh(bo) == MAP_FAILED);
   void *fresh = lg1xx_bo_map_fresh(bo);
   require_map_id(fresh, 1);
   release_fresh(fresh, MAP_SIZE_B);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
require_value(const char *name, uint64_t actual, uint64_t expected)
{
   if (actual != expected) {
      fprintf(stderr, "%s expected 0x%llx, got 0x%llx\n", name,
              (unsigned long long)expected, (unsigned long long)actual);
      exit(2);
   }
}

static void
observe_expected(const char *name, uint64_t actual, uint64_t expected)
{
   require_value(name, actual, expected);
   fake_kernel_observe(name, actual);
}

static void
scenario_gem_va(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = create_map_bo(ws, 0x500040000ull);
   const uint64_t base = HIGH_VA_OFFSET_ANSWER + VA_ALIGNMENT_ANSWER;
   const uint64_t other = base + 0x20000;
   const uint64_t offset = 0x100008000ull;
   const uint64_t length = 0x200010000ull;
   const uint32_t flags = 0x80000005u;

   observe_expected("va_mapped", lg1xx_bo_va_map(bo, base, offset, length, flags), base);
   observe_expected("va_stored", lg1xx_bo_va(bo), base);
   observe_expected("va_failed", lg1xx_bo_va_map(bo, other, offset, length, flags), 0);
   observe_expected("va_preserved", lg1xx_bo_va(bo), base);
   lg1xx_bo_va_unmap(bo, 0);
   observe_expected("va_after_zero", lg1xx_bo_va(bo), base);
   lg1xx_bo_va_unmap(bo, other);
   observe_expected("va_after_other", lg1xx_bo_va(bo), base);
   lg1xx_bo_va_unmap(bo, base);
   observe_expected("va_cleared", lg1xx_bo_va(bo), 0);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
set_option(const char *name, const char *value)
{
   if (value && setenv(name, value, 1) != 0) {
      perror(name);
      exit(2);
   }
}

static struct lg1xx_bo *
map_va_bo(struct lg1xx_winsys *ws)
{
   struct lg1xx_bo *bo = create_map_bo(ws, MAP_SIZE_A);
   uint64_t va = lg1xx_winsys_va_alloc(ws, MAP_SIZE_A);

   observe_expected("allocated", va, HIGH_VA_OFFSET_ANSWER);
   observe_expected("mapped", lg1xx_bo_va_map(bo, va, 0, MAP_SIZE_A, 3), va);
   return bo;
}

static void
run_va_unmap(const char *free_va, const char *trace)
{
   set_option("LG1XX_VA_FREE", free_va);
   set_option("LG1XX_VA_UNMAP_TRACE", trace);
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = map_va_bo(ws);
   const uint64_t va = HIGH_VA_OFFSET_ANSWER;

   lg1xx_bo_va_unmap(bo, va);
   observe_expected("after_unmap", lg1xx_bo_va(bo), 0);
   uint64_t reserved = lg1xx_winsys_va_reserve(ws, va, MAP_SIZE_A);
   if (reserved)
      require_value("reserved_again", reserved, va);
   fake_kernel_observe("reserved_again", reserved);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_va_keep(void)
{
   run_va_unmap("0", NULL);
}

static void
scenario_va_keep_fail(void)
{
   run_va_unmap(NULL, NULL);
}

static void
scenario_va_keep_trace(void)
{
   run_va_unmap(NULL, "01");
}

static void
scenario_va_free(void)
{
   run_va_unmap("01", "01");
}

static void
scenario_va_free_fail(void)
{
   run_va_unmap("01", "0");
}

static void
scenario_va_free_other(void)
{
   set_option("LG1XX_VA_FREE", "01");
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = map_va_bo(ws);
   const uint64_t a = HIGH_VA_OFFSET_ANSWER;
   uint64_t b = lg1xx_winsys_va_alloc(ws, MAP_SIZE_A);

   require_value("second allocation", b, a + MAP_SIZE_A);
   lg1xx_bo_va_unmap(bo, b);
   observe_expected("after_other", lg1xx_bo_va(bo), a);
   observe_expected("busy_a", lg1xx_winsys_va_reserve(ws, a, MAP_SIZE_A), 0);
   observe_expected("free_b", lg1xx_winsys_va_reserve(ws, b, MAP_SIZE_A), b);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_va_drop(void)
{
   set_option("LG1XX_VA_FREE", "01");
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = map_va_bo(ws);
   const uint64_t va = HIGH_VA_OFFSET_ANSWER;

   require_map_id(lg1xx_bo_map(bo), 1);
   lg1xx_bo_destroy(bo);
   observe_expected("reserved_again", lg1xx_winsys_va_reserve(ws, va, MAP_SIZE_A), va);
   destroy_and_observe(ws);
}

static void
run_va_managers(bool shared)
{
   const uint64_t base = HIGH_VA_OFFSET_ANSWER;
   const uint64_t size = VA_ALIGNMENT_ANSWER;
   const uint64_t step = shared ? size : 0;
   struct lg1xx_winsys *first = create_or_exit();
   struct lg1xx_winsys *second = create_with_fd(passed_fd);
   int extra_fd = dup(passed_fd);

   if (extra_fd < 0) {
      perror("dup passed fd");
      exit(2);
   }
   struct lg1xx_winsys *third = create_with_fd(extra_fd);
   observe_expected("first_va", lg1xx_winsys_va_alloc(first, size), base);
   observe_expected("second_va", lg1xx_winsys_va_alloc(second, size), base + step);
   observe_expected("dup_va", lg1xx_winsys_va_alloc(third, size), base);
   lg1xx_winsys_destroy(third);
   if (close(extra_fd) != 0) {
      perror("close duplicate");
      exit(2);
   }
   lg1xx_winsys_destroy(second);
   struct lg1xx_winsys *next = create_with_fd(passed_fd);
   observe_expected("surviving_va", lg1xx_winsys_va_alloc(next, size), base + 2 * step);
   lg1xx_winsys_destroy(next);
   destroy_and_observe(first);

   struct lg1xx_winsys *fresh = create_with_fd(passed_fd);
   require_value("fresh manager", lg1xx_winsys_va_alloc(fresh, size), base);
   lg1xx_winsys_destroy(fresh);
}

static void
scenario_va_default(void)
{
   run_va_managers(false);
}

static void
scenario_va_private(void)
{
   set_option("LG1XX_VA_MGR_SHARED", "0");
   run_va_managers(false);
}

static void
scenario_va_shared(void)
{
   set_option("LG1XX_VA_MGR_SHARED", "01");
   run_va_managers(true);
}

static struct lg1xx_winsys *
ctx_winsys(void)
{
   fake_kernel_set_info(INFO_ZERO_FIELDS);
   fake_kernel_check_fences();
   return create_or_exit();
}

static struct lg1xx_ctx *
create_ctx(struct lg1xx_winsys *ws, bool skip_fixed, const char *name)
{
   static uint32_t expected = FIRST_CTX_ID;
   struct lg1xx_ctx *ctx = lg1xx_ctx_create(ws, skip_fixed);

   if (!ctx || lg1xx_ctx_winsys(ctx) != ws || lg1xx_ctx_id(ctx) != expected) {
      fprintf(stderr, "expected %s on this winsys with id %u\n", name, expected);
      exit(2);
   }
   fake_kernel_observe(name, lg1xx_ctx_id(ctx));
   expected++;
   return ctx;
}

static void
scenario_ctx_lifetime(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   struct lg1xx_ctx *dummy = create_ctx(ws, true, "dummy_id");
   struct lg1xx_ctx *fixed = create_ctx(ws, false, "fixed_id");
   struct lg1xx_ctx *fallback = create_ctx(ws, false, "fallback_id");
   uint32_t dummy_list = lg1xx_ctx_bo_list_create(dummy);
   uint32_t fixed_list = lg1xx_ctx_bo_list_create(fixed);
   uint32_t cached = lg1xx_ctx_bo_list_create(dummy);

   if (!dummy_list || !fixed_list || dummy_list == fixed_list ||
       cached != dummy_list) {
      fprintf(stderr, "expected distinct cached context lists\n");
      exit(2);
   }
   lg1xx_ctx_destroy(fallback);
   lg1xx_ctx_destroy(fixed);
   struct lg1xx_ctx *reused = create_ctx(ws, false, "reused_id");
   fake_kernel_observe("dummy_list", dummy_list);
   fake_kernel_observe("fixed_list", fixed_list);
   fake_kernel_observe("dummy_cached", cached);
   lg1xx_ctx_destroy(reused);
   lg1xx_ctx_destroy(dummy);
   destroy_and_observe(ws);
}

static void
scenario_ctx_free_fail(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   lg1xx_ctx_destroy(create_ctx(ws, false, "ctx_id"));
   destroy_and_observe(ws);
}

static void
observe_ctx_failure(struct lg1xx_winsys *ws)
{
   struct lg1xx_ctx *ctx = lg1xx_ctx_create(ws, false);
   fake_kernel_observe("failed", ctx == NULL);
   lg1xx_ctx_destroy(ctx);
}

static void
scenario_ctx_fail(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   observe_ctx_failure(ws);
   destroy_and_observe(ws);
}

static void
scenario_ctx_mmap_fail(void)
{
   set_map_retry("1");
   scenario_ctx_fail();
}

static void
scenario_ctx_cpu_fail(void)
{
   fake_kernel_fail_maps(1);
   scenario_ctx_mmap_fail();
}

static void
scenario_ctx_exhausted(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   const uint64_t base = HIGH_VA_OFFSET_FALLBACK;
   require_value("full window",
              lg1xx_winsys_va_reserve(ws, base, VAMGR_HIGH_END(base) - base),
              base);
   observe_ctx_failure(ws);
   destroy_and_observe(ws);
}

/* LG1XX_RING_GFX_VA, LG1XX_RING_DMA_VA and LG1XX_RING_SIZE in lg1xx_winsys.c. */
#define CTX_GFX_VA 0x101060000ull
#define CTX_DMA_VA 0x101090000ull
#define CTX_RING_SIZE 196608

static void
scenario_ctx_gfx_map_fail(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   observe_ctx_failure(ws);
   fake_kernel_observe("gfx_held",
                       !lg1xx_winsys_va_reserve(ws, CTX_GFX_VA, CTX_RING_SIZE));
   destroy_and_observe(ws);
}

static void
run_ctx_dma_fail(bool map_failed)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   observe_ctx_failure(ws);
   observe_expected("gfx_reused",
                    lg1xx_winsys_va_reserve(ws, CTX_GFX_VA, CTX_RING_SIZE), CTX_GFX_VA);
   if (map_failed)
      fake_kernel_observe("dma_held",
                          !lg1xx_winsys_va_reserve(ws, CTX_DMA_VA, CTX_RING_SIZE));
   destroy_and_observe(ws);
}

static void
scenario_ctx_dma_fail(void)
{
   run_ctx_dma_fail(false);
}

static void
scenario_ctx_dma_map_fail(void)
{
   run_ctx_dma_fail(true);
}

static void
register_globals(struct lg1xx_winsys *ws, struct lg1xx_ctx *ctx)
{
   lg1xx_ctx_bo_list_add(ctx, NULL);
   if (lg1xx_ctx_bo_list_create(NULL)) {
      fprintf(stderr, "unexpected list for NULL context\n");
      exit(2);
   }
   for (unsigned i = 0; i <= MAX_CTX_GLOBAL_BOS; i++) {
      struct lg1xx_bo *bo = create_map_bo(ws, 0x4000);
      if (i == 0) {
         lg1xx_ctx_bo_list_add(NULL, bo);
         lg1xx_ctx_bo_list_add(ctx, bo);
      }
      lg1xx_ctx_bo_list_add(ctx, bo);
      lg1xx_bo_destroy(bo);
   }
   fake_kernel_observe("dropped_extra", fake_kernel_close_count() == 1 &&
      fake_kernel_last_close() == FIRST_BO_HANDLE + 3 + MAX_CTX_GLOBAL_BOS);
}

static void
observe_list(struct lg1xx_ctx *ctx)
{
   uint32_t handle = lg1xx_ctx_bo_list_create(ctx);
   uint32_t cached = lg1xx_ctx_bo_list_create(ctx);
   if (!handle || cached != handle) {
      fprintf(stderr, "expected a cached BO list handle\n");
      exit(2);
   }
   fake_kernel_observe("list_handle", handle);
   fake_kernel_observe("cached_handle", cached);
}

static void
scenario_ctx_list(void)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   struct lg1xx_ctx *ctx = create_ctx(ws, false, "ctx_id");
   register_globals(ws, ctx);
   observe_list(ctx);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
run_ctx_list_fail(bool retry)
{
   struct lg1xx_winsys *ws = ctx_winsys();
   struct lg1xx_ctx *ctx = create_ctx(ws, false, "ctx_id");
   if (retry)
      fake_kernel_observe("list_failed", !lg1xx_ctx_bo_list_create(ctx));
   observe_list(ctx);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_ctx_list_retry(void)
{
   run_ctx_list_fail(true);
}

static void
scenario_ctx_list_destroy_fail(void)
{
   run_ctx_list_fail(false);
}

/* LG1XX_IB_SIZE / 4 in lg1xx_winsys.c. */
enum { CS_MAX_DW = 4096 };
#define GFX_HANDLE (FIRST_BO_HANDLE + 1)
#define DMA_HANDLE (FIRST_BO_HANDLE + 2)

static struct lg1xx_ctx *
cs_context_info(struct lg1xx_winsys **ws, enum info_variant info)
{
   fake_kernel_set_info(info);
   fake_kernel_poison_maps();
   *ws = create_or_exit();
   return create_ctx(*ws, false, "ctx_id");
}

static struct lg1xx_ctx *
cs_context(struct lg1xx_winsys **ws)
{
   return cs_context_info(ws, INFO_ZERO_FIELDS);
}

static void
check_cs(const char *name, bool ok)
{
   if (!ok) {
      fprintf(stderr, "CS check failed: %s\n", name);
      exit(2);
   }
}

static unsigned char *
check_ring_words(uint32_t handle, unsigned count, const uint32_t *words,
                 uint32_t first, uint32_t tail)
{
   unsigned char *ring = fake_kernel_bo_map(handle, CTX_RING_SIZE);
   for (unsigned i = 0; i < CTX_RING_SIZE / sizeof(uint32_t); i++) {
      uint32_t word;
      memcpy(&word, ring + i * sizeof(word), sizeof(word));
      uint32_t expected = i < count ? (words ? words[i] : first + i) : tail;
      if (word != expected) {
         fprintf(stderr, "ring %x word %u expected %x, got %x\n",
                 handle, i, expected, word);
         exit(2);
      }
   }
   return ring;
}

static unsigned char *
check_ring(uint32_t handle, unsigned count, uint32_t first)
{
   return check_ring_words(handle, count, NULL, first, 0);
}

static struct lg1xx_cs *
create_cs(struct lg1xx_winsys *ws, struct lg1xx_ctx *ctx)
{
   struct lg1xx_cs *cs = lg1xx_cs_create(ws, ctx);
   check_cs("create", cs && !lg1xx_cs_used_dw(cs));
   check_ring(GFX_HANDLE, 0, 0);
   return cs;
}

static unsigned char *
write_first(struct lg1xx_cs *cs, uint32_t handle, uint32_t word)
{
   check_cs("first dword", lg1xx_cs_add_dword(cs, word) &&
            lg1xx_cs_used_dw(cs) == 1);
   return check_ring(handle, 1, word);
}

static void
scenario_cs_ring(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   lg1xx_cs_destroy(NULL);
   lg1xx_cs_set_ip_type(NULL, LOONGGPU_HW_IP_DMA);
   lg1xx_cs_set_fence_offset(NULL, 16);
   lg1xx_cs_set_ib_flags(NULL, 1);
   observe_expected("null_guards", !lg1xx_cs_add_dword(NULL, 1) &&
                    !lg1xx_cs_used_dw(NULL) && !lg1xx_cs_read_fence(NULL), 1);

   struct lg1xx_cs *cs = create_cs(ws, ctx);
   const uint32_t first = 0x81000001u;
   for (unsigned i = 0; i < CS_MAX_DW; i++)
      check_cs("fill IB", lg1xx_cs_add_dword(cs, first + i));
   observe_expected("full_dw", lg1xx_cs_used_dw(cs), CS_MAX_DW);
   observe_expected("overflow_rejected", !lg1xx_cs_add_dword(cs, 0xffffffffu) &&
                    lg1xx_cs_used_dw(cs) == CS_MAX_DW, 1);
   check_ring(GFX_HANDLE, CS_MAX_DW, first);

   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DMA);
   check_ring(DMA_HANDLE, 0, 0);
   observe_expected("dma_reset", !lg1xx_cs_used_dw(cs), 1);
   write_first(cs, DMA_HANDLE, 0xdeadbeefu);
   check_ring(GFX_HANDLE, CS_MAX_DW, first)[CTX_RING_SIZE - 1] = 1;
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DPIPE);
   check_ring(GFX_HANDLE, 0, 0);
   check_ring(DMA_HANDLE, 1, 0xdeadbeefu);
   observe_expected("gfx_reset", !lg1xx_cs_used_dw(cs), 1);
   write_first(cs, GFX_HANDLE, first)[CTX_RING_SIZE - 1] = 1;
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DPIPE);
   check_ring(GFX_HANDLE, 0, 0);
   observe_expected("reselected", !lg1xx_cs_used_dw(cs), 1);

   check_cs("initial fence", !lg1xx_cs_read_fence(cs));
   unsigned char *fence = fake_kernel_bo_map(FIRST_BO_HANDLE, 16384);
   const uint64_t value = 0x8123456789abcdefull;
   const uint64_t bytes = 0x123456789ull, index = 0x23456789aull;
   memcpy(fence, &value, sizeof(value));
   memcpy(fence + 16, &bytes, sizeof(bytes));
   memcpy(fence + 16 * sizeof(index), &index, sizeof(index));
   check_cs("default fence", lg1xx_cs_read_fence(cs) == value);
   lg1xx_cs_set_fence_offset(cs, 16);
   lg1xx_cs_set_ib_flags(cs, 1);
   observe_expected("fence_value", lg1xx_cs_read_fence(cs), value);
   lg1xx_cs_destroy(cs);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_cs_bos(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_cs *cs = create_cs(ws, ctx);
   struct lg1xx_bo *a = create_map_bo(ws, 0x4000);
   struct lg1xx_bo *b = create_map_bo(ws, 0x4000);
   struct lg1xx_bo *c = create_map_bo(ws, 0x4000);

   for (unsigned i = 1; i < CS_MAX_BOS; i++)
      lg1xx_cs_add_bo(cs, a);
   lg1xx_cs_add_bo(cs, b);
   lg1xx_cs_add_bo(cs, c);
   lg1xx_bo_destroy(a);
   lg1xx_bo_destroy(b);
   lg1xx_bo_destroy(c);
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_GFX);
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DMA);
   observe_expected("overflow_closed", fake_kernel_close_count() == 1 &&
                    fake_kernel_last_close() == FIRST_BO_HANDLE + 5, 1);
   lg1xx_cs_destroy(cs);
   observe_expected("retained_released", fake_kernel_close_count() == 3 &&
                    fake_kernel_last_close() == FIRST_BO_HANDLE + 4, 1);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_cs_create_retry(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   set_map_retry("1");
   fake_kernel_fail_maps(1);
   observe_expected("create_failed", !lg1xx_cs_create(ws, ctx), 1);
   struct lg1xx_cs *cs = create_cs(ws, ctx);
   write_first(cs, GFX_HANDLE, 0x12345678);
   fake_kernel_observe("recovered", lg1xx_cs_used_dw(cs));
   lg1xx_cs_destroy(cs);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_cs_dma_retry(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_cs *cs = create_cs(ws, ctx);
   write_first(cs, GFX_HANDLE, 0x12345678);
   set_map_retry("1");
   fake_kernel_fail_maps(2);
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DMA);
   observe_expected("switch_failed_reset", !lg1xx_cs_used_dw(cs), 1);
   observe_expected("flush_failed", !lg1xx_cs_flush(cs), 1);
   check_cs("empty after failed flush", !lg1xx_cs_used_dw(cs));
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DMA);
   check_ring(DMA_HANDLE, 0, 0);
   check_cs("DMA retry reset", !lg1xx_cs_used_dw(cs));
   write_first(cs, DMA_HANDLE, 0xdeadbeefu);
   check_ring(GFX_HANDLE, 1, 0x12345678);
   fake_kernel_observe("recovered", lg1xx_cs_used_dw(cs));
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_GFX);
   check_cs("GFX reset", !lg1xx_cs_used_dw(cs));
   check_ring(GFX_HANDLE, 0, 0);
   write_first(cs, GFX_HANDLE, 0x31415926);
   check_ring(DMA_HANDLE, 1, 0xdeadbeefu);
   lg1xx_cs_destroy(cs);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_submit_null_ctx(void)
{
   struct lg1xx_submit *submit = lg1xx_submit_create(NULL);
   struct lg1xx_submit *other = lg1xx_submit_create(NULL);
   const struct lg1xx_submit_sync sync = {
      .num_syncobj_in = 1,
      .num_syncobj_out = 2,
   };

   observe_expected("empty_handles", submit && other && submit != other, 1);
   lg1xx_submit_destroy(other);
   observe_expected("empty_gfx", lg1xx_submit_gfx(submit, NULL, 1, NULL, 1), 0);
   observe_expected("empty_sync",
                    lg1xx_submit_gfx_sync(submit, NULL, 1, NULL, 1, &sync), 0);
   observe_expected("empty_dma", lg1xx_submit_xdma(submit, NULL, 1, NULL, 1), 0);
   observe_expected("empty_fence",
                    lg1xx_submit_read_fence(submit, LOONGGPU_HW_IP_GFX), 0);
   observe_expected("empty_seq", lg1xx_submit_last_seq(submit), 0);
   lg1xx_submit_destroy(submit);
   lg1xx_submit_destroy(NULL);
}

static void
scenario_submit_live(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_submit *submit = lg1xx_submit_create(ctx);
   const uint32_t words[] = {
      [0] = 0x81234567u, [1] = 0x12345678u, [4] = 0x2468ace0u,
      [16] = 0xfedcba98u, [17] = 0x76543210u,
   };
   const uint32_t ib = 0x31415926u;

   check_cs("submit create", submit != NULL);
   memcpy(fake_kernel_bo_map(FIRST_BO_HANDLE, 16384), words, sizeof(words));
   observe_expected("gfx_fence",
                    lg1xx_submit_read_fence(submit, LOONGGPU_HW_IP_GFX), words[0]);
   observe_expected("dma_fence",
                    lg1xx_submit_read_fence(submit, LOONGGPU_HW_IP_DMA), words[16]);
   observe_expected("initial_seq", lg1xx_submit_last_seq(submit), 0);
   set_map_retry("1");
   observe_expected("map_failed_seq", lg1xx_submit_gfx(submit, &ib, 1, NULL, 0), 0);
   observe_expected("final_seq", lg1xx_submit_last_seq(submit), 0);
   lg1xx_submit_destroy(submit);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
check_flush(struct lg1xx_cs *cs, const char *name, uint64_t expected)
{
   observe_expected(name, lg1xx_cs_flush(cs), expected);
   check_cs("empty after flush", !lg1xx_cs_used_dw(cs));
}

static void
scenario_cs_flush(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_cs *cs = create_cs(ws, ctx);
   struct lg1xx_bo *bo = wrap_or_exit(ws, 75);
   struct lg1xx_bo *other = wrap_or_exit(ws, 74);
   uint32_t gfx[] = { 0x81000001u, 0x12345678u, 0xabcdef01u };

   lg1xx_cs_add_bo(cs, bo);
   lg1xx_cs_add_bo(cs, bo);
   lg1xx_cs_add_bo(cs, other);
   lg1xx_bo_destroy(bo);
   lg1xx_bo_destroy(other);
   lg1xx_cs_set_ib_flags(cs, 3);
   lg1xx_cs_set_fence_offset(cs, 32);
   for (unsigned i = 0; i < 3; i++)
      check_cs("write gfx", lg1xx_cs_add_dword(cs, gfx[i]));
   check_flush(cs, "gfx_seq", FIRST_CS_SEQ);
   check_ring_words(GFX_HANDLE, 3, gfx, 0, 0);
   check_flush(cs, "nop_seq", FIRST_CS_SEQ + 1);
   gfx[0] = 0x80;
   check_ring_words(GFX_HANDLE, 3, gfx, 0, 0);
   lg1xx_cs_set_ip_type(cs, LOONGGPU_HW_IP_DMA);
   write_first(cs, DMA_HANDLE, 0xdeadbeefu);
   check_flush(cs, "dma_seq", FIRST_CS_SEQ + 2);
   check_ring(DMA_HANDLE, 1, 0xdeadbeefu);
   check_ring_words(GFX_HANDLE, 3, gfx, 0, 0);
   lg1xx_cs_destroy(cs);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
check_submit(struct lg1xx_submit *submit, const char *name, uint64_t seq,
             uint64_t expected)
{
   observe_expected(name, seq, expected);
   check_cs("last_seq", lg1xx_submit_last_seq(submit) == expected);
}

static void
check_external_ring(uint32_t handle, const uint32_t *words, unsigned count)
{
   check_ring_words(handle, count, words, 0, 0xa5a5a5a5u);
}

static void
scenario_submit_sync(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context_info(&ws, INFO_IB_32);
   struct lg1xx_bo *global = wrap_or_exit(ws, 72);
   struct lg1xx_bo *local = wrap_or_exit(ws, 73);
   struct lg1xx_bo *bos[] = { NULL, local, global, local, NULL };
   const uint32_t in[] = { 101, 102 }, out[] = { 201, 202, 203 };
   const struct lg1xx_submit_sync sync[] = {
      { in, 2, out, 3 }, { in, 2, out, 0 },
      { in, 0, out, 3 }, { in, 0, out, 0 },
   };
   const char *names[] = { "both_seq", "in_seq", "out_seq", "empty_seq" };
   uint32_t gfx[] = { 0x81234567u, 0x12345678u, 0x2468ace0u };
   const uint32_t dma[] = {
      0x76543210u, 1, 2, 3, 4, 5, 6, 7, 0xf0102030u,
   };

   lg1xx_ctx_bo_list_add(ctx, global);
   struct lg1xx_submit *submit = lg1xx_submit_create(ctx);
   check_cs("submit create", submit != NULL);
   uint64_t seq = lg1xx_submit_gfx(submit, gfx, 3, bos, 5);
   check_submit(submit, "gfx_seq", seq, FIRST_CS_SEQ);
   check_external_ring(GFX_HANDLE, gfx, 3);
   for (unsigned i = 0; i < 4; i++) {
      const uint32_t ib[] = { 0x90000001u + i, 0xbeef0110u };
      bool with_local = i == 1;
      unsigned count = with_local ? 2 : 1;
      seq = lg1xx_submit_gfx_sync(submit, ib, count, with_local ? &local : NULL,
                                  with_local ? 1 : 0, &sync[i]);
      check_submit(submit, names[i], seq, FIRST_CS_SEQ + 1 + i);
      memcpy(gfx, ib, count * sizeof(*ib));
      check_external_ring(GFX_HANDLE, gfx, 3);
   }
   seq = lg1xx_submit_xdma(submit, dma, 9, &local, 1);
   check_submit(submit, "dma_seq", seq, FIRST_CS_SEQ + 5);
   check_external_ring(DMA_HANDLE, dma, 9);
   check_external_ring(GFX_HANDLE, gfx, 3);
   lg1xx_submit_destroy(submit);
   lg1xx_bo_destroy(local);
   lg1xx_bo_destroy(global);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_submit_capacity(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context_info(&ws, INFO_IB_4);
   enum {
      globals = MAX_CTX_GLOBAL_BOS - 1,
      count = MAX_CTX_GLOBAL_BOS + CS_MAX_BOS + 1,
   };
   struct lg1xx_bo *bos[count];
   const uint32_t ib = 0x31415926u;

   for (unsigned i = 0; i < count; i++) {
      bos[i] = wrap_or_exit(ws, 1000 + i);
      if (i < globals)
         lg1xx_ctx_bo_list_add(ctx, bos[i]);
   }
   struct lg1xx_submit *submit = lg1xx_submit_create(ctx);
   check_cs("submit create", submit != NULL);
   uint64_t seq = lg1xx_submit_gfx(submit, &ib, 1, bos + globals, count - globals);
   check_submit(submit, "full_seq", seq, FIRST_CS_SEQ);
   check_external_ring(GFX_HANDLE, &ib, 1);
   lg1xx_submit_destroy(submit);
   for (unsigned i = 0; i < count; i++)
      lg1xx_bo_destroy(bos[i]);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static const char *const retry_names[] = { "first_seq", "failed_seq", "retry_seq" };
static const uint64_t retry_seqs[] = { FIRST_CS_SEQ, 0, FIRST_CS_SEQ + 1 };

static void
scenario_submit_update_fail(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_submit *submit = lg1xx_submit_create(ctx);

   check_cs("submit create", submit != NULL);
   for (unsigned i = 0; i < 3; i++) {
      const uint32_t ib = 0x82100001u + i;
      uint64_t seq = lg1xx_submit_gfx(submit, &ib, 1, NULL, 0);
      check_submit(submit, retry_names[i], seq, retry_seqs[i]);
      check_external_ring(GFX_HANDLE, &ib, 1);
   }
   lg1xx_submit_destroy(submit);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_cs_submit_fail(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_cs *cs = create_cs(ws, ctx);

   for (unsigned i = 0; i < 3; i++) {
      const uint32_t ib = 0x83100001u + i;
      write_first(cs, GFX_HANDLE, ib);
      if (i == 2)
         check_cs("aligned retry", lg1xx_cs_add_dword(cs, ib + 1));
      check_flush(cs, retry_names[i], retry_seqs[i]);
      check_ring(GFX_HANDLE, i == 2 ? 2 : 1, ib);
   }
   lg1xx_cs_destroy(cs);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_fence_wait(void)
{
   const uint64_t seq = 0x100000077ull;
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);

   require_value("untraced NULL wait", lg1xx_fence_wait(NULL, 0), 1);
   set_option("LG1XX_WAIT_TRACE", "1");
   observe_expected("null_done", lg1xx_fence_wait(NULL, 0), 1);
   lg1xx_fence_destroy(NULL);
   lg1xx_fence_set_ip_type(NULL, LOONGGPU_HW_IP_DMA);
   require_value("NULL fence sequence", lg1xx_fence_get_seq(NULL), 0);
   for (unsigned i = 0; i < 2; i++) {
      uint64_t value = i ? seq : 0;
      struct lg1xx_fence *empty = lg1xx_fence_create(NULL, value);
      require_value("contextless fence", empty != NULL, 1);
      require_value("contextless sequence", lg1xx_fence_get_seq(empty), value);
      require_value("sync file", lg1xx_fence_export_sync_file(empty) == -1, 1);
      require_value("syncobj", lg1xx_fence_export_syncobj(empty) == -1, 1);
      require_value("syncobj fd", lg1xx_fence_export_syncobj_fd(empty) == -1, 1);
      if (!value)
         observe_expected("empty_done", lg1xx_fence_wait(empty, 0), 1);
      lg1xx_fence_destroy(empty);
   }

   struct lg1xx_fence *slot = lg1xx_fence_create(ctx, 0);
   require_value("zero fence", slot != NULL, 1);
   observe_expected("zero_done", lg1xx_fence_wait(slot, 0), 1);
   struct lg1xx_fence *fence = lg1xx_fence_create(ctx, seq);
   require_value("live fence", fence != NULL, 1);
   lg1xx_fence_reference(&slot, fence);
   require_value("replacement", slot == fence, 1);
   lg1xx_fence_reference(&slot, slot);
   require_value("self-assignment", slot == fence, 1);
   observe_expected("gfx_done", lg1xx_fence_wait(slot, 0), 1);
   lg1xx_fence_set_ip_type(fence, LOONGGPU_HW_IP_DMA);
   observe_expected("busy", !lg1xx_fence_wait(slot, 0x200000022ull), 1);
   lg1xx_fence_destroy(fence);
   observe_expected("retained_seq", lg1xx_fence_get_seq(slot), seq);
   observe_expected("failed", !lg1xx_fence_wait(slot, 0x300000033ull), 1);
   observe_expected("recovered", lg1xx_fence_wait(slot, UINT64_MAX), 1);
   set_option("LG1XX_WAIT_TRACE", "0");
   observe_expected("untraced_done", lg1xx_fence_wait(slot, 1), 1);
   lg1xx_fence_reference(&slot, NULL);
   observe_expected("released", slot == NULL, 1);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
wait_snapshot(struct lg1xx_fence *fence, uint64_t seq, bool done)
{
   require_value("last submit fence", fence != NULL, 1);
   require_value("snapshot sequence", lg1xx_fence_get_seq(fence), seq);
   require_value("snapshot wait", lg1xx_fence_wait(fence, UINT64_MAX), done);
   lg1xx_fence_destroy(fence);
}

static void
scenario_last_submit(void)
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_ctx *other = create_ctx(ws, true, "other_id");
   struct lg1xx_submit *gfx = lg1xx_submit_create(ctx);
   struct lg1xx_submit *dma = lg1xx_submit_create(other);
   const uint32_t ib[] = { 0x84100001u, 0x84100002u, 0x84100003u,
                           0x84100004u, 0x84100005u };

   check_cs("submit create", gfx && dma && gfx != dma);
   observe_expected("no_submit", !lg1xx_winsys_last_submit_fence(NULL) &&
                    !lg1xx_winsys_last_submit_fence(ws), 1);
   uint64_t seq = lg1xx_submit_gfx(gfx, &ib[0], 1, NULL, 0);
   check_submit(gfx, "gfx_seq", seq, FIRST_CS_SEQ);
   struct lg1xx_fence *saved = lg1xx_winsys_last_submit_fence(ws);
   /* Each context ring has its own counter (gsgpu_ctx.c:298-320). */
   const uint64_t dma_seq = FIRST_CS_SEQ - 1;
   fake_kernel_set_next_seq(dma_seq);
   seq = lg1xx_submit_xdma(dma, &ib[1], 1, NULL, 0);
   check_submit(dma, "dma_seq", seq, dma_seq);
   struct lg1xx_fence *latest = lg1xx_winsys_last_submit_fence(ws);
   check_cs("distinct snapshots", saved != latest);
   wait_snapshot(saved, FIRST_CS_SEQ, true);
   wait_snapshot(latest, dma_seq, false);

   seq = lg1xx_submit_gfx(gfx, &ib[2], 1, NULL, 0);
   check_submit(gfx, "failed_seq", seq, 0);
   wait_snapshot(lg1xx_winsys_last_submit_fence(ws), dma_seq, true);
   fake_kernel_set_next_seq(0);
   seq = lg1xx_submit_gfx(gfx, &ib[3], 1, NULL, 0);
   check_submit(gfx, "zero_seq", seq, 0);
   wait_snapshot(lg1xx_winsys_last_submit_fence(ws), dma_seq, true);
   seq = lg1xx_submit_gfx(gfx, &ib[4], 1, NULL, 0);
   check_submit(gfx, "retry_seq", seq, FIRST_CS_SEQ + 1);
   wait_snapshot(lg1xx_winsys_last_submit_fence(ws), FIRST_CS_SEQ + 1, true);
   require_value("DMA last_seq", lg1xx_submit_last_seq(dma), dma_seq);
   lg1xx_submit_destroy(dma);
   lg1xx_submit_destroy(gfx);
   lg1xx_ctx_destroy(other);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_sync_binary(void)
{
   struct lg1xx_winsys *ws = create_or_exit();

   lg1xx_syncobj_destroy(NULL, 1);
   lg1xx_syncobj_destroy(ws, 0);
   observe_expected("guards",
                    lg1xx_winsys_export_signalled_sync_file(NULL) == -1 &&
                    lg1xx_syncobj_create(NULL, 0) == -1 &&
                    lg1xx_syncobj_import_sync_file(NULL, 601) == -1 &&
                    lg1xx_syncobj_import_sync_file(ws, -1) == -1 &&
                    lg1xx_syncobj_export_sync_file(NULL, 1) == -1 &&
                    lg1xx_syncobj_export_sync_file(ws, 0) == -1 &&
                    lg1xx_fence_export_sync_file(NULL) == -1 &&
                    lg1xx_fence_export_syncobj(NULL) == -1 &&
                    lg1xx_fence_export_syncobj_fd(NULL) == -1, 1);

   int plain = lg1xx_syncobj_create(ws, 0);
   observe_expected("plain", plain, 501);
   lg1xx_syncobj_destroy(ws, plain);
   int fd = lg1xx_winsys_export_signalled_sync_file(ws);
   observe_expected("signalled", fd, 601);
   observe_expected("import_missing", lg1xx_syncobj_import_sync_file(ws, fd) == -1, 1);
   int retry = lg1xx_syncobj_create(ws, DRM_SYNCOBJ_CREATE_SIGNALED);
   observe_expected("retry", retry, 503);
   observe_expected("direct", lg1xx_syncobj_export_sync_file(ws, retry), 602);
   lg1xx_syncobj_destroy(ws, retry);
   destroy_and_observe(ws);
}

static void
scenario_sync_synthetic(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   int imported = lg1xx_syncobj_import_sync_file(ws, 0);

   observe_expected("imported", imported, 701);
   lg1xx_syncobj_destroy(ws, imported);
   destroy_and_observe(ws);
}

static void
scenario_sync_signalled_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   observe_expected("failed", lg1xx_winsys_export_signalled_sync_file(ws) == -1, 1);
   destroy_and_observe(ws);
}

static void
scenario_sync_destroy_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   observe_expected("exported", lg1xx_winsys_export_signalled_sync_file(ws), 601);
   destroy_and_observe(ws);
}

static void
scenario_sync_import_invalid(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   observe_expected("failed", lg1xx_syncobj_import_sync_file(ws, 604) == -1, 1);
   destroy_and_observe(ws);
}

static void
run_fence_exports(bool zero, int (*failed_export)(struct lg1xx_fence *))
{
   struct lg1xx_winsys *ws;
   struct lg1xx_ctx *ctx = cs_context(&ws);
   struct lg1xx_fence *fence = lg1xx_fence_create(ctx, zero ? 0 : 0x100000089ull);
   struct lg1xx_fence *slot = NULL;

   require_value("export fence", fence != NULL, 1);
   if (!zero) {
      lg1xx_fence_reference(&slot, fence);
      require_value("shared fence", slot == fence, 1);
      lg1xx_fence_set_ip_type(slot, LOONGGPU_HW_IP_DMA);
   }
   if (failed_export) {
      observe_expected("failed", failed_export(fence) == -1, 1);
   } else {
      observe_expected("file", lg1xx_fence_export_sync_file(fence), zero ? 601 : 803);
      int obj = lg1xx_fence_export_syncobj(fence);
      observe_expected("obj", obj, zero ? 502 : 801);
      if (zero)
         lg1xx_syncobj_destroy(ws, obj);
      observe_expected("obj_fd", lg1xx_fence_export_syncobj_fd(fence), zero ? 602 : 802);
      if (!zero)
         lg1xx_syncobj_destroy(ws, obj);
   }
   lg1xx_fence_destroy(slot);
   lg1xx_fence_destroy(fence);
   lg1xx_ctx_destroy(ctx);
   destroy_and_observe(ws);
}

static void
scenario_fence_zero(void)
{
   run_fence_exports(true, NULL);
}

static void
scenario_fence_zero_fail(void)
{
   run_fence_exports(true, lg1xx_fence_export_syncobj_fd);
}

static void
scenario_fence_exports(void)
{
   run_fence_exports(false, NULL);
}

static void
scenario_fence_file_fail(void)
{
   run_fence_exports(false, lg1xx_fence_export_sync_file);
}

static void
scenario_fence_obj_fail(void)
{
   run_fence_exports(false, lg1xx_fence_export_syncobj);
}

static void
scenario_fence_fd_fail(void)
{
   run_fence_exports(false, lg1xx_fence_export_syncobj_fd);
}

#define PRIME_HANDLE (FIRST_BO_HANDLE + 63)

static struct lg1xx_bo *
import_prime(struct lg1xx_winsys *ws, int fd, uint64_t size)
{
   struct lg1xx_bo *bo = lg1xx_bo_import_fd(ws, fd);

   require_value("PRIME import", bo != NULL, 1);
   observe_expected("handle", lg1xx_bo_handle(bo), PRIME_HANDLE);
   if (size)
      observe_expected("size", lg1xx_bo_size(bo), size);
   else
      observe_expected("empty", !lg1xx_bo_size(bo), 1);
   return bo;
}

static void
scenario_prime_io(void)
{
   set_option("LG1XX_IMPORT_MAP_CHK", "0");
   struct lg1xx_winsys *ws = create_or_exit();
   const uint64_t size = 0x300010000ull;
   struct lg1xx_bo *bo = import_prime(ws, 904, size);
   struct lg1xx_bo_info info = {0};

   require_value("import query", lg1xx_bo_query_info(bo, &info), 0);
   observe_expected("query_size", info.size, size);
   observe_expected("alignment", info.alignment, 16384);
   observe_expected("domains", info.domains, 0x100000002ull);
   observe_expected("flags", info.flags, 0x200000004ull);
   observe_expected("exported", lg1xx_bo_export_fd(bo), 901);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_prime_import_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   observe_expected("failed", lg1xx_bo_import_fd(ws, -1) == NULL, 1);
   destroy_and_observe(ws);
}

static void
scenario_prime_export_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = wrap_or_exit(ws, 77);
   observe_expected("failed", lg1xx_bo_export_fd(bo) == -1, 1);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_prime_info(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = wrap_or_exit(ws, 77);
   struct lg1xx_bo *zero = wrap_or_exit(ws, 0);
   struct lg1xx_bo_info info = {0};

   observe_expected("guards",
                    lg1xx_bo_export_fd(NULL) == -1 &&
                    lg1xx_bo_export_fd(zero) == -1 &&
                    lg1xx_bo_query_info(NULL, &info) == -EINVAL &&
                    lg1xx_bo_query_info(bo, NULL) == -EINVAL &&
                    lg1xx_bo_query_info(zero, &info) == -EINVAL, 1);
   require_value("wrapped query", lg1xx_bo_query_info(bo, &info), 0);
   observe_expected("wide_size", info.size, 0x100004000ull);
   observe_expected("wide_alignment", info.alignment, 0x200000000ull);
   const struct lg1xx_bo_info seed = {
      0xa00000011ull, 0xb00000022ull, 0xc00000033ull, 0xd00000044ull,
   };
   info = seed;
   observe_expected("preserved", lg1xx_bo_query_info(bo, &info) == -EIO &&
                    info.size == seed.size && info.alignment == seed.alignment &&
                    info.domains == seed.domains && info.flags == seed.flags, 1);
   lg1xx_bo_destroy(zero);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_prime_backfill_fail(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   lg1xx_bo_destroy(import_prime(ws, 903, 0));
   destroy_and_observe(ws);
}

static void
scenario_prime_probe(void)
{
   set_option("LG1XX_IMPORT_MAP_CHK", "00");
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = import_prime(ws, 0, 65536);
   require_map_id(lg1xx_bo_map(bo), 2);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
scenario_prime_probe_fail(void)
{
   set_option("LG1XX_IMPORT_MAP_CHK", "1");
   struct lg1xx_winsys *ws = create_or_exit();
   lg1xx_bo_destroy(import_prime(ws, 903, 65536));
   destroy_and_observe(ws);
}

static void
scenario_prime_zero(void)
{
   set_option("LG1XX_IMPORT_MAP_CHK", "1");
   set_map_retry("1");
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *bo = import_prime(ws, 905, 0);

   observe_expected("cached_failed", lg1xx_bo_map(bo) == MAP_FAILED, 1);
   observe_expected("fresh_failed", lg1xx_bo_map_fresh(bo) == MAP_FAILED, 1);
   lg1xx_bo_destroy(bo);
   destroy_and_observe(ws);
}

static void
destroy_prime_pair(struct lg1xx_winsys *ws, struct lg1xx_bo *imported,
                   struct lg1xx_winsys *owner, struct lg1xx_bo *survivor,
                   uint32_t handle, uint64_t size)
{
   observe_expected("paired", imported && survivor && imported != survivor &&
                    lg1xx_bo_handle(imported) == handle &&
                    lg1xx_bo_handle(survivor) == handle &&
                    lg1xx_bo_size(imported) == 65536 &&
                    lg1xx_bo_size(survivor) == size &&
                    lg1xx_bo_winsys(imported) == ws &&
                    lg1xx_bo_winsys(survivor) == owner, 1);
   lg1xx_bo_destroy(imported);
   observe_expected("survivor", lg1xx_bo_handle(survivor), handle);
   lg1xx_bo_destroy(survivor);
   if (owner != ws)
      lg1xx_winsys_destroy(owner);
   destroy_and_observe(ws);
}

static void
scenario_prime_repeat(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *first = lg1xx_bo_import_fd(ws, 903);
   struct lg1xx_bo *second = lg1xx_bo_import_fd(ws, 903);

   destroy_prime_pair(ws, first, ws, second, PRIME_HANDLE, 65536);
}

static void
scenario_prime_self(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *created = create_map_bo(ws, 65536);
   int fd = lg1xx_bo_export_fd(created);

   require_value("PRIME export", fd, 901);
   destroy_prime_pair(ws, lg1xx_bo_import_fd(ws, fd), ws, created,
                      FIRST_BO_HANDLE, 65536);
}

static void
scenario_prime_wrap(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_bo *imported = lg1xx_bo_import_fd(ws, 903);
   struct lg1xx_bo *wrapped = wrap_or_exit(ws, PRIME_HANDLE);

   destroy_prime_pair(ws, imported, ws, wrapped, PRIME_HANDLE, 0);
}

static void
scenario_prime_dup(void)
{
   struct lg1xx_winsys *ws = create_or_exit();
   struct lg1xx_winsys *other = create_with_fd(lg1xx_winsys_fd(ws));
   struct lg1xx_bo *first = lg1xx_bo_import_fd(ws, 903);
   struct lg1xx_bo *second = lg1xx_bo_import_fd(other, 903);

   destroy_prime_pair(ws, first, other, second, PRIME_HANDLE, 65536);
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
   { "bo_lifetime", scenario_bo_lifetime },
   { "bo_close_fail", scenario_bo_lifetime },
   { "bo_create_fail", scenario_bo_create_fail },
   { "bo_metadata", scenario_bo_metadata },
   { "bo_metadata_fail", scenario_bo_metadata },
   { "bo_wait", scenario_bo_wait },
   { "bo_wait_fail", scenario_bo_wait },
   { "map_cache", scenario_map_cache },
   { "map_retry", scenario_map_retry },
   { "map_ioctl_retry", scenario_map_ioctl_retry },
   { "map_fresh_fail", scenario_map_fresh_fail },
   { "gem_va", scenario_gem_va },
   { "va_keep", scenario_va_keep },
   { "va_keep_fail", scenario_va_keep_fail },
   { "va_keep_trace", scenario_va_keep_trace },
   { "va_free", scenario_va_free },
   { "va_free_fail", scenario_va_free_fail },
   { "va_free_trace", scenario_va_free },
   { "va_free_other", scenario_va_free_other },
   { "va_drop", scenario_va_drop },
   { "va_default", scenario_va_default },
   { "va_private", scenario_va_private },
   { "va_shared", scenario_va_shared },
   { "ctx_lifetime", scenario_ctx_lifetime },
   { "ctx_free_fail", scenario_ctx_free_fail },
   { "ctx_alloc_fail", scenario_ctx_fail },
   { "ctx_fence_fail", scenario_ctx_fail },
   { "ctx_mmap_fail", scenario_ctx_mmap_fail },
   { "ctx_cpu_fail", scenario_ctx_cpu_fail },
   { "ctx_gfx_fail", scenario_ctx_fail },
   { "ctx_gfx_map_fail", scenario_ctx_gfx_map_fail },
   { "ctx_dma_fail", scenario_ctx_dma_fail },
   { "ctx_dma_map_fail", scenario_ctx_dma_map_fail },
   { "ctx_exhausted", scenario_ctx_exhausted },
   { "ctx_list", scenario_ctx_list },
   { "ctx_list_retry", scenario_ctx_list_retry },
   { "ctx_list_destroy_fail", scenario_ctx_list_destroy_fail },
   { "cs_ring", scenario_cs_ring },
   { "cs_bos", scenario_cs_bos },
   { "cs_create_retry", scenario_cs_create_retry },
   { "cs_dma_retry", scenario_cs_dma_retry },
   { "submit_null_ctx", scenario_submit_null_ctx },
   { "submit_live", scenario_submit_live },
   { "cs_flush", scenario_cs_flush },
   { "submit_sync", scenario_submit_sync },
   { "submit_capacity", scenario_submit_capacity },
   { "submit_update_fail", scenario_submit_update_fail },
   { "cs_submit_fail", scenario_cs_submit_fail },
   { "fence_wait", scenario_fence_wait },
   { "last_submit", scenario_last_submit },
   { "sync_binary", scenario_sync_binary },
   { "sync_synthetic", scenario_sync_synthetic },
   { "sync_create_fail", scenario_sync_signalled_fail },
   { "sync_export_fail", scenario_sync_signalled_fail },
   { "sync_destroy_fail", scenario_sync_destroy_fail },
   { "sync_import_invalid", scenario_sync_import_invalid },
   { "fence_zero", scenario_fence_zero },
   { "fence_zero_fail", scenario_fence_zero_fail },
   { "fence_zero_create_fail", scenario_fence_zero_fail },
   { "fence_exports", scenario_fence_exports },
   { "fence_file_fail", scenario_fence_file_fail },
   { "fence_obj_fail", scenario_fence_obj_fail },
   { "fence_fd_fail", scenario_fence_fd_fail },
   { "prime_io", scenario_prime_io },
   { "prime_import_fail", scenario_prime_import_fail },
   { "prime_export_fail", scenario_prime_export_fail },
   { "prime_info", scenario_prime_info },
   { "prime_backfill_fail", scenario_prime_backfill_fail },
   { "prime_probe", scenario_prime_probe },
   { "prime_probe_fail", scenario_prime_probe_fail },
   { "prime_zero", scenario_prime_zero },
   { "prime_repeat", scenario_prime_repeat },
   { "prime_self", scenario_prime_self },
   { "prime_wrap", scenario_prime_wrap },
   { "prime_dup", scenario_prime_dup },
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
