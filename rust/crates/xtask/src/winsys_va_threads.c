#include <pthread.h>
#include <sched.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "lg1xx_winsys.h"
#include "winsys_fake_kernel.h"

static struct lg1xx_winsys *ws;
static struct lg1xx_bo *bos[WORKERS];
static uint64_t slots[WORKERS];
static pthread_barrier_t barrier;
static pthread_mutex_t control = PTHREAD_MUTEX_INITIALIZER;
static bool locked;
static bool ordered;
static unsigned turns;

static void
require(bool ok, const char *what)
{
   if (!ok) {
      fprintf(stderr, "winsys-va: %s\n", what);
      _Exit(2);
   }
}

static void
sync_workers(void)
{
   int rc = pthread_barrier_wait(&barrier);
   require(rc == 0 || rc == PTHREAD_BARRIER_SERIAL_THREAD, "barrier wait");
}

/* ThreadSanitizer takes no ordering from a relaxed atomic (the mo_relaxed and
 * IsAcquireOrder tests in GCC's libsanitizer/tsan/tsan_interface_atomic.cpp), so in
 * ordered mode it reports the race although the calls never overlap. */
static void
begin_va_call(unsigned index)
{
   if (locked)
      require(!pthread_mutex_lock(&control), "lock before a VA call");
   while (ordered && __atomic_load_n(&turns, __ATOMIC_RELAXED) % WORKERS != index)
      sched_yield();
}

static void
end_va_call(void)
{
   if (ordered)
      __atomic_fetch_add(&turns, 1, __ATOMIC_RELAXED);
   if (locked)
      require(!pthread_mutex_unlock(&control), "unlock after a VA call");
}

static void *
worker(void *arg)
{
   unsigned index = *(unsigned *)arg;

   sync_workers();
   for (unsigned round = 0; round < ROUNDS; round++) {
      begin_va_call(index);
      uint64_t va = lg1xx_winsys_va_alloc(ws, VA_ALIGNMENT_ANSWER);
      end_va_call();
      slots[index] = va;
      sync_workers();

      uint64_t offset = va - HIGH_VA_OFFSET_ANSWER;
      require(offset < WORKERS * VA_ALIGNMENT_ANSWER &&
              offset % VA_ALIGNMENT_ANSWER == 0, "invalid VA allocation");
      for (unsigned i = 0; i < WORKERS; i++)
         require(i == index || slots[i] != va, "duplicate VA allocation");

      struct lg1xx_bo *bo = bos[offset / VA_ALIGNMENT_ANSWER];
      require(lg1xx_bo_va_map(bo, va, 0, VA_ALIGNMENT_ANSWER, 3) == va &&
              lg1xx_bo_va(bo) == va, "VA map");
      sync_workers();

      begin_va_call(index);
      lg1xx_bo_va_unmap(bo, va);
      end_va_call();
      require(lg1xx_bo_va(bo) == 0, "VA unmap");
      sync_workers();
   }
   return NULL;
}

int
main(int argc, char **argv)
{
   pthread_t threads[WORKERS];
   unsigned indices[WORKERS];

   alarm(30);
   locked = argc == 2 && !strcmp(argv[1], "locked");
   ordered = argc == 2 && !strcmp(argv[1], "ordered");
   require(argc == 2 && (locked || ordered || !strcmp(argv[1], "concurrent")),
           "expected locked, ordered or concurrent");
   require(!setenv("LG1XX_VA_FREE", "1", 1), "set LG1XX_VA_FREE");
   int fd = fake_kernel_open();
   ws = lg1xx_winsys_create(fd);
   require(ws != NULL, "create winsys");
   for (unsigned i = 0; i < WORKERS; i++) {
      bos[i] = lg1xx_bo_create(ws, VA_ALIGNMENT_ANSWER, 0, 4, 0);
      require(bos[i] != NULL, "create BO");
   }

   require(!pthread_barrier_init(&barrier, NULL, WORKERS), "barrier init");
   for (unsigned i = 0; i < WORKERS; i++) {
      indices[i] = i;
      require(!pthread_create(&threads[i], NULL, worker, &indices[i]),
              "create worker");
   }
   for (unsigned i = 0; i < WORKERS; i++)
      require(!pthread_join(threads[i], NULL), "join worker");
   require(!pthread_barrier_destroy(&barrier), "barrier destroy");

   require(lg1xx_winsys_va_reserve(ws, HIGH_VA_OFFSET_ANSWER,
                                   WORKERS * VA_ALIGNMENT_ANSWER) ==
           HIGH_VA_OFFSET_ANSWER, "VA span still occupied");
   for (unsigned i = 0; i < WORKERS; i++)
      lg1xx_bo_destroy(bos[i]);
   lg1xx_winsys_destroy(ws);
   require(!close(fd), "close fake fd");
   return 0;
}
