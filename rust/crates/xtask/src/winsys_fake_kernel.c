#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#include "drm-uapi/loonggpu_drm.h"
#include "winsys_fake_kernel.h"

#define MAX_FAKE_CALLS 10000ul
#define MAX_FAKE_BOS 64
#define PRIME_INDEX (MAX_FAKE_BOS - 1)
#define PRIME_HANDLE (FIRST_BO_HANDLE + PRIME_INDEX)
#define MAX_MAP_ADDRESSES 64
#define BO_STRIDE 0x1000000ULL

_Static_assert(HIGH_VA_MAX_ANSWER != VAMGR_HIGH_END(HIGH_VA_OFFSET_ANSWER),
               "the high_va_max fallback of lg1xx_query_dev_info is this "
               "formula, so an equal answer hides a dropped copy");

#define ACCEL_WORKING_ANSWER 0x9000ull
#define DEV_INFO_U32_BASE 0x5000ull
#define HW_IP_U32_BASE 0x6000ull
#define DEV_INFO_U64_BASE 0x500000000ull
#define HW_IP_U64_BASE 0x600000000ull
#define VRAM_GTT_U64_BASE 0x700000000ull

#define DEV32(field)                                                          \
   ((uint32_t)(DEV_INFO_U32_BASE +                                            \
               offsetof(struct drm_loonggpu_info_device, field)))
#define DEV64(field)                                                          \
   ((uint64_t)(DEV_INFO_U64_BASE +                                            \
               offsetof(struct drm_loonggpu_info_device, field)))
#define HW32(field)                                                           \
   ((uint32_t)(HW_IP_U32_BASE + offsetof(struct drm_loonggpu_info_hw_ip, field)))
#define HW64(field)                                                           \
   ((uint64_t)(HW_IP_U64_BASE + offsetof(struct drm_loonggpu_info_hw_ip, field)))
#define VRAM64(field)                                                         \
   ((uint64_t)(VRAM_GTT_U64_BASE +                                            \
               offsetof(struct drm_loonggpu_info_vram_gtt, field)))

struct fault_rule {
   bool active;
   unsigned long request;
   bool any_selector;
   unsigned long long selector;
   unsigned long nth;
   int err;
   unsigned long seen;
};

static struct {
   unsigned long long size;
   off64_t offset;
} bos[MAX_FAKE_BOS];

struct tracked_map {
   void *addr;
   size_t len;
   unsigned id;
   uint32_t handle;
};

static struct tracked_map maps[MAX_MAP_ADDRESSES];
static unsigned map_failures;
static bool prime_imported;
static uint32_t prime_exported_handle;
static struct drm_loonggpu_gem_create_in first_create;
static bool poison_maps;
static bool override_seq;
static uint64_t forced_seq;
static bool check_fences;
static int fake_fd = -1;
static enum info_variant info_variant = INFO_NORMAL;
static int info_fd = -1;
static dev_t fake_dev;
static ino_t fake_ino;
static int record_fd = -1;
static unsigned long fake_calls;
static bool fault_parsed;
static struct fault_rule fault;
static unsigned close_count;
static uint32_t last_close;
static char line_buf[4096];
static size_t line_len;
static bool capture_record;
static unsigned wait_successes;

static _Noreturn void
fail(const char *why, const char *detail)
{
   fprintf(stderr, "winsys-fake: %s%s\n", why, detail);
   exit(2);
}

static void __attribute__((format(printf, 1, 2)))
line_add(const char *fmt, ...)
{
   size_t room = sizeof(line_buf) - line_len;
   va_list ap;
   int n;

   va_start(ap, fmt);
   n = vsnprintf(line_buf + line_len, room, fmt, ap);
   va_end(ap);
   if (n < 0 || (size_t)n >= room)
      fail("record line too long", "");
   line_len += (size_t)n;
}

static void
line_write(void)
{
   if (capture_record)
      return;
   if (record_fd < 0) {
      const char *path = getenv(RECORD_ENV);

      if (!path || !path[0])
         fail(RECORD_ENV " is not set", "");
      record_fd = open(path, O_CREAT | O_WRONLY | O_APPEND | O_CLOEXEC, 0644);
      if (record_fd < 0)
         fail("cannot open the record file ", path);
   }
   if (write(record_fd, line_buf, line_len) != (ssize_t)line_len)
      fail("short write to the record file", "");
   line_len = 0;
}

static bool
parse_decimal(const char *text, size_t len, unsigned long *out)
{
   unsigned long value = 0;

   if (len == 0)
      return false;
   for (size_t i = 0; i < len; i++) {
      if (!isdigit((unsigned char)text[i]))
         return false;
      value = value * 10 + (unsigned long)(text[i] - '0');
      if (value > INT_MAX)
         return false;
   }
   *out = value;
   return true;
}

static bool
parse_selector(const char *text, size_t len)
{
   if (len == 1 && text[0] == '*') {
      fault.any_selector = true;
      return true;
   }
   if (len < 3 || len > 18 || text[0] != '0' || text[1] != 'x')
      return false;
   for (size_t i = 2; i < len; i++) {
      if (!isxdigit((unsigned char)text[i]))
         return false;
   }
   fault.selector = strtoull(text + 2, NULL, 16);
   return true;
}

static void
parse_fault(void)
{
   const char *rule = getenv(FAULT_ENV);
   const char *field[4];
   size_t len[4];
   const char *cursor = rule;
   unsigned long err;

   fault_parsed = true;
   if (!rule)
      return;
   for (int i = 0; i < 4; i++) {
      const char *end = strchr(cursor, ':');

      if ((i < 3) != (end != NULL))
         fail("malformed " FAULT_ENV " rule: ", rule);
      field[i] = cursor;
      len[i] = end ? (size_t)(end - cursor) : strlen(cursor);
      if (end)
         cursor = end + 1;
   }
   if (len[0] == 4 && memcmp(field[0], "INFO", 4) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_INFO;
   else if (len[0] == 2 && memcmp(field[0], "VM", 2) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_VM;
   else if (len[0] == 6 && memcmp(field[0], "CREATE", 6) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_CREATE;
   else if (len[0] == 8 && memcmp(field[0], "PRIME_IN", 8) == 0)
      fault.request = DRM_IOCTL_PRIME_FD_TO_HANDLE;
   else if (len[0] == 9 && memcmp(field[0], "PRIME_OUT", 9) == 0)
      fault.request = DRM_IOCTL_PRIME_HANDLE_TO_FD;
   else if (len[0] == 6 && memcmp(field[0], "GEM_OP", 6) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_OP;
   else if (len[0] == 4 && memcmp(field[0], "MMAP", 4) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_MMAP;
   else if (len[0] == 2 && memcmp(field[0], "VA", 2) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_VA;
   else if (len[0] == 5 && memcmp(field[0], "CLOSE", 5) == 0)
      fault.request = DRM_IOCTL_GEM_CLOSE;
   else if (len[0] == 8 && memcmp(field[0], "METADATA", 8) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_METADATA;
   else if (len[0] == 4 && memcmp(field[0], "WAIT", 4) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_GEM_WAIT_IDLE;
   else if (len[0] == 3 && memcmp(field[0], "CTX", 3) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_CTX;
   else if (len[0] == 7 && memcmp(field[0], "BO_LIST", 7) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_BO_LIST;
   else if (len[0] == 2 && memcmp(field[0], "CS", 2) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_CS;
   else if (len[0] == 7 && memcmp(field[0], "WAIT_CS", 7) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_WAIT_CS;
   else if (len[0] == 11 && memcmp(field[0], "SYNC_CREATE", 11) == 0)
      fault.request = DRM_IOCTL_SYNCOBJ_CREATE;
   else if (len[0] == 12 && memcmp(field[0], "SYNC_DESTROY", 12) == 0)
      fault.request = DRM_IOCTL_SYNCOBJ_DESTROY;
   else if (len[0] == 11 && memcmp(field[0], "SYNC_EXPORT", 11) == 0)
      fault.request = DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD;
   else if (len[0] == 11 && memcmp(field[0], "SYNC_IMPORT", 11) == 0)
      fault.request = DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE;
   else if (len[0] == 12 && memcmp(field[0], "FENCE_EXPORT", 12) == 0)
      fault.request = DRM_IOCTL_LOONGGPU_FENCE_TO_HANDLE;
   else
      fail("malformed " FAULT_ENV " rule: ", rule);
   if (!parse_selector(field[1], len[1]) ||
       !parse_decimal(field[2], len[2], &fault.nth) ||
       !parse_decimal(field[3], len[3], &err) || err == 0)
      fail("malformed " FAULT_ENV " rule: ", rule);
   fault.err = (int)err;
   fault.active = true;
}

static bool
fault_fires(unsigned long request, unsigned long long selector)
{
   if (!fault.active || fault.request != request)
      return false;
   if (!fault.any_selector && fault.selector != selector)
      return false;
   fault.seen++;
   return fault.nth == 0 || fault.seen == fault.nth;
}

static void
answer_dev_info(struct drm_loonggpu_info_device *dev)
{
   dev->device_id = DEV32(device_id);
   dev->chip_rev = DEV32(chip_rev);
   dev->external_rev = DEV32(external_rev);
   dev->pci_rev = DEV32(pci_rev);
   dev->family = DEV32(family);
   dev->num_shader_engines = DEV32(num_shader_engines);
   dev->num_shader_arrays_per_engine = DEV32(num_shader_arrays_per_engine);
   dev->gpu_counter_freq = DEV32(gpu_counter_freq);
   dev->max_engine_clock = DEV64(max_engine_clock);
   dev->max_memory_clock = DEV64(max_memory_clock);
   dev->cu_active_number = DEV32(cu_active_number);
   dev->cu_ao_mask = DEV32(cu_ao_mask);
   for (unsigned i = 0; i < 4; i++) {
      for (unsigned j = 0; j < 4; j++) {
         dev->cu_bitmap[i][j] =
            (uint32_t)(DEV32(cu_bitmap) + sizeof(uint32_t) * (i * 4 + j));
         dev->cu_ao_bitmap[i][j] =
            (uint32_t)(DEV32(cu_ao_bitmap) + sizeof(uint32_t) * (i * 4 + j));
      }
   }
   dev->enabled_rb_pipes_mask = DEV32(enabled_rb_pipes_mask);
   dev->num_rb_pipes = DEV32(num_rb_pipes);
   dev->num_hw_gfx_contexts = DEV32(num_hw_gfx_contexts);
   dev->_pad = DEV32(_pad);
   dev->ids_flags = DEV64(ids_flags);
   dev->virtual_address_offset = VA_OFFSET_ANSWER;
   dev->virtual_address_max = VA_MAX_ANSWER;
   dev->virtual_address_alignment = VA_ALIGNMENT_ANSWER;
   dev->pte_fragment_size = DEV32(pte_fragment_size);
   dev->gart_page_size = DEV32(gart_page_size);
   dev->ce_ram_size = DEV32(ce_ram_size);
   dev->vram_type = DEV32(vram_type);
   dev->vram_bit_width = DEV32(vram_bit_width);
   dev->vce_harvest_config = DEV32(vce_harvest_config);
   dev->gc_double_offchip_lds_buf = DEV32(gc_double_offchip_lds_buf);
   dev->prim_buf_gpu_addr = DEV64(prim_buf_gpu_addr);
   dev->pos_buf_gpu_addr = DEV64(pos_buf_gpu_addr);
   dev->cntl_sb_buf_gpu_addr = DEV64(cntl_sb_buf_gpu_addr);
   dev->param_buf_gpu_addr = DEV64(param_buf_gpu_addr);
   dev->prim_buf_size = DEV32(prim_buf_size);
   dev->pos_buf_size = DEV32(pos_buf_size);
   dev->cntl_sb_buf_size = DEV32(cntl_sb_buf_size);
   dev->param_buf_size = DEV32(param_buf_size);
   dev->wave_front_size = DEV32(wave_front_size);
   dev->num_shader_visible_vgprs = DEV32(num_shader_visible_vgprs);
   dev->num_cu_per_sh = DEV32(num_cu_per_sh);
   dev->num_tcc_blocks = DEV32(num_tcc_blocks);
   dev->gs_vgt_table_depth = DEV32(gs_vgt_table_depth);
   dev->gs_prim_buffer_depth = DEV32(gs_prim_buffer_depth);
   dev->max_gs_waves_per_vgt = DEV32(max_gs_waves_per_vgt);
   dev->_pad1 = DEV32(_pad1);
   dev->high_va_offset = HIGH_VA_OFFSET_ANSWER;
   dev->high_va_max = HIGH_VA_MAX_ANSWER;

   if (info_variant == INFO_BAD_ALIGN) {
      dev->virtual_address_alignment = 3;
   } else if (info_variant == INFO_EQUAL_MAX) {
      dev->virtual_address_max = dev->virtual_address_offset;
      dev->high_va_offset += VA_ALIGNMENT_ANSWER;
      dev->high_va_max = 0;
   } else if (info_variant == INFO_ZERO_VGPRS) {
      dev->num_shader_visible_vgprs = 0;
   } else if (info_variant == INFO_ZERO_FIELDS || info_variant == INFO_IB_4 ||
              info_variant == INFO_IB_32) {
      dev->virtual_address_offset = 0;
      dev->virtual_address_alignment = 0;
      dev->wave_front_size = 0;
      dev->num_shader_visible_vgprs = 0;
      dev->high_va_offset = 0;
      dev->high_va_max = 0;
   }
}

static void
answer_hw_ip(struct drm_loonggpu_info_hw_ip *hw_ip)
{
   hw_ip->hw_ip_version_major = HW32(hw_ip_version_major);
   hw_ip->hw_ip_version_minor = HW32(hw_ip_version_minor);
   hw_ip->capabilities_flags = HW64(capabilities_flags);
   hw_ip->ib_start_alignment = HW32(ib_start_alignment);
   hw_ip->ib_size_alignment = HW32(ib_size_alignment);
   hw_ip->available_rings = HW32(available_rings);
   hw_ip->_pad = HW32(_pad);

   if (info_variant == INFO_ZERO_FIELDS) {
      hw_ip->ib_start_alignment = 0;
      hw_ip->ib_size_alignment = 0;
      hw_ip->available_rings = 0;
   } else if (info_variant == INFO_IB_4 || info_variant == INFO_IB_32) {
      hw_ip->ib_size_alignment = info_variant == INFO_IB_4 ? 4 : 32;
   }
}

static void
answer_vram_gtt(struct drm_loonggpu_info_vram_gtt *vram_gtt)
{
   vram_gtt->vram_size = VRAM64(vram_size);
   vram_gtt->vram_cpu_accessible_size = VRAM64(vram_cpu_accessible_size);
   vram_gtt->gtt_size = VRAM64(gtt_size);
}

static int
fake_info(const char *fd_name, struct drm_loonggpu_info *info)
{
   union {
      uint32_t accel_working;
      struct drm_loonggpu_info_device dev;
      struct drm_loonggpu_info_hw_ip hw_ip;
      struct drm_loonggpu_info_vram_gtt vram_gtt;
   } answer;
   size_t answer_size = 0;
   int err = 0;
   int ret = 0;

   memset(&answer, 0, sizeof(answer));
   switch (info->query) {
   case LOONGGPU_INFO_ACCEL_WORKING:
      answer.accel_working =
         info_variant == INFO_ACCEL_ZERO ? 0 : ACCEL_WORKING_ANSWER;
      answer_size = sizeof(answer.accel_working);
      break;
   case LOONGGPU_INFO_DEV_INFO:
      answer_dev_info(&answer.dev);
      if (info_variant == INFO_POSITIVE_DEV)
         ret = 1;
      answer_size = sizeof(answer.dev);
      break;
   case LOONGGPU_INFO_HW_IP_INFO:
      if (info->query_hw_ip.type == LOONGGPU_HW_IP_GFX &&
          info->query_hw_ip.ip_instance == 0) {
         answer_hw_ip(&answer.hw_ip);
         answer_size = sizeof(answer.hw_ip);
      } else {
         err = EINVAL;
      }
      break;
   case LOONGGPU_INFO_VRAM_GTT:
      answer_vram_gtt(&answer.vram_gtt);
      answer_size = sizeof(answer.vram_gtt);
      break;
   default:
      err = EINVAL;
      break;
   }
   if (fault_fires(DRM_IOCTL_LOONGGPU_INFO, info->query))
      err = fault.err;
   if (err)
      ret = -1;
   else
      memcpy((void *)(uintptr_t)info->return_pointer, &answer,
             answer_size < info->return_size ? answer_size : info->return_size);

   line_add("ioctl INFO fd=%s query=0x%02x size=%u ret=%d errno=%d", fd_name,
            info->query, info->return_size, ret, err);
   if (info->query == LOONGGPU_INFO_HW_IP_INFO)
      line_add(" hw_ip_type=%u hw_ip_instance=%u", info->query_hw_ip.type,
               info->query_hw_ip.ip_instance);
   line_add("\n");
   line_write();

   if (ret != 0)
      errno = err;
   return ret;
}

static int
finish_ioctl(int err)
{
   line_add(" ret=%d errno=%d\n", err ? -1 : 0, err);
   line_write();
   if (err) {
      errno = err;
      return -1;
   }
   return 0;
}

static int
fake_vm(const char *fd_name, union drm_loonggpu_vm *vm)
{
   int err = 0;

   if (vm->in.op != LOONGGPU_VM_OP_RESERVE_VMID &&
       vm->in.op != LOONGGPU_VM_OP_UNRESERVE_VMID)
      err = EINVAL;
   if (fault_fires(DRM_IOCTL_LOONGGPU_VM, vm->in.op))
      err = fault.err;

   line_add("ioctl VM fd=%s op=0x%02x flags=0x%02x", fd_name, vm->in.op,
            vm->in.flags);
   return finish_ioctl(err);
}

static int
fake_ctx(const char *fd_name, union drm_loonggpu_ctx *ctx)
{
   static uint32_t next_id = FIRST_CTX_ID;
   const struct drm_loonggpu_ctx_in *in = &ctx->in;

   if (in->op != LOONGGPU_CTX_OP_ALLOC_CTX && in->op != LOONGGPU_CTX_OP_FREE_CTX)
      fail("unexpected CTX operation", "");
   line_add("ioctl CTX fd=%s op=%u flags=%u id=%u priority=%d", fd_name,
            in->op, in->flags, in->ctx_id, in->priority);
   if (fault_fires(DRM_IOCTL_LOONGGPU_CTX, in->op))
      return finish_ioctl(fault.err);
   if (in->op == LOONGGPU_CTX_OP_ALLOC_CTX) {
      ctx->out.alloc.ctx_id = next_id++;
      line_add(" out=%u", ctx->out.alloc.ctx_id);
   }
   return finish_ioctl(0);
}

static int
fake_bo_list(const char *fd_name, union drm_loonggpu_bo_list *list)
{
   static uint32_t next_handle = 301;
   const struct drm_loonggpu_bo_list_in *in = &list->in;
   const struct drm_loonggpu_bo_list_entry *entries =
      (const struct drm_loonggpu_bo_list_entry *)(uintptr_t)in->bo_info_ptr;
   bool create = in->operation == LOONGGPU_BO_LIST_OP_CREATE;
   bool upload = create || in->operation == LOONGGPU_BO_LIST_OP_UPDATE;

   if ((!upload && in->operation != LOONGGPU_BO_LIST_OP_DESTROY) ||
       in->bo_number > MAX_CTX_GLOBAL_BOS + CS_MAX_BOS + 3 ||
       in->bo_info_size != sizeof(*entries) ||
       (entries != NULL) != upload || (in->bo_number != 0) != upload)
      fail("invalid BO_LIST request", "");
   line_add("ioctl BO_LIST fd=%s op=%u handle=%u count=%u size=%u ptr=%d entries=",
            fd_name, in->operation, in->list_handle, in->bo_number,
            in->bo_info_size, entries != NULL);
   for (uint32_t i = 0; i < in->bo_number; i++)
      line_add("%s%u:%u", i ? "," : "", entries[i].bo_handle,
               entries[i].bo_priority);
   if (fault_fires(DRM_IOCTL_LOONGGPU_BO_LIST, in->operation))
      return finish_ioctl(fault.err);
   if (upload) {
      list->out.list_handle = create ? next_handle++ : in->list_handle;
      line_add(" out=%u", list->out.list_handle);
   }
   return finish_ioctl(0);
}

void
fake_kernel_set_next_seq(uint64_t seq)
{
   forced_seq = seq;
   override_seq = true;
}

static int
fake_cs(const char *fd_name, union drm_loonggpu_cs *cs)
{
   static unsigned long long next_seq = FIRST_CS_SEQ;
   const struct drm_loonggpu_cs_in *in = &cs->in;
   uint64_t ptrs[4];

   if (!in->chunks || in->num_chunks < 2 ||
       in->num_chunks > sizeof(ptrs) / sizeof(ptrs[0]))
      fail("invalid CS chunk array", "");
   memcpy(ptrs, (const void *)(uintptr_t)in->chunks,
          in->num_chunks * sizeof(ptrs[0]));
   line_add("ioctl CS fd=%s ctx=%u list=%u n=%u pad=%u", fd_name, in->ctx_id,
            in->bo_list_handle, in->num_chunks, in->_pad);
   for (uint32_t i = 0; i < in->num_chunks; i++) {
      struct drm_loonggpu_cs_chunk chunk;
      if (!ptrs[i])
         fail("null CS chunk", "");
      memcpy(&chunk, (const void *)(uintptr_t)ptrs[i], sizeof(chunk));
      const void *data = (const void *)(uintptr_t)chunk.chunk_data;
      uint32_t id = chunk.chunk_id;
      uint32_t len = chunk.length_dw;
      if (!data)
         fail("null CS payload", "");
      if (i == 0) {
         struct drm_loonggpu_cs_chunk_ib ib;
         if (id != LOONGGPU_CHUNK_ID_IB || len != sizeof(ib) / 4)
            fail("invalid CS IB chunk", "");
         memcpy(&ib, data, sizeof(ib));
         line_add(" ib=%u:%u:%u:%u:%llu:%u:%u:%u:%u", id, len, ib._pad,
                  ib.flags, ib.va_start, ib.ib_bytes, ib.ip_type, ib.ip_instance,
                  ib.ring);
      } else if (i == 1) {
         struct drm_loonggpu_cs_chunk_fence fence;
         if (id != LOONGGPU_CHUNK_ID_FENCE || len != sizeof(fence) / 4)
            fail("invalid CS fence chunk", "");
         memcpy(&fence, data, sizeof(fence));
         line_add(" fence=%u:%u:%u:%u", id, len, fence.handle, fence.offset);
      } else {
         uint32_t words[3];
         bool input = i == 2 && id == LOONGGPU_CHUNK_ID_SYNCOBJ_IN;
         bool output = i + 1 == in->num_chunks &&
                       id == LOONGGPU_CHUNK_ID_SYNCOBJ_OUT;
         if ((!input && !output) || !len || len > (input ? 2u : 3u))
            fail("invalid CS sync chunk", "");
         memcpy(words, data, len * sizeof(words[0]));
         line_add(" %s=%u:%u:", input ? "in" : "out_sync", id, len);
         for (uint32_t j = 0; j < len; j++)
            line_add("%s%u", j ? "," : "", words[j]);
      }
   }
   if (fault_fires(DRM_IOCTL_LOONGGPU_CS, 0))
      return finish_ioctl(fault.err);
   cs->out.handle = override_seq ? forced_seq : next_seq++;
   override_seq = false;
   line_add(" seq=%llu", cs->out.handle);
   return finish_ioctl(0);
}

static int
fake_wait_cs(const char *fd_name, union drm_loonggpu_wait_cs *wait)
{
   const struct drm_loonggpu_wait_cs_in *in = &wait->in;

   line_add("ioctl WAIT_CS fd=%s handle=%llu timeout=%llu ip=%u instance=%u "
            "ring=%u ctx=%u", fd_name, in->handle, in->timeout, in->ip_type,
            in->ip_instance, in->ring, in->ctx_id);
   if (fault_fires(DRM_IOCTL_LOONGGPU_WAIT_CS, 0))
      return finish_ioctl(fault.err);
   memset(wait, 0, sizeof(*wait));
   wait->out.status = ++wait_successes == 2;
   line_add(" status=%llu", wait->out.status);
   return finish_ioctl(0);
}

static int
fake_sync_create(const char *fd_name, struct drm_syncobj_create *arg)
{
   static uint32_t next_handle = 501;

   line_add("ioctl SYNC_CREATE fd=%s handle=%u flags=%u", fd_name,
            arg->handle, arg->flags);
   if (fault_fires(DRM_IOCTL_SYNCOBJ_CREATE, arg->flags))
      return finish_ioctl(fault.err);
   arg->handle = next_handle++;
   line_add(" out=%u", arg->handle);
   return finish_ioctl(0);
}

static int
fake_sync_destroy(const char *fd_name, const struct drm_syncobj_destroy *arg)
{
   line_add("ioctl SYNC_DESTROY fd=%s handle=%u pad=%u", fd_name,
            arg->handle, arg->pad);
   return finish_ioctl(fault_fires(DRM_IOCTL_SYNCOBJ_DESTROY, 0) ? fault.err : 0);
}

_Static_assert(sizeof(struct drm_syncobj_handle) == 16 &&
               offsetof(struct drm_syncobj_handle, handle) == 0 &&
               offsetof(struct drm_syncobj_handle, flags) == 4 &&
               offsetof(struct drm_syncobj_handle, fd) == 8 &&
               offsetof(struct drm_syncobj_handle, pad) == 12 &&
               UINT_MAX == UINT32_MAX && INT_MAX == INT32_MAX,
               "Mesa drm_syncobj_handle must match the SyncobjHandle prefix");

static int
fake_sync_handle(const char *fd_name, unsigned char *arg, unsigned long request,
                 unsigned long core_request)
{
   static int next_fd = 601;
   bool exporting = core_request == DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD;
   struct drm_syncobj_handle in;

   memcpy(&in, arg, sizeof(in));
   line_add("ioctl %s fd=%s size=%zu", exporting ? "SYNC_EXPORT" : "SYNC_IMPORT",
            fd_name, (size_t)_IOC_SIZE(request));
   if (request != core_request) {
      uint64_t point;
      memcpy(&point, arg + sizeof(in), sizeof(point));
      line_add(" point=%llu", (unsigned long long)point);
   }
   line_add(" handle=%u flags=%u sync_fd=%d pad=%u", in.handle, in.flags,
            in.fd, in.pad);
   if (fault_fires(core_request, in.flags))
      return finish_ioctl(fault.err);
   if (exporting) {
      in.fd = next_fd++;
      memcpy(arg + offsetof(struct drm_syncobj_handle, fd), &in.fd, sizeof(in.fd));
      line_add(" out=%d", in.fd);
   } else {
      in.handle = 701;
      memcpy(arg + offsetof(struct drm_syncobj_handle, handle), &in.handle,
             sizeof(in.handle));
      line_add(" out=%u", in.handle);
   }
   return finish_ioctl(0);
}

static int
fake_fence_export(const char *fd_name, union drm_loonggpu_fence_to_handle *arg)
{
   const struct drm_loonggpu_fence *fence = &arg->in.fence;
   uint32_t what = arg->in.what;

   line_add("ioctl FENCE_EXPORT fd=%s ctx=%u ip=%u instance=%u ring=%u "
            "seq=%llu what=%u pad=%u", fd_name, fence->ctx_id, fence->ip_type,
            fence->ip_instance, fence->ring, fence->seq_no, what, arg->in.pad);
   if (fault_fires(DRM_IOCTL_LOONGGPU_FENCE_TO_HANDLE, what))
      return finish_ioctl(fault.err);
   if (what > LOONGGPU_FENCE_TO_HANDLE_GET_SYNC_FILE_FD)
      fail("unexpected fence export operation", "");
   arg->out.handle = 801 + what;
   line_add(" out=%u", arg->out.handle);
   return finish_ioctl(0);
}

static int
fake_create(const char *fd_name, union drm_loonggpu_gem_create *create)
{
   static uint32_t next_handle = FIRST_BO_HANDLE;
   int err = fault_fires(DRM_IOCTL_LOONGGPU_GEM_CREATE, 0) ? fault.err : 0;

   line_add("ioctl CREATE fd=%s size=%llu alignment=%llu domains=%llu "
            "domain_flags=%llu", fd_name, create->in.bo_size,
            create->in.alignment, create->in.domains, create->in.domain_flags);
   if (!err) {
      unsigned index = next_handle - FIRST_BO_HANDLE;
      if (index >= PRIME_INDEX)
         fail("too many fake BOs", "");
      bos[index].size = create->in.bo_size;
      if (index == 0)
         first_create = create->in;
      create->out.handle = next_handle++;
      line_add(" handle=%u", create->out.handle);
   }
   return finish_ioctl(err);
}

static int
fake_prime(const char *fd_name, struct drm_prime_handle *arg, unsigned long request)
{
   bool importing = request == DRM_IOCTL_PRIME_FD_TO_HANDLE;

   line_add("ioctl %s fd=%s handle=%u flags=%u prime_fd=%d",
            importing ? "PRIME_IN" : "PRIME_OUT", fd_name, arg->handle,
            arg->flags, arg->fd);
   if (fault_fires(request, 0))
      return finish_ioctl(fault.err);
   if (importing) {
      if (arg->fd == 901) {
         if (!prime_exported_handle)
            fail("missing PRIME export", "");
         arg->handle = prime_exported_handle;
      } else {
         prime_imported = true;
         if (arg->fd == 905)
            bos[PRIME_INDEX].size = 0;
         else
            bos[PRIME_INDEX].size = arg->fd == 904 ? 0x300010000ULL : 65536;
         arg->handle = PRIME_HANDLE;
      }
      line_add(" out=%u", arg->handle);
   } else {
      prime_exported_handle = arg->handle;
      arg->fd = 901;
      line_add(" out=%d", arg->fd);
   }
   return finish_ioctl(0);
}

static int
fake_gem_op(const char *fd_name, const struct drm_loonggpu_gem_op *arg)
{
   bool imported = prime_imported && arg->handle == PRIME_HANDLE;
   bool exported = arg->handle == FIRST_BO_HANDLE &&
                   arg->handle == prime_exported_handle;
   struct drm_loonggpu_gem_create_in info = {
      .bo_size = imported ? bos[PRIME_INDEX].size : 0x100004000ULL,
      .alignment = imported ? 16384 : 0x200000000ULL,
      .domains = 0x100000002ULL,
      .domain_flags = 0x200000004ULL,
   };

   line_add("ioctl GEM_OP fd=%s handle=%u op=%u ptr=%d", fd_name, arg->handle,
            arg->op, arg->value != 0);
   if (arg->op != LOONGGPU_GEM_OP_GET_GEM_CREATE_INFO || !arg->value ||
       (!imported && !exported && arg->handle != 77))
      fail("invalid GEM_OP request", "");
   if (fault_fires(DRM_IOCTL_LOONGGPU_GEM_OP, arg->op))
      return finish_ioctl(fault.err);
   if (exported)
      info = first_create;
   memcpy((void *)(uintptr_t)arg->value, &info, sizeof(info));
   line_add(" size=%llu alignment=%llu domains=%llu flags=%llu", info.bo_size,
            info.alignment, info.domains, info.domain_flags);
   return finish_ioctl(0);
}

static int
fake_gem_mmap(const char *fd_name, union drm_loonggpu_gem_mmap *arg)
{
   static off64_t file_size;
   uint32_t handle = arg->in.handle;
   uint32_t pad = arg->in._pad;
   unsigned index = handle - FIRST_BO_HANDLE;
   unsigned long long offset = 0;
   int err = 0;

   if (fault_fires(DRM_IOCTL_LOONGGPU_GEM_MMAP, handle))
      err = fault.err;
   else if (index >= MAX_FAKE_BOS || !bos[index].size ||
            bos[index].size > BO_STRIDE)
      err = EINVAL;
   else {
      offset = 0x100010000ULL + index * BO_STRIDE;
      off64_t end = offset + bos[index].size;
      if (end > file_size) {
         if (ftruncate(fake_fd, end) != 0)
            fail("cannot grow fake memfd: ", strerror(errno));
         file_size = end;
      }
      bos[index].offset = offset;
      arg->out.addr_ptr = offset;
   }
   line_add("ioctl MMAP fd=%s handle=%u pad=%u offset=%llu", fd_name, handle,
            pad, offset);
   return finish_ioctl(err);
}

void
fake_kernel_fail_maps(unsigned count)
{
   if (map_failures)
      fail("unused mmap failures", "");
   map_failures = count;
}

static int
fake_va(const char *fd_name, const struct drm_loonggpu_gem_va *va)
{
   if (va->operation != LOONGGPU_VA_OP_MAP &&
       va->operation != LOONGGPU_VA_OP_UNMAP)
      fail("unexpected GEM_VA operation", "");

   line_add("ioctl VA fd=%s handle=%u pad=%u op=%u flags=%u va=%llu "
            "offset=%llu size=%llu", fd_name, va->handle, va->_pad,
            va->operation, va->flags, va->va_address, va->offset_in_bo,
            va->map_size);
   return finish_ioctl(fault_fires(DRM_IOCTL_LOONGGPU_GEM_VA, va->operation)
                          ? fault.err : 0);
}

static int
fake_close(const char *fd_name, const struct drm_gem_close *arg)
{
   fake_kernel_fail_maps(0);
   close_count++;
   last_close = arg->handle;
   line_add("ioctl CLOSE fd=%s handle=%u pad=%u", fd_name, arg->handle,
            arg->pad);
   return finish_ioctl(fault_fires(DRM_IOCTL_GEM_CLOSE, 0) ? fault.err : 0);
}

static int
fake_metadata(const char *fd_name, struct drm_loonggpu_gem_metadata *meta)
{
   int err = 0;

   if (meta->op != LOONGGPU_GEM_METADATA_OP_SET_METADATA &&
       meta->op != LOONGGPU_GEM_METADATA_OP_GET_METADATA)
      err = EINVAL;
   if (fault_fires(DRM_IOCTL_LOONGGPU_GEM_METADATA, meta->op))
      err = fault.err;

   line_add("ioctl METADATA fd=%s handle=%u op=%u flags=%llu tiling=%llu "
            "data_size_bytes=%u data=", fd_name, meta->handle, meta->op,
            meta->data.flags, meta->data.tiling_info, meta->data.data_size_bytes);
   size_t words = sizeof(meta->data.data) / sizeof(meta->data.data[0]);
   for (size_t i = 0; i < words; i++)
      line_add("%08x", meta->data.data[i]);
   if (!err && meta->op == LOONGGPU_GEM_METADATA_OP_GET_METADATA) {
      meta->data.tiling_info = TILING_ANSWER;
      line_add(" returned_tiling=%llu", meta->data.tiling_info);
   }
   return finish_ioctl(err);
}

static int
fake_wait(const char *fd_name, union drm_loonggpu_gem_wait_idle *wait)
{
   static bool waited;
   int err = fault_fires(DRM_IOCTL_LOONGGPU_GEM_WAIT_IDLE, 0) ? fault.err : 0;

   line_add("ioctl WAIT fd=%s handle=%u flags=%u timeout=%llu", fd_name,
            wait->in.handle, wait->in.flags, wait->in.timeout);
   if (!err) {
      wait->out.status = waited;
      wait->out.domain = LOONGGPU_GEM_DOMAIN_GTT;
      waited = true;
      line_add(" status=%u domain=%u", wait->out.status, wait->out.domain);
   }
   return finish_ioctl(err);
}

static _Noreturn void
fail_unknown_request(unsigned long request)
{
   char detail[32];

   snprintf(detail, sizeof(detail), "0x%lx", request);
   fail("no decoder for ioctl request ", detail);
}

static const char *
fake_fd_name(int fd)
{
   struct stat st;
   int saved = errno;
   bool matches = fake_fd >= 0 && fstat(fd, &st) == 0 &&
                  st.st_dev == fake_dev && st.st_ino == fake_ino;
   errno = saved;
   if (!matches)
      return NULL;
   return fd == fake_fd ? "orig" : "dup";
}

static int
fake_ioctl(int fd, const char *fd_name, unsigned long request, void *arg)
{
   if (++fake_calls > MAX_FAKE_CALLS)
      fail("too many ioctl calls on the fake kernel", "");
   if (!fault_parsed)
      parse_fault();
   if (request == DRM_IOCTL_LOONGGPU_INFO) {
      if (info_fd < 0)
         info_fd = fd;
      return fake_info(fd_name, arg);
   }
   if (request == DRM_IOCTL_LOONGGPU_VM)
      return fake_vm(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_CTX)
      return fake_ctx(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_BO_LIST)
      return fake_bo_list(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_CS)
      return fake_cs(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_WAIT_CS)
      return fake_wait_cs(fd_name, arg);
   if (request == DRM_IOCTL_SYNCOBJ_CREATE)
      return fake_sync_create(fd_name, arg);
   if (request == DRM_IOCTL_SYNCOBJ_DESTROY)
      return fake_sync_destroy(fd_name, arg);
   if (request == DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD ||
       request == DRM_IOWR(0xc1, uint64_t[3]))
      return fake_sync_handle(fd_name, arg, request, DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD);
   if (request == DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE ||
       request == DRM_IOWR(0xc2, uint64_t[3]))
      return fake_sync_handle(fd_name, arg, request, DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE);
   if (request == DRM_IOCTL_LOONGGPU_FENCE_TO_HANDLE)
      return fake_fence_export(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_GEM_CREATE)
      return fake_create(fd_name, arg);
   if (request == DRM_IOCTL_PRIME_FD_TO_HANDLE ||
       request == DRM_IOCTL_PRIME_HANDLE_TO_FD)
      return fake_prime(fd_name, arg, request);
   if (request == DRM_IOCTL_LOONGGPU_GEM_OP)
      return fake_gem_op(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_GEM_MMAP)
      return fake_gem_mmap(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_GEM_VA)
      return fake_va(fd_name, arg);
   if (request == DRM_IOCTL_GEM_CLOSE)
      return fake_close(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_GEM_METADATA)
      return fake_metadata(fd_name, arg);
   if (request == DRM_IOCTL_LOONGGPU_GEM_WAIT_IDLE)
      return fake_wait(fd_name, arg);
   fail_unknown_request(request);
}

int
ioctl(int fd, unsigned long request, ...)
{
   static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
   const char *fd_name = fake_fd_name(fd);
   va_list ap;

   va_start(ap, request);
   void *arg = va_arg(ap, void *);
   va_end(ap);

   if (!fd_name)
      return (int)syscall(SYS_ioctl, fd, request, arg);
   if (pthread_mutex_lock(&lock))
      fail("cannot lock fake ioctl", "");
   int ret = fake_ioctl(fd, fd_name, request, arg);
   int saved = errno;
   if (pthread_mutex_unlock(&lock))
      fail("cannot unlock fake ioctl", "");
   errno = saved;
   return ret;
}

void *__real_mmap64(void *, size_t, int, int, int, off64_t);
int __real_munmap(void *, size_t);

static struct tracked_map *
find_map(const void *addr)
{
   for (unsigned i = 0; i < MAX_MAP_ADDRESSES; i++) {
      if (maps[i].len && maps[i].addr == addr)
         return &maps[i];
   }
   return NULL;
}

unsigned
fake_kernel_map_id(const void *addr)
{
   struct tracked_map *map = find_map(addr);
   return map ? map->id : 0;
}

void *
fake_kernel_bo_map(uint32_t handle, size_t len)
{
   for (unsigned i = 0; i < MAX_MAP_ADDRESSES; i++) {
      if (maps[i].id && maps[i].handle == handle && maps[i].len == len)
         return maps[i].addr;
   }
   fail("no live fake BO mapping of requested size", "");
}

static unsigned
track_map(void *addr, size_t len, uint32_t handle)
{
   static unsigned next_id = 1;

   if (!next_id)
      fail("mmap ID overflow", "");
   for (unsigned i = 0; i < MAX_MAP_ADDRESSES; i++) {
      if (!maps[i].len) {
         maps[i] = (struct tracked_map){addr, len, next_id++, handle};
         return maps[i].id;
      }
   }
   fail("too many tracked mapping addresses", "");
}

static uint32_t
issued_handle(off64_t offset, size_t len)
{
   for (unsigned i = 0; i < MAX_FAKE_BOS; i++) {
      if (bos[i].offset && bos[i].offset == offset && bos[i].size == len)
         return FIRST_BO_HANDLE + i;
   }
   return 0;
}

void
fake_kernel_poison_maps(void)
{
   poison_maps = true;
}

void
fake_kernel_check_fences(void)
{
   check_fences = true;
   fake_kernel_poison_maps();
}

void *
__wrap_mmap64(void *hint, size_t len, int prot, int flags, int fd, off64_t offset)
{
   const char *fd_name = fake_fd_name(fd);
   uint32_t handle = fd_name ? issued_handle(offset, len) : 0;
   void *addr;

   if (fd_name && (hint || prot != (PROT_READ | PROT_WRITE) ||
                   flags != MAP_SHARED || !handle))
      fail("invalid mmap arguments for fake BO", "");
   if (fd_name && map_failures) {
      map_failures--;
      addr = MAP_FAILED;
      errno = ENOMEM;
   } else {
      addr = __real_mmap64(hint, len, prot, flags, fd, offset);
      if (addr != MAP_FAILED && fake_fd >= 0) {
         for (unsigned i = 0; i < MAX_MAP_ADDRESSES; i++) {
            if (!maps[i].id && maps[i].len &&
                (uintptr_t)maps[i].addr - (uintptr_t)addr < len)
               maps[i].len = 0;
         }
      }
   }
   if (fd_name) {
      int err = addr == MAP_FAILED ? errno : 0;
      unsigned id = addr == MAP_FAILED ? 0 : track_map(addr, len, handle);
      if (check_fences && id && len != 16384)
         fail("wrong context fence size", "");
      if (poison_maps && id)
         memset(addr, 0xa5, len);
      line_add("mmap id=%u fd=%s len=%zu prot=%d flags=%d offset=%lld errno=%d\n",
               id, fd_name, len, prot, flags, (long long)offset, err);
      line_write();
      if (err)
         errno = err;
   }
   return addr;
}

void *
__wrap_mmap(void *hint, size_t len, int prot, int flags, int fd, off_t offset)
{
   return __wrap_mmap64(hint, len, prot, flags, fd, offset);
}

int
__wrap_munmap(void *addr, size_t len)
{
   struct tracked_map *map = find_map(addr);
   if (fake_fd >= 0 && (addr == MAP_FAILED || (map && !map->id)))
      fail("invalid or duplicate munmap", "");
   if (!map)
      return __real_munmap(addr, len);
   if (len != map->len)
      fail("wrong munmap length for fake BO", "");
   if (check_fences) {
      const unsigned char *bytes = addr;
      for (size_t i = 0; i < len; i++) {
         if (bytes[i])
            fail("context fence was not cleared", "");
      }
   }
   if (__real_munmap(addr, len) != 0)
      fail("munmap failed: ", strerror(errno));
   line_add("munmap id=%u len=%zu\n", map->id, len);
   line_write();
   map->id = 0;
   return 0;
}

int
clock_gettime(clockid_t clock, struct timespec *ts)
{
   if (fake_fd < 0 || clock != CLOCK_MONOTONIC)
      return (int)syscall(SYS_clock_gettime, clock, ts);
   ts->tv_sec = FAKE_NOW_NS / 1000000000;
   ts->tv_nsec = FAKE_NOW_NS % 1000000000;
   return 0;
}

unsigned
fake_kernel_close_count(void)
{
   return close_count;
}

uint32_t
fake_kernel_last_close(void)
{
   return last_close;
}

int
fake_kernel_info_fd(void)
{
   return info_fd;
}

void
fake_kernel_set_info(enum info_variant variant)
{
   info_variant = variant;
}

int
fake_kernel_open(void)
{
   struct stat st;
   int fd = memfd_create("winsys-fake", MFD_CLOEXEC);

   if (fd < 0 || fstat(fd, &st) != 0)
      fail("cannot create the fake kernel memfd", "");
   fake_fd = fd;
   fake_dev = st.st_dev;
   fake_ino = st.st_ino;
   return fd;
}

void
fake_kernel_observe(const char *name, unsigned long long value)
{
   line_add("obs %s 0x%llx\n", name, value);
   line_write();
}
