#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <unistd.h>

#include DEFINITIONS

#define ARENA_BYTES 65536u
#define VA 0x312340000ull
#define ARRAY_LEN(array) (sizeof(array) / sizeof((array)[0]))

enum step { NONE, BO_CREATE, BO_MAP, VA_MAP };

static uint8_t *memory;
static enum step failing;

struct lg1xx_bo *
lg1xx_bo_create(struct lg1xx_winsys *ws, uint64_t size, uint64_t alignment,
                uint64_t domains, uint64_t flags)
{
   printf("bo_create %d %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 "\n", ws != NULL, size,
          alignment, domains, flags);
   return failing == BO_CREATE ? NULL : (struct lg1xx_bo *)memory;
}

void
lg1xx_bo_destroy(struct lg1xx_bo *bo)
{
   printf("bo_destroy %d\n", (uint8_t *)bo == memory);
}

void *
lg1xx_bo_map(struct lg1xx_bo *bo)
{
   printf("bo_map %d\n", (uint8_t *)bo == memory);
   return failing == BO_MAP ? MAP_FAILED : memory;
}

void
lg1xx_bo_unmap(struct lg1xx_bo *bo)
{
   printf("bo_unmap %d\n", (uint8_t *)bo == memory);
}

uint64_t
lg1xx_winsys_va_alloc(struct lg1xx_winsys *ws, uint64_t size)
{
   printf("va_alloc %d %" PRIu64 "\n", ws != NULL, size);
   return VA;
}

uint64_t
lg1xx_bo_va_map(struct lg1xx_bo *bo, uint64_t va, uint64_t offset, uint64_t size,
                uint32_t flags)
{
   printf("va_map %d %#" PRIx64 " %" PRIu64 " %" PRIu64 " %#x\n", (uint8_t *)bo == memory,
          va, offset, size, flags);
   return failing == VA_MAP ? 0 : va;
}

void
lg1xx_bo_va_unmap(struct lg1xx_bo *bo, uint64_t va)
{
   printf("va_unmap %d %#" PRIx64 "\n", (uint8_t *)bo == memory, va);
}

static uint32_t
word(uint32_t offset)
{
   return ((const uint32_t *)memory)[offset / 4];
}

static bool
filled_with(uint8_t value)
{
   for (size_t i = 0; i < ARENA_BYTES; i++) {
      if (memory[i] != value)
         return false;
   }
   return true;
}

static void
life(void)
{
   struct lg1xx_winsys *ws = (struct lg1xx_winsys *)&failing;

   for (failing = NONE; failing <= VA_MAP; failing++) {
      printf("case life %d\n", failing);
      memset(memory, 0xa5, ARENA_BYTES);
      struct lg1xx_arena *arena = lg1xx_arena_create(ws, ARENA_BYTES);

      printf("created %d zeroed %d\n", arena != NULL, filled_with(0));
      if (arena) {
         printf("fields %d %d %#" PRIx64 " %" PRIu64 "\n", arena->ws == ws,
                arena->map == memory, arena->va, arena->size);
         printf("va %#" PRIx64 " bo %d\n", lg1xx_arena_va(arena),
                (uint8_t *)lg1xx_arena_bo(arena) == memory);
      }
      lg1xx_arena_destroy(arena);
   }
   failing = NONE;
}

static void
write_attributes(struct lg1xx_arena *arena, unsigned count)
{
   uint64_t base[32];
   uint32_t words[32];

   for (unsigned i = 0; i < ARRAY_LEN(base); i++) {
      base[i] = 0x100001000ull * (i + 1);
      words[i] = i + 1;
   }
   lg1xx_arena_write_vbo_descs(arena, base, words, words, words, count);
}

static void
set_option(const char *name, const char *value)
{
   if (value ? setenv(name, value, 1) : unsetenv(name))
      exit(2);
}

static void
options(struct lg1xx_arena *arena)
{
   static const char *const values[] = { NULL, "", "0", "1", "0x", "yes" };
   const unsigned n = ARRAY_LEN(values);

   for (unsigned i = 0; i < n * n * n; i++) {
      printf("case options %u\n", i);
      set_option("LG1XX_VS_SRD_SGPR_ALLATTR", values[i / n / n]);
      set_option("LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY", values[i / n % n]);
      set_option("LG1XX_VS_SRD_ALLATTR_SGPR_ONLY", values[i % n]);
      memset(memory, 0, ARENA_BYTES);
      write_attributes(arena, 4);
      printf("chain %d %d\n", word(0x1730) != 0, word(0x2b30) != 0);
   }
   set_option("LG1XX_VS_SRD_SGPR_ALLATTR", NULL);
   set_option("LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY", NULL);
   set_option("LG1XX_VS_SRD_ALLATTR_SGPR_ONLY", NULL);
}

static void
warning(struct lg1xx_arena *arena)
{
   static const unsigned counts[] = { 8, 9, 9, 32 };

   for (unsigned i = 0; i < ARRAY_LEN(counts); i++) {
      printf("case warning %u\n", counts[i]);
      write_attributes(arena, counts[i]);
   }
}

static uint64_t
write_shader(struct lg1xx_arena *arena, uint32_t offset, uint32_t size)
{
   uint32_t *code = malloc(size);

   if (!code)
      exit(2);
   for (uint32_t i = 0; i < size / 4; i++)
      code[i] = i + 1;
   const struct lg1xx_shader shader = {
      .code = code,
      .code_size = size,
      .num_dwords = size / 4,
   };
   const uint64_t va = lg1xx_arena_write_shader(arena, offset, &shader);

   free(code);
   return va;
}

static void
largest_shader(struct lg1xx_arena *arena, uint32_t offset)
{
   printf("case fit %#x\n", offset);
   memset(memory, 0, ARENA_BYTES);
   printf("va %#" PRIx64, write_shader(arena, offset, ARENA_BYTES - offset));
   printf(" before %u first %u last %u\n", word(offset - 4), word(offset),
          word(ARENA_BYTES - 4));
}

int
main(int argc, char **argv)
{
   const size_t page = sysconf(_SC_PAGESIZE);

   if (argc != 2 || dup2(STDOUT_FILENO, STDERR_FILENO) < 0 || setvbuf(stdout, NULL, _IONBF, 0))
      return 2;
   memory = mmap(NULL, ARENA_BYTES + page, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
   if (memory == MAP_FAILED || mprotect(memory + ARENA_BYTES, page, PROT_NONE))
      return 2;
   struct lg1xx_arena arena = { .map = memory, .va = VA, .size = ARENA_BYTES };

   if (strcmp(argv[1], "calls") == 0) {
      life();
      options(&arena);
      warning(&arena);
      largest_shader(&arena, LG1XX_ARENA_FS_OFFSET);
      largest_shader(&arena, LG1XX_ARENA_VS_OFFSET);
      return 0;
   }
   if (strcmp(argv[1], "gate-off") == 0) {
      printf("case warning with the gate off\n");
      set_option("LG1XX_VS_SRD_SGPR_ALLATTR", "0");
      write_attributes(&arena, 9);
      return 0;
   }
   /* The expected crash of the C reference must not leave a core dump. */
   if (prctl(PR_SET_DUMPABLE, 0))
      return 2;
   const uint32_t offset = strtoul(argv[1], NULL, 10);

   memset(memory, 0xa5, ARENA_BYTES);
   const uint64_t va = write_shader(&arena, offset, ARENA_BYTES - offset + 4);

   printf("va %#" PRIx64 " untouched %d\n", va, filled_with(0xa5));
   return 0;
}
