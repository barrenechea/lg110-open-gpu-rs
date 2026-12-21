#define RECORD_ENV ""
#define FAULT_ENV ""
#define ioctl records_ioctl
#define clock_gettime records_clock_gettime
#define __real_mmap64 mmap64
#define __real_munmap munmap
#include "winsys_fake_kernel.c"

#ifndef WINSYS_LIBFUZZER
static bool seen[2][3][3][4];
static unsigned checked;
#endif

static void
check_record(const char *op, const char *expected, int len)
{
   if (len < 0 || (size_t)len >= sizeof(line_buf) || line_len != (size_t)len ||
       memcmp(line_buf, expected, line_len))
      fail(op, " record mismatch");
   line_len = 0;
   line_buf[0] = 0;
#ifndef WINSYS_LIBFUZZER
   checked++;
#endif
}

static void
sync_text(char *dst, size_t room, const char *prefix, unsigned count,
          const uint32_t *handles)
{
   dst[0] = 0;
   if (!count)
      return;
   int n = snprintf(dst, room, " %s:%u:%u", prefix, count, handles[0]);
   for (unsigned i = 1; i < count; i++) {
      if (n < 0 || (size_t)n >= room)
         fail("CS sync text overflow", "");
      dst += n;
      room -= n;
      n = snprintf(dst, room, ",%u", handles[i]);
   }
   if (n < 0 || (size_t)n >= room)
      fail("CS sync text overflow", "");
}

#define INPUT_SIZE 31

int
LLVMFuzzerTestOneInput(const uint8_t *data, size_t size)
{
   uint8_t bytes[INPUT_SIZE] = {0};
   if (size)
      memcpy(bytes, data, size < sizeof(bytes) ? size : sizeof(bytes));
   capture_record = true;
   wait_successes = 0;

   unsigned nin = bytes[0] % 3, nout = bytes[1] % 4;
   unsigned ip = bytes[2] % 2 ? LOONGGPU_HW_IP_DMA : LOONGGPU_HW_IP_GFX;
   unsigned what = bytes[3] % 3;
   unsigned ctx = 1u + bytes[4], list = 301u + bytes[5];
   uint32_t in[] = {1000u + bytes[6], 2000u + bytes[7]};
   uint32_t out[] = {3000u + bytes[8], 4000u + bytes[9], 5000u + bytes[10]};
   unsigned handle = 6000u + bytes[11], offset = 8u * bytes[12];
   unsigned long long va = HIGH_VA_OFFSET_ANSWER + VA_ALIGNMENT_ANSWER * bytes[13];
   unsigned length = 32u * (1u + bytes[14]);
   unsigned long long seq, timeout;
   memcpy(&seq, bytes + 15, sizeof(seq));
   memcpy(&timeout, bytes + 23, sizeof(timeout));
   seq |= 1ULL << 32;

   struct drm_loonggpu_cs_chunk_ib ib = {
      .va_start = va, .ib_bytes = length, .ip_type = ip,
   };
   struct drm_loonggpu_cs_chunk_fence fence = {handle, offset};
   struct drm_loonggpu_cs_chunk chunks[4] = {
      {LOONGGPU_CHUNK_ID_IB, sizeof(ib) / 4, (uintptr_t)&ib},
      {LOONGGPU_CHUNK_ID_FENCE, sizeof(fence) / 4, (uintptr_t)&fence},
   };
   unsigned count = 2;
   if (nin)
      chunks[count++] = (struct drm_loonggpu_cs_chunk){
         LOONGGPU_CHUNK_ID_SYNCOBJ_IN, nin, (uintptr_t)in};
   if (nout)
      chunks[count++] = (struct drm_loonggpu_cs_chunk){
         LOONGGPU_CHUNK_ID_SYNCOBJ_OUT, nout, (uintptr_t)out};
   uint64_t ptrs[4];
   for (unsigned i = 0; i < count; i++)
      ptrs[i] = (uintptr_t)&chunks[i];
   union drm_loonggpu_cs cs = {.in = {
      .ctx_id = ctx, .bo_list_handle = list, .num_chunks = count,
      .chunks = (uintptr_t)ptrs,
   }};
   char expected[sizeof(line_buf)], inputs[64], outputs[64];
   sync_text(inputs, sizeof(inputs), "in=4", nin, in);
   sync_text(outputs, sizeof(outputs), "out_sync=5", nout, out);
   int len = snprintf(expected, sizeof(expected),
                      "ioctl CS fd=orig ctx=%u list=%u n=%u pad=0 "
                      "ib=1:8:0:0:%llu:%u:%u:0:0 fence=2:2:%u:%u%s%s "
                      "seq=%llu ret=0 errno=0\n",
                      ctx, list, count, va, length, ip, handle, offset,
                      inputs, outputs, seq);
   fake_kernel_set_next_seq(seq);
   if (fake_cs("orig", &cs) || cs.out.handle != seq)
      fail("CS result mismatch", "");
   check_record("CS", expected, len);

   for (unsigned status = 0; status < 2; status++) {
      union drm_loonggpu_wait_cs wait = {.in = {
         .handle = seq, .timeout = timeout, .ip_type = ip, .ctx_id = ctx,
      }};
      len = snprintf(expected, sizeof(expected),
                     "ioctl WAIT_CS fd=orig handle=%llu timeout=%llu ip=%u "
                     "instance=0 ring=0 ctx=%u status=%u ret=0 errno=0\n",
                     seq, timeout, ip, ctx, status);
      if (fake_wait_cs("orig", &wait) || wait.out.status != status)
         fail("WAIT_CS result mismatch", "");
      check_record("WAIT_CS", expected, len);
   }

   union drm_loonggpu_fence_to_handle export = {.in = {
      .fence = {.ctx_id = ctx, .ip_type = ip, .seq_no = seq}, .what = what,
   }};
#ifndef WINSYS_LIBFUZZER
   seen[ib.ip_type == LOONGGPU_HW_IP_DMA][export.in.what][nin][nout] = true;
#endif
   len = snprintf(expected, sizeof(expected),
                  "ioctl FENCE_EXPORT fd=orig ctx=%u ip=%u instance=0 ring=0 "
                  "seq=%llu what=%u pad=0 out=%u ret=0 errno=0\n",
                  ctx, ip, seq, what, 801 + what);
   if (fake_fence_export("orig", &export) || export.out.handle != 801 + what)
      fail("FENCE_EXPORT result mismatch", "");
   check_record("FENCE_EXPORT", expected, len);
   return 0;
}

#ifndef WINSYS_LIBFUZZER
int
main(void)
{
   uint8_t bytes[INPUT_SIZE];
   memset(bytes, 0xff, sizeof(bytes));
   LLVMFuzzerTestOneInput(bytes, 0);
   LLVMFuzzerTestOneInput(bytes, 3);
   LLVMFuzzerTestOneInput(bytes, sizeof(bytes));
   for (unsigned i = 0; i < 72; i++) {
      bytes[0] = i % 3;
      bytes[1] = i / 3 % 4;
      bytes[2] = i / 12 % 2;
      bytes[3] = i / 24;
      for (unsigned j = 4; j < sizeof(bytes); j++)
         bytes[j] = i + 17 * j;
      LLVMFuzzerTestOneInput(bytes, sizeof(bytes));
   }
   if (checked != 300)
      fail("wrong record count", "");
   for (unsigned ip = 0; ip < 2; ip++)
      for (unsigned what = 0; what < 3; what++)
         for (unsigned in = 0; in < 3; in++)
            for (unsigned out = 0; out < 4; out++)
               if (!seen[ip][what][in][out])
                  fail("missing record combination", "");
   printf("winsys-records: %u lines\n", checked);
   return 0;
}
#endif
