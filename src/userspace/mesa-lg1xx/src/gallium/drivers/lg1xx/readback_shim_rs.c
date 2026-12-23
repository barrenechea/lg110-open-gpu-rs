/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 */

#include "lg1xx_readback.h"

#include "lg1xx/drm/lg1xx_winsys.h"
#include "lg1xx_rs.h"
#include "util/macros.h"
#include "util/os_time.h"

#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

bool
lg1xx_cb_gate_on(const char *opt)
{
   return lg1xx_rs_cb_gate_on(opt);
}

static bool
wait_fence(struct lg1xx_fence *fence, unsigned deadline_ms)
{
   return lg1xx_fence_wait(fence, (uint64_t)os_time_get_nano() +
                                     (uint64_t)deadline_ms * 1000000ull);
}

static bool
store_result(struct lg1xx_cb_read_result *out, struct lg1xx_cb_read_result result)
{
   if (out)
      *out = result;
   return result.settled;
}

static struct lg1xx_rs_cb_scan
poll_range(uint32_t *map, uint32_t off, uint32_t count, bool use_sentinel,
           uint32_t sentinel, unsigned deadline_ms, unsigned poll_ms,
           struct lg1xx_cb_read_result *result)
{
   /* msync needs a page aligned address. The kernel driver has no fsync, so the
    * call fails with EINVAL anyway (readback-msync in rust/PARITY.tsv). */
   const size_t page_mask = (size_t)sysconf(_SC_PAGESIZE) - 1;
   const size_t start = ((size_t)off * 4) & ~page_mask;
   const size_t end = (((size_t)off + count) * 4 + page_mask) & ~page_mask;
   struct lg1xx_rs_cb_scan scan = { 0 };
   unsigned t;

   for (t = 0; t < deadline_ms; t += poll_ms) {
      msync((char *)map + start, end - start, MS_SYNC | MS_INVALIDATE);
      scan = lg1xx_rs_cb_scan(map + off, count, use_sentinel, sentinel);
      if (scan.settled)
         break;
      usleep((useconds_t)poll_ms * 1000);
   }
   result->nonzero = scan.nonzero;
   result->total = count;
   result->elapsed_ms = t;
   result->settled = scan.settled;
   return scan;
}

static void
read_region(uint32_t *map, uint64_t words, uint32_t off, unsigned deadline_ms,
            unsigned poll_ms, struct lg1xx_cb_read_result *result)
{
   uint32_t n = LG1XX_CB_DWORDS;

   lg1xx_rs_cb_read_parse_dw(getenv("LG1XX_CB_READ_N"), &n);
   n = MIN2(MAX2(n, 1), words - off);
   poll_range(map, off, n, false, 0, deadline_ms, poll_ms, result);

   const uint32_t center = off + n / 2;
   const uint32_t last = off + n - 1;
   const uint32_t px0 = map[off];

   printf("[cb-read] 区域 off=%u n=%u 非零=%u/%u (t=%ums)\n",
          off, n, result->nonzero, n, result->elapsed_ms);
   printf("[cb-read] 区域 px0=0x%08x bytes=[%u,%u,%u,%u] off=%u\n",
          px0, px0 & 0xff, (px0 >> 8) & 0xff, (px0 >> 16) & 0xff, px0 >> 24, off);
   printf("[cb-read] 区域 左上=0x%08x 中心=0x%08x 右下=0x%08x (off=%u/%u/%u)\n",
          px0, map[center], map[last], off, center, last);
}

static struct lg1xx_cb_read_result
read_cb(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence, unsigned deadline_ms,
        unsigned poll_ms, bool use_sentinel, uint32_t sentinel)
{
   struct lg1xx_cb_read_result result = {
      .fence_ok = wait_fence(fence, deadline_ms),
   };

   if (!cb_bo)
      return result;

   /* Keep the pixel reads behind the fence wait. */
   __builtin_loongarch_dbar(0);

   uint32_t *map = lg1xx_bo_map(cb_bo);
   const uint64_t words = lg1xx_bo_size(cb_bo) / 4;

   if (map == MAP_FAILED || words == 0)
      return result;

   const char *off_text = getenv("LG1XX_CB_READ_OFF");
   uint32_t off;

   if (lg1xx_rs_cb_read_parse_dw(off_text, &off)) {
      if (off < words) {
         read_region(map, words, off, deadline_ms, poll_ms, &result);
         return result;
      }
      fprintf(stderr, "[cb-read] LG1XX_CB_READ_OFF=%u 超出 CB BO（共 %llu dword），"
              "回落默认全帧\n", off, (unsigned long long)words);
   } else if (off_text && off_text[0]) {
      fprintf(stderr, "[cb-read] LG1XX_CB_READ_OFF=%s 非法"
              "（需十进制或 0x 十六进制 dword 偏移），回落默认全帧\n", off_text);
   }

   const uint32_t count = MIN2(words, LG1XX_CB_DWORDS);
   const struct lg1xx_rs_cb_scan scan =
      poll_range(map, 0, count, use_sentinel, sentinel, deadline_ms, poll_ms, &result);
   const uint32_t px0 = map[0];

   printf("[cb-read] 全帧 非零=%u/%u (t=%ums)\n", scan.nonzero, count, result.elapsed_ms);
   if (use_sentinel)
      printf("[cb-read] sentinel=0x%08x nsent=%u covered=%u settled=%d\n",
             sentinel, scan.nsent, scan.covered, scan.settled);
   printf("[cb-read] px0=0x%08x bytes=[%u,%u,%u,%u]\n",
          px0, px0 & 0xff, (px0 >> 8) & 0xff, (px0 >> 16) & 0xff, px0 >> 24);
   return result;
}

bool
lg1xx_cb_read(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence,
              unsigned deadline_ms, unsigned poll_ms,
              struct lg1xx_cb_read_result *out)
{
   return store_result(out, read_cb(cb_bo, fence, deadline_ms, poll_ms, false, 0));
}

bool
lg1xx_cb_read_sentinel(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence,
                       unsigned deadline_ms, unsigned poll_ms,
                       uint32_t sentinel,
                       struct lg1xx_cb_read_result *out)
{
   return store_result(out, read_cb(cb_bo, fence, deadline_ms, poll_ms, true, sentinel));
}

bool
lg1xx_cb_read_gated(struct lg1xx_bo *cb_bo, struct lg1xx_fence *fence,
                    unsigned deadline_ms, unsigned poll_ms,
                    const char *gate_opt, const char *sentinel_opt,
                    uint32_t sentinel,
                    struct lg1xx_cb_read_result *out)
{
   if (!lg1xx_cb_gate_on(gate_opt)) {
      return store_result(out, (struct lg1xx_cb_read_result){
                                  .total = LG1XX_CB_DWORDS,
                                  .fence_ok = wait_fence(fence, deadline_ms),
                                  .settled = true,
                               });
   }
   return store_result(out, read_cb(cb_bo, fence, deadline_ms, poll_ms,
                                    lg1xx_cb_gate_on(sentinel_opt), sentinel));
}
