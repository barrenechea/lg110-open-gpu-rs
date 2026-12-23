/*
 * The parity corpus tool: the C++ half of the gate and the seed capture.
 *
 *   parity_tool capture <outdir>
 *       Build the NIR shader of each fixture, serialize it with nir_serialize
 *       (the lg1xx_nir_serialize form, strip=false, lg1xx_compiler.c:992) and
 *       write <name>.nirbin to outdir.
 *
 *   parity_tool <blob> [attr-src-formats-hex-csv]
 *       The default mode. Deserialize the blob with zeroed options (the
 *       lg1xx_nir_load form, lg1xx_compiler.c:1020 to :1069), compile it
 *       through the C++ ACO compiler (lg1xx_aco_compile_nir) and print the
 *       dwords and the register counts, one line each, for the xtask to diff
 *       against the Rust half.
 *
 * The p4 fixtures mirror the p4 test shapes: one entrypoint function, one
 * empty block. Every exec_list the serializer walks is initialized because
 * exec_list_length and the foreach walks dereference the sentinels, and
 * impl->structured is set because the ACO isel walks blocks through
 * nir_block_cf_tree_next (nir.c:1958), which asserts it. Real driver shaders
 * are structured (nir_function_impl_create_bare, nir.c:679).
 *
 * They do not pass nir_validate_shader (no subgroup size, no jump terminator,
 * no end_block index).
 */
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#include "compiler/nir/nir.h"
#include "compiler/nir/nir_builder.h"
#include "compiler/nir/nir_serialize.h"
#include "util/format/u_formats.h"
#include "lg1xx_aco/lg1xx_aco_pipeline.h"

struct Fixture {
   const char *name;
   mesa_shader_stage stage;
   struct nir_shader *(*make)(const Fixture &fixture);
};

static struct nir_shader *make_trivial_shader(const Fixture &fixture)
{
   mesa_shader_stage stage = fixture.stage;
   struct nir_shader *s = (struct nir_shader *)calloc(1, sizeof(*s));
   s->info.stage = stage;
   exec_list_make_empty(&s->variables);

   struct nir_function *f = (struct nir_function *)calloc(1, sizeof(*f));
   f->is_entrypoint = true;

   struct nir_function_impl *impl =
       (struct nir_function_impl *)calloc(1, sizeof(*impl));
   impl->cf_node.type = nir_cf_node_function;
   f->impl = impl;
   impl->function = f;

   exec_list_make_empty(&s->functions);
   exec_list_push_tail(&s->functions, &f->node);

   exec_list_make_empty(&impl->body);
   struct nir_block *b = (struct nir_block *)calloc(1, sizeof(*b));
   b->cf_node.type = nir_cf_node_block;
   b->cf_node.parent = &impl->cf_node;
   exec_list_make_empty(&b->instr_list);
   exec_list_push_tail(&impl->body, &b->cf_node.node);

   exec_list_make_empty(&impl->locals);
   impl->structured = true;
   return s;
}

static_assert(PIPE_FORMAT_R32G32B32_FLOAT == 23);
static_assert(PIPE_FORMAT_R32G32_FLOAT == 22);

static const nir_shader_compiler_options BUILDER_OPTIONS = { 0 };

static void store_vec4(nir_builder *b, nir_def *value, unsigned location)
{
   nir_io_semantics sem = {};
   sem.location = location;
   sem.num_slots = 1;
   nir_store_output(b, value, nir_imm_int(b, 0), .base = 0, .write_mask = 0xf,
                    .component = 0, .src_type = nir_type_float32,
                    .io_semantics = sem);
}

static nir_builder start_shader(const Fixture &fixture)
{
   return nir_builder_init_simple_shader(fixture.stage, &BUILDER_OPTIONS, "%s", fixture.name);
}

/* The last two passes of lg1xx_nir_prepare (lg1xx_compiler.c:928). They leave
 * scalar ALU that reads later components of a vec through its swizzle. */
static struct nir_shader *finish_shader(const nir_builder &b)
{
   nir_lower_io_to_scalar(b.shader, nir_var_shader_in, NULL, NULL);
   nir_lower_alu_to_scalar(b.shader, NULL, NULL);
   return b.shader;
}

static nir_def *load_attribute(nir_builder *b, unsigned base, unsigned components)
{
   nir_io_semantics sem = {};
   sem.location = VERT_ATTRIB_GENERIC0 + base;
   sem.num_slots = 1;
   return nir_load_input(b, components, 32, nir_imm_int(b, 0), .base = (int)base,
                         .component = 0, .dest_type = nir_type_float32,
                         .io_semantics = sem);
}

static nir_def *load_varying(nir_builder *b, nir_def *bary, unsigned base,
                             unsigned component, unsigned components)
{
   nir_io_semantics sem = {};
   sem.location = VARYING_SLOT_VAR0 + base;
   sem.num_slots = 1;
   return nir_load_interpolated_input(b, components, 32, bary, nir_imm_int(b, 0),
                                      .base = (int)base, .component = component,
                                      .dest_type = nir_type_float32,
                                      .io_semantics = sem);
}

static nir_def *vec4_of(nir_builder *b, nir_scalar x, nir_scalar y, nir_scalar z, nir_scalar w)
{
   nir_scalar components[] = { x, y, z, w };
   return nir_vec_scalars(b, components, 4);
}

/* Each attribute is read past the end of its format, so its fetch differs from
 * the one without a format (buffer_load_format_for_comps, lg1xx_aco_isel.cpp:1039). */
static struct nir_shader *make_alu_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *pos = load_attribute(&b, 0, 4);
   nir_def *uv = load_attribute(&b, 1, 3);
   nir_def *scaled = nir_fmul(&b, pos, nir_imm_vec4(&b, 0.5f, 0.3f, 2.0f, 0.7f));
   nir_def *sum = nir_fadd(&b, uv, nir_fmul(&b, uv, nir_imm_vec3(&b, 0.25f, 3.0f, 0.6f)));
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(scaled, 0), nir_get_scalar(scaled, 1),
                      nir_get_scalar(pos, 2), nir_get_scalar(pos, 3)),
              VARYING_SLOT_POS);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(sum, 1), nir_get_scalar(sum, 0),
                      nir_get_scalar(uv, 1), nir_get_scalar(uv, 2)),
              VARYING_SLOT_VAR0);
   return finish_shader(b);
}

static struct nir_shader *make_alu_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *color = load_varying(&b, bary, 0, 0, 2);
   nir_def *offset = load_varying(&b, bary, 1, 1, 2);
   nir_def *scaled = nir_fmul(&b, color, nir_imm_vec2(&b, 0.5f, 0.3f));
   nir_def *sum = nir_fadd(&b, scaled, offset);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(scaled, 1), nir_get_scalar(sum, 0),
                      nir_get_scalar(sum, 1), nir_get_scalar(nir_imm_float(&b, 1.0f), 0)),
              FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The seed fixtures, the same names the xtask manifest lists. A test pins the
 * two lists agree. */
static const Fixture FIXTURES[] = {
   { "p4-trivial-vs", MESA_SHADER_VERTEX, make_trivial_shader },
   { "p4-trivial-fs", MESA_SHADER_FRAGMENT, make_trivial_shader },
   { "alu-vs", MESA_SHADER_VERTEX, make_alu_vs },
   { "alu-fs", MESA_SHADER_FRAGMENT, make_alu_fs },
};

static int write_blob(const struct nir_shader *nir, const char *path)
{
   struct blob b;
   blob_init(&b);
   nir_serialize(&b, nir, false /* strip: keep variables for replay */);
   void *buf = NULL;
   size_t size = 0;
   blob_finish_get_buffer(&b, &buf, &size);
   FILE *fp = fopen(path, "wb");
   if (!fp) {
      free(buf);
      return -1;
   }
   bool written = size != 0 && fwrite(buf, 1, size, fp) == size;
   int closed = fclose(fp);
   free(buf);
   return written && closed == 0 ? 0 : -1;
}

static int run_capture(const char *outdir)
{
   for (const Fixture &fx : FIXTURES) {
      char path[512];
      int len = snprintf(path, sizeof(path), "%s/%s.nirbin", outdir, fx.name);
      if (len < 0 || static_cast<size_t>(len) >= sizeof(path)) {
         fprintf(stderr, "capture: cannot format path for %s in %s\n", fx.name, outdir);
         return 1;
      }
      struct nir_shader *nir = fx.make(fx);
      if (write_blob(nir, path) != 0) {
         fprintf(stderr, "capture: cannot write %s\n", path);
         return 1;
      }
      printf("captured %s\n", fx.name);
   }
   return 0;
}

/* Parses the attr_src_formats spec the xtask renders (comma-separated
 * lowercase hex, no whitespace). Mirrors the Rust replay parse_formats
 * (parity/src/lib.rs): split on ',', trim, strip an optional 0x or 0X
 * prefix, parse base 16, skip an empty token, reject a non-hex or
 * overflowing one. No cap on the entry count. */
static bool parse_formats(const char *spec, std::vector<uint32_t> &formats)
{
   const char *p = spec;
   for (;;) {
      const char *comma = strchr(p, ',');
      size_t len = comma ? (size_t)(comma - p) : strlen(p);
      while (len > 0 && (*p == ' ' || *p == '\t')) {
         ++p;
         --len;
      }
      while (len > 0 && (p[len - 1] == ' ' || p[len - 1] == '\t'))
         --len;
      if (len > 0) {
         const char *digits = p;
         size_t dlen = len;
         if (dlen >= 2 && digits[0] == '0' &&
             (digits[1] == 'x' || digits[1] == 'X')) {
            digits += 2;
            dlen -= 2;
         }
         if (dlen == 0)
            return false;
         char *end = nullptr;
         unsigned long value = strtoul(digits, &end, 16);
         if (end != digits + dlen || value > 0xFFFFFFFFul)
            return false;
         formats.push_back((uint32_t)value);
      }
      if (!comma)
         break;
      p = comma + 1;
   }
   return true;
}

static int run_replay(const char *blob_path, const char *formats)
{
   FILE *fp = fopen(blob_path, "rb");
   if (!fp) {
      fprintf(stderr, "replay: cannot open %s\n", blob_path);
      return 1;
   }
   if (fseek(fp, 0, SEEK_END) != 0) {
      fclose(fp);
      return 1;
   }
   long len = ftell(fp);
   if (len < 0) {
      fclose(fp);
      return 1;
   }
   if (fseek(fp, 0, SEEK_SET) != 0) {
      fclose(fp);
      return 1;
   }
   uint8_t *data = (uint8_t *)malloc((size_t)len);
   if (!data) {
      fclose(fp);
      return 1;
   }
   if (len != 0 && fread(data, 1, (size_t)len, fp) != (size_t)len) {
      fclose(fp);
      free(data);
      return 1;
   }
   fclose(fp);

   static const nir_shader_compiler_options replay_options = { 0 };
   struct blob_reader reader;
   blob_reader_init(&reader, data, (size_t)len);
   struct nir_shader *nir = nir_deserialize(NULL, &replay_options, &reader);
   if (!nir) {
      fprintf(stderr, "replay: nir_deserialize failed on %s\n", blob_path);
      free(data);
      return 1;
   }

   std::vector<uint32_t> attr_formats;
   if (formats && formats[0] && !parse_formats(formats, attr_formats)) {
      fprintf(stderr, "replay: bad attr_src_formats %s\n", formats);
      free(data);
      return 1;
   }

   uint32_t *code = NULL;
   unsigned nd = 0, ns = 0, nv = 0, ss = 0;
   bool ok = lg1xx_aco_compile_nir(nir, &code, &nd, &ns, &nv, &ss,
                                   attr_formats.data(),
                                   (unsigned)attr_formats.size());
   if (!ok) {
      fprintf(stderr, "replay: compile failed\n");
      free(data);
      return 1;
   }
   printf("words %u", nd);
   for (unsigned i = 0; i < nd; i++)
      printf(" %08x", code[i]);
   printf("\n");
   printf("regs %u %u\n", ns, nv);

   free(data);
   free(code);
   return 0;
}

int main(int argc, char **argv)
{
   /* Unbuffered stdout so progress prints survive a crash under QEMU. */
   setvbuf(stdout, NULL, _IONBF, 0);

   if (argc >= 3 && strcmp(argv[1], "capture") == 0)
      return run_capture(argv[2]);
   if (argc >= 2)
      return run_replay(argv[1], argc >= 3 ? argv[2] : nullptr);

   fprintf(stderr,
           "usage: parity_tool capture <outdir> | <blob> [formats]\n");
   return 1;
}
