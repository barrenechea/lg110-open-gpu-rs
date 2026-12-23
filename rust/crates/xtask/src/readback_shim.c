#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <unistd.h>

static void record_dbar(int hint);
static int record_msync(const void *start, size_t length, int flags);
static int record_usleep(useconds_t usec);

#define __builtin_loongarch_dbar(hint) record_dbar(hint)
#define msync(start, length, flags) record_msync(start, length, flags)
#define usleep(usec) record_usleep(usec)
#include DEFINITIONS
#undef __builtin_loongarch_dbar
#undef msync
#undef usleep

#define FRAME_BYTES (1ull << 34)
#define PAGE 4096u
#define CLEAR 0xff336699u
#define ARRAY_LEN(array) (sizeof(array) / sizeof((array)[0]))

struct lg1xx_bo {
   uint64_t size;
};

enum entry { READ, SENTINEL, GATED };

struct scene {
   enum entry entry;
   unsigned deadline, poll;
   uint32_t sentinel;
   const char *gate, *sentinel_opt;
   const char *off, *n;
   bool null_bo, null_out, map_fails, fence_fails;
   unsigned change_after;
   uint64_t change_at;
   uint32_t change_to;
};

static uint32_t *frame;
static const struct scene *scene;
static unsigned sleeps;

static void
record_dbar(int hint)
{
   printf("dbar %d\n", hint);
}

static int
record_msync(const void *start, size_t length, int flags)
{
   printf("msync %td %zu %d\n", (const char *)start - (const char *)frame, length,
          flags == (MS_SYNC | MS_INVALIDATE));
   return 0;
}

static int
record_usleep(useconds_t usec)
{
   printf("usleep %u\n", usec);
   if (++sleeps == scene->change_after)
      frame[scene->change_at] = scene->change_to;
   return 0;
}

int64_t
os_time_get_nano(void)
{
   return 42000000123;
}

bool
lg1xx_fence_wait(struct lg1xx_fence *fence, uint64_t deadline)
{
   printf("fence %d %" PRIu64 "\n", fence != NULL, deadline);
   return !scene->fence_fails;
}

void *
lg1xx_bo_map(struct lg1xx_bo *bo)
{
   printf("map %d\n", bo != NULL);
   return scene->map_fails ? MAP_FAILED : frame;
}

uint64_t
lg1xx_bo_size(struct lg1xx_bo *bo)
{
   return bo->size;
}

static void
set_option(const char *name, const char *value)
{
   if (value ? setenv(name, value, 1) : unsetenv(name))
      exit(2);
}

static void
run(const char *name, uint64_t bo_size, const struct scene *next)
{
   static int fence;
   struct lg1xx_bo bo = { bo_size };
   struct lg1xx_bo *target = next->null_bo ? NULL : &bo;
   struct lg1xx_cb_read_result result = { 9, 9, 9, true, true };
   struct lg1xx_cb_read_result *out = next->null_out ? NULL : &result;
   struct lg1xx_fence *wait = (struct lg1xx_fence *)&fence;
   bool ok;

   scene = next;
   sleeps = 0;
   printf("case %s\n", name);
   set_option("LG1XX_CB_READ_OFF", next->off);
   set_option("LG1XX_CB_READ_N", next->n);
   switch (next->entry) {
   case READ:
      ok = lg1xx_cb_read(target, wait, next->deadline, next->poll, out);
      break;
   case SENTINEL:
      ok = lg1xx_cb_read_sentinel(target, wait, next->deadline, next->poll, next->sentinel, out);
      break;
   default:
      ok = lg1xx_cb_read_gated(target, wait, next->deadline, next->poll, next->gate,
                               next->sentinel_opt, next->sentinel, out);
   }
   printf("result %d %u %u %u %d %d\n", ok, result.nonzero, result.total, result.elapsed_ms,
          result.fence_ok, result.settled);
}

static void
fill(uint64_t at, uint32_t count, uint32_t value)
{
   for (uint32_t i = 0; i < count; i++)
      frame[at + i] = value;
}

static void
full_frame(void)
{
   const uint32_t last = LG1XX_CB_DWORDS - 1;
   const struct {
      const char *name;
      uint64_t zero_at;
      struct scene scene;
   } cases[] = {
      { "settles on pass 1", last + 1, { .deadline = 1000, .poll = 200 } },
      { "settles on pass 3", 5, { .deadline = 1000, .poll = 200, .change_after = 2,
                                  .change_at = 5, .change_to = 1 } },
      { "times out", 5, { .deadline = 1000, .poll = 300 } },
      { "zero at the first word", 0, { .deadline = 1, .poll = 1 } },
      { "zero at the last word", last, { .deadline = 1, .poll = 1 } },
      { "deadline 0", last + 1, { .poll = 200 } },
      { "poll 0", 5, { .deadline = 1, .change_after = 2, .change_at = 5, .change_to = 1 } },
      { "sleep wraps", 5, { .deadline = 4294968, .poll = 4294968 } },
      { "elapsed time wraps", 5, { .deadline = UINT32_MAX, .poll = 0x80000000, .change_after = 2,
                                   .change_at = 5, .change_to = 1 } },
      { "failed fence", last + 1, { .deadline = 1000, .poll = 200, .fence_fails = true } },
      { "NULL BO", last + 1, { .deadline = 1000, .poll = 200, .null_bo = true } },
      { "failed map", last + 1, { .deadline = 1000, .poll = 200, .map_fails = true } },
      { "NULL out", 5, { .deadline = 1000, .poll = 300, .null_out = true } },
   };

   for (size_t i = 0; i < ARRAY_LEN(cases); i++) {
      fill(0, LG1XX_CB_DWORDS + 1, 0x81828384);
      frame[cases[i].zero_at] = 0;
      run(cases[i].name, FRAME_BYTES, &cases[i].scene);
   }
}

static void
sentinel(void)
{
   const struct {
      const char *name;
      uint32_t base, first;
      struct scene scene;
   } cases[] = {
      { "present and covered", CLEAR, 7, { .sentinel = CLEAR } },
      { "nothing covered", CLEAR, CLEAR, { .sentinel = CLEAR } },
      { "fully covered", 7, 7, { .sentinel = CLEAR } },
      { "fully covered by zeros and one word", 0, 7, { .sentinel = CLEAR } },
      { "fully covered by zeros", 0, 0, { .sentinel = CLEAR } },
      { "alpha 0 words over the clear", CLEAR, 0, { .sentinel = CLEAR } },
      { "sentinel 0 and an empty frame", 0, 0, { .sentinel = 0 } },
      { "sentinel 0 and one word", 0, 7, { .sentinel = 0 } },
      { "settles on pass 2", CLEAR, CLEAR, { .sentinel = CLEAR, .change_after = 1,
                                             .change_at = 65535, .change_to = 3 } },
   };

   for (size_t i = 0; i < ARRAY_LEN(cases); i++) {
      struct scene next = cases[i].scene;

      next.entry = SENTINEL;
      next.deadline = 1000;
      next.poll = 400;
      fill(0, LG1XX_CB_DWORDS, cases[i].base);
      frame[0] = cases[i].first;
      run(cases[i].name, FRAME_BYTES, &next);
   }
}

static void
gated(void)
{
   static const char *const gates[] = { NULL, "", "0", "1" };
   static const char *const sentinel_opts[] = { NULL, "0", "1" };
   struct scene next = { .entry = GATED, .deadline = 700, .poll = 400, .sentinel = CLEAR };

   fill(0, LG1XX_CB_DWORDS, CLEAR);
   frame[9] = 0;
   for (size_t i = 0; i < ARRAY_LEN(gates); i++) {
      for (size_t j = 0; j < ARRAY_LEN(sentinel_opts); j++) {
         next.gate = gates[i];
         next.sentinel_opt = sentinel_opts[j];
         run("gated", FRAME_BYTES, &next);
      }
   }
   next.sentinel_opt = NULL;
   for (int on = 0; on < 2; on++) {
      next.gate = on ? "1" : "0";
      next.null_bo = true;
      run("gated with a NULL BO", FRAME_BYTES, &next);
      next.null_bo = false;
      next.null_out = true;
      run("gated with a NULL out", FRAME_BYTES, &next);
      next.null_out = false;
      next.fence_fails = true;
      run("gated with a failed fence", FRAME_BYTES, &next);
      next.fence_fails = false;
   }
}

static void
region(void)
{
   const struct {
      const char *name;
      uint64_t at;
      uint32_t count;
      uint64_t zero_at;
      struct scene scene;
   } cases[] = {
      { "N unset", 5000, 65536, 5000 + 65536, { .off = "5000" } },
      { "N empty", 5000, 65536, 4999, { .off = "0x1388", .n = "" } },
      { "N invalid", 5000, 65536, 5000 + 65535, { .off = "5000", .n = "16x" } },
      { "N 0", 5000, 1, 5001, { .off = "5000", .n = "0" } },
      { "N 1", 5000, 1, 5001, { .off = "5000", .n = "1" } },
      { "N odd", 70001, 15, 70016, { .off = "70001", .n = "15" } },
      { "zero at the last word", 70001, 15, 70015, { .off = "70001", .n = "15" } },
      { "page aligned", 2048, 1024, 3072, { .off = "2048", .n = "1024" } },
      { "end of the index space", 0xfffffff0, 16, 0xffffffef,
        { .off = "4294967280", .n = "16" } },
      { "settles on pass 2", 5000, 16, 5007,
        { .off = "5000", .n = "16", .change_after = 1, .change_at = 5007, .change_to = 1 } },
      { "ignores the sentinel", 5000, 16, 5007,
        { .off = "5000", .n = "16", .entry = SENTINEL, .sentinel = 7 } },
      { "NULL out", 5000, 16, 5016, { .off = "5000", .n = "16", .null_out = true } },
      { "empty offset", 0, 65536, 65536, { .off = "", .n = "16" } },
      { "invalid offset", 0, 65536, 65536, { .off = "12 ", .n = "16" } },
      { "no offset", 0, 65536, 65536, { .n = "16" } },
   };

   for (size_t i = 0; i < ARRAY_LEN(cases); i++) {
      struct scene next = cases[i].scene;

      next.deadline = 1000;
      next.poll = 400;
      for (uint32_t j = 0; j < cases[i].count; j++)
         frame[cases[i].at + j] = 0x81828384 + j;
      if (next.entry == SENTINEL)
         frame[cases[i].at] = 7;
      frame[cases[i].zero_at] = 0;
      run(cases[i].name, FRAME_BYTES, &next);
   }
}

static void
parser(void)
{
   static const char *const inputs[] = { PARSER_INPUTS };

   for (size_t i = 0; i < ARRAY_LEN(inputs); i++) {
      const struct scene as_offset = { .poll = 1, .off = inputs[i], .n = "1" };
      const struct scene as_count = { .poll = 1, .off = "0", .n = inputs[i] };

      run("parser offset", FRAME_BYTES, &as_offset);
      run("parser count", FRAME_BYTES, &as_count);
   }
}

static int
bounds(size_t number)
{
   const struct {
      uint64_t size;
      uint32_t last;
      struct scene scene;
   } cases[] = {
      { 16384, 7, { 0 } },
      { 16384, 0, { 0 } },
      { 16384, 7, { .entry = SENTINEL, .sentinel = CLEAR } },
      { 16384, 7, { .off = "4000" } },
      { 16384, 7, { .off = "100", .n = "0xffffffff" } },
      { 16384, 7, { .off = "4096" } },
      { 16384, 7, { .off = "4097", .n = "1" } },
      { 3, 7, { 0 } },
   };

   _Static_assert(ARRAY_LEN(cases) == BOUNDS_CASES, "bounds cases");
   if (number >= ARRAY_LEN(cases))
      return 2;

   struct scene next = cases[number].scene;
   const uint64_t end = (cases[number].size + PAGE - 1) / PAGE * PAGE;

   next.deadline = 1;
   next.poll = 1;
   fill(0, end / 4, 7);
   frame[end / 4 - 1] = cases[number].last;
   if (mprotect((char *)frame + end, PAGE, PROT_NONE))
      return 2;
   run("bounds", cases[number].size, &next);
   return 0;
}

int
main(int argc, char **argv)
{
   static const char *const gates[] = { NULL, "", "0", "01", "false", " ", "1" };

   if (prctl(PR_SET_DUMPABLE, 0) || dup2(STDOUT_FILENO, STDERR_FILENO) < 0 ||
       setvbuf(stdout, NULL, _IONBF, 0) || sysconf(_SC_PAGESIZE) != PAGE)
      return 2;
   frame = mmap(NULL, FRAME_BYTES, PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
   if (frame == MAP_FAILED)
      return 2;
   if (argc == 2)
      return bounds(strtoul(argv[1], NULL, 10));
   for (size_t i = 0; i < ARRAY_LEN(gates); i++)
      printf("case gate %zu\nresult %d\n", i, lg1xx_cb_gate_on(gates[i]));
   full_frame();
   sentinel();
   gated();
   region();
   parser();
   return 0;
}
