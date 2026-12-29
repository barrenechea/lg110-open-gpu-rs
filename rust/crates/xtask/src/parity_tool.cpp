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
 *       dwords and the register counts, one line each, or the line "rejected"
 *       when the compiler rejects the shader, for the xtask to diff against
 *       the Rust half. Exit 0 in both cases, so stderr holds only what the
 *       compiler prints.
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

static_assert(PIPE_FORMAT_R32G32B32_FLOAT == 23);
static_assert(PIPE_FORMAT_R32G32_FLOAT == 22);

static const nir_shader_compiler_options BUILDER_OPTIONS = { 0 };

static void store_masked(nir_builder *b, nir_def *value, unsigned location, unsigned mask,
                         unsigned component)
{
   nir_io_semantics sem = {};
   sem.location = location;
   sem.num_slots = 1;
   nir_store_output(b, value, nir_imm_int(b, 0), .base = 0, .write_mask = mask,
                    .component = component, .src_type = nir_type_float32,
                    .io_semantics = sem);
}

static void store_vec4(nir_builder *b, nir_def *value, unsigned location)
{
   store_masked(b, value, location, 0xf, 0);
}

static nir_builder start_shader(const Fixture &fixture)
{
   return nir_builder_init_simple_shader(fixture.stage, &BUILDER_OPTIONS, "%s", fixture.name);
}

static struct nir_shader *make_empty_shader(const Fixture &fixture)
{
   return start_shader(fixture).shader;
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

static struct nir_shader *make_frag_coord_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_vec4(&b, nir_load_frag_coord(&b), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static nir_def *position_x(nir_builder *b)
{
   return nir_channel(b, load_attribute(b, 0, 1), 0);
}

static void store_position(nir_builder *b, nir_def *x)
{
   nir_scalar s = nir_get_scalar(x, 0);
   store_vec4(b, vec4_of(b, s, s, s, s), VARYING_SLOT_POS);
}

static nir_def *sample_unit(nir_builder *b, nir_texop op, nir_def *coord, unsigned unit)
{
   bool has_lod_source = op == nir_texop_txb || op == nir_texop_txl;
   nir_tex_instr *tex = nir_tex_instr_create(b->shader, has_lod_source ? 2 : 1);
   tex->op = op;
   tex->texture_index = unit;
   tex->sampler_index = unit;
   tex->sampler_dim = coord->num_components == 1 ? GLSL_SAMPLER_DIM_1D : GLSL_SAMPLER_DIM_2D;
   tex->dest_type = nir_type_float32;
   tex->coord_components = coord->num_components;
   tex->src[0] = nir_tex_src_for_ssa(nir_tex_src_coord, coord);
   if (has_lod_source)
      tex->src[1] = nir_tex_src_for_ssa(
         op == nir_texop_txb ? nir_tex_src_bias : nir_tex_src_lod, nir_imm_float(b, 1.0f));
   nir_def_init(&tex->instr, &tex->def, nir_tex_instr_dest_size(tex), 32);
   nir_builder_instr_insert(b, &tex->instr);
   return &tex->def;
}

static nir_def *sample(nir_builder *b, nir_texop op, nir_def *coord)
{
   return sample_unit(b, op, coord, 0);
}

static struct nir_shader *make_tex(const Fixture &fixture, nir_texop op)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *r = sample(&b, op, load_varying(&b, bary, 0, 0, 2));
   nir_scalar s = nir_get_scalar(r, 0);
   store_vec4(&b, vec4_of(&b, s, s, s, s), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_txb_fs(const Fixture &fixture)
{
   return make_tex(fixture, nir_texop_txb);
}

static struct nir_shader *make_txl_fs(const Fixture &fixture)
{
   return make_tex(fixture, nir_texop_txl);
}

static struct nir_shader *make_tg4_fs(const Fixture &fixture)
{
   return make_tex(fixture, nir_texop_tg4);
}

static struct nir_shader *make_unsupported_alu_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_position(&b, nir_bitfield_reverse(&b, position_x(&b)));
   return finish_shader(b);
}

static struct nir_shader *make_bcsel_alu_cond_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *inner = nir_bcsel(&b, nir_flt(&b, x, nir_imm_float(&b, 0.5f)), nir_imm_true(&b),
                              nir_imm_false(&b));
   store_position(&b, nir_bcsel(&b, inner, x, nir_imm_float(&b, 1.0f)));
   return finish_shader(b);
}

static struct nir_shader *make_bcsel_undef_cond_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *pair = nir_bcsel(&b, nir_undef(&b, 2, 1), nir_vec2(&b, x, x),
                             nir_imm_vec2(&b, 1.0f, 2.0f));
   store_position(&b, nir_channel(&b, pair, 0));
   return finish_shader(b);
}

static nir_def *load_uniform_at(nir_builder *b, unsigned components, int base, nir_def *offset)
{
   return nir_load_uniform(b, components, 32, offset, .base = base, .range = 16,
                           .dest_type = nir_type_float32);
}

static nir_def *load_uniform(nir_builder *b, unsigned components, int base)
{
   return load_uniform_at(b, components, base, nir_imm_int(b, 0));
}

static struct nir_shader *make_sgpr_temps_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *zero = nir_imm_int(&b, 0);
   for (int i = 0; i < 1024; i++)
      load_uniform_at(&b, 4, 0, zero);
   store_position(&b, nir_fadd(&b, x, nir_imm_float(&b, 0.3f)));
   return finish_shader(b);
}

/* Takes all 4096 VGPR ids: 2 for the fadd of the constants, 5 for each fmod, 1 for
 * each other fadd. */
static struct nir_shader *make_vgpr_temps_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = nir_fadd(&b, nir_imm_float(&b, 1.0f), nir_imm_float(&b, 2.0f));
   for (int i = 0; i < 818; i++)
      x = nir_fmod(&b, x, x);
   for (int i = 0; i < 4; i++)
      x = nir_fadd(&b, x, x);
   nir_def *r = sample(&b, nir_texop_tex, nir_imm_vec2(&b, 0.5f, 0.25f));
   store_vec4(&b, r, FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_interp_regs_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *v = NULL;
   for (unsigned i = 0; i < 26; i++)
      v = load_varying(&b, bary, i, 0, 4);
   store_vec4(&b, v, FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_tex_1d_const_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_vec4(&b, sample(&b, nir_texop_tex, nir_imm_float(&b, 0.25f)), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_query_levels_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_tex_instr *tex = nir_tex_instr_create(b.shader, 0);
   tex->op = nir_texop_query_levels;
   tex->sampler_dim = GLSL_SAMPLER_DIM_2D;
   tex->dest_type = nir_type_int32;
   nir_def_init(&tex->instr, &tex->def, nir_tex_instr_dest_size(tex), 32);
   nir_builder_instr_insert(&b, &tex->instr);
   nir_scalar levels = nir_get_scalar(&tex->def, 0);
   store_vec4(&b, vec4_of(&b, levels, levels, levels, levels), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_partial_varying_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_vec4(&b, load_attribute(&b, 0, 4), VARYING_SLOT_POS);
   store_masked(&b, load_attribute(&b, 1, 2), VARYING_SLOT_VAR0, 0x3, 1);
   return finish_shader(b);
}

static struct nir_shader *make_varying_export_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   store_vec4(&b, load_varying(&b, bary, 0, 0, 4), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_dynamic_uniform_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   load_uniform_at(&b, 4, 3, x);
   load_uniform_at(&b, 4, 7, x);
   store_position(&b, x);
   return finish_shader(b);
}

static struct nir_shader *make_const_component_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_masked(&b, nir_imm_vec3(&b, 0.5f, 1.0f, 2.0f), VARYING_SLOT_POS, 0x7, 1);
   return finish_shader(b);
}

static nir_def *sum_of(nir_builder *b, nir_def **v, unsigned n)
{
   nir_def *s = v[0];
   for (unsigned i = 1; i < n; i++)
      s = nir_fadd(b, s, v[i]);
   return s;
}

static void add_literals(nir_builder *b, nir_def **values, nir_def **literals, unsigned n)
{
   for (unsigned i = 0; i < n; i++)
      values[i] = nir_fadd(b, values[i], literals[i]);
}

static struct nir_shader *branch_pressure(const Fixture &fixture, unsigned across_count)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *across[50], *outer[60], *outer_literals[60], *inner[50], *inner_literals[50];
   for (unsigned i = 0; i < across_count; i++)
      across[i] = nir_fadd(&b, x, x);
   for (unsigned i = 0; i < 60; i++) {
      outer[i] = x;
      outer_literals[i] = nir_imm_float(&b, 100.5f + i);
   }
   add_literals(&b, outer, outer_literals, 60);
   nir_push_if(&b, nir_ilt(&b, nir_imm_int(&b, 0), nir_imm_int(&b, 1)));
   for (unsigned i = 0; i < 50; i++) {
      inner[i] = x;
      inner_literals[i] = nir_imm_float(&b, 200.5f + i);
   }
   add_literals(&b, inner, inner_literals, 50);
   add_literals(&b, inner, inner_literals, 50);
   nir_def *then_sum = sum_of(&b, inner, 50);
   nir_push_else(&b, NULL);
   add_literals(&b, outer, outer_literals, 60);
   nir_def *else_sum = sum_of(&b, outer, 60);
   nir_pop_if(&b, NULL);
   nir_def *result = nir_if_phi(&b, then_sum, else_sum);
   if (across_count)
      result = nir_fadd(&b, result, sum_of(&b, across, across_count));
   store_position(&b, result);
   return finish_shader(b);
}

static struct nir_shader *make_ra_recovered_vs(const Fixture &fixture)
{
   return branch_pressure(fixture, 0);
}

static struct nir_shader *make_spill_vgpr_vs(const Fixture &fixture)
{
   return branch_pressure(fixture, 50);
}

/* emit_tex takes the VGPR id of the computed coord as the fixed base of its
 * result, here a register above 102. */
static struct nir_shader *make_spill_tex_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *uv = load_varying(&b, bary, 0, 0, 2);
   nir_def *color = load_varying(&b, bary, 1, 0, 1);
   nir_def *u = nir_channel(&b, uv, 0);
   for (unsigned i = 0; i < 104; i++)
      u = nir_fadd(&b, u, u);
   nir_def *texel = sample(&b, nir_texop_tex, nir_vec2(&b, u, nir_channel(&b, uv, 1)));
   nir_def *live[110];
   for (nir_def *&value : live)
      value = nir_fadd(&b, color, color);
   nir_def *sum = nir_fadd(&b, sum_of(&b, live, 110), nir_channel(&b, texel, 3));
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(sum, 0), nir_get_scalar(texel, 0),
                      nir_get_scalar(texel, 1), nir_get_scalar(texel, 2)),
              FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_spill_both_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *live[104], *literals[104];
   for (unsigned i = 0; i < 104; i++) {
      literals[i] = nir_imm_float(&b, 100.5f + i);
      live[i] = nir_fadd(&b, x, literals[i]);
   }
   add_literals(&b, live, literals, 104);
   store_position(&b, sum_of(&b, live, 104));
   return finish_shader(b);
}

/* nir_channel and nir_swizzle copy a component to a VGPR first, so the uniform
 * shaders read later components through vector ALU, nir_vec_scalars or the
 * swizzle of an ALU source, or run nir_opt_copy_prop, which folds the copy. */
static struct nir_shader *make_uniform_mvp_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *pos = load_attribute(&b, 0, 3);
   nir_def *columns[4];
   for (int i = 0; i < 4; i++)
      columns[i] = load_uniform_at(&b, 4, 0, nir_imm_int(&b, i));
   nir_def *tint = load_uniform(&b, 4, 4);
   nir_def *sum = nir_fmul(&b, columns[0], nir_channel(&b, pos, 0));
   sum = nir_ffma(&b, columns[1], nir_channel(&b, pos, 1), sum);
   sum = nir_ffma(&b, columns[2], nir_channel(&b, pos, 2), sum);
   store_vec4(&b, nir_fadd(&b, sum, columns[3]), VARYING_SLOT_POS);
   store_vec4(&b, tint, VARYING_SLOT_VAR0);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_ops_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *pos = load_attribute(&b, 0, 3);
   nir_def *x = nir_channel(&b, pos, 0);
   nir_def *u = load_uniform(&b, 4, 0);
   nir_def *v = load_uniform(&b, 4, 1);
   nir_def *w = load_uniform(&b, 3, 2);
   nir_def *s = load_uniform(&b, 1, 3);
   nir_def *t = load_uniform(&b, 1, 4);
   nir_def *diff = nir_fsub(&b, w, pos);
   nir_def *top = nir_fmax(&b, w, nir_imm_vec3(&b, 0.0f, 0.0f, 0.0f));
   nir_def *less = nir_bcsel(&b, nir_flt(&b, s, x), s, t);
   nir_def *more = nir_bcsel(&b, nir_flt(&b, x, t), t, s);
   nir_def *equal = nir_feq(&b, s, t);
   nir_scalar first = nir_get_scalar(nir_bcsel(&b, equal, x, s), 0);
   nir_scalar second = nir_get_scalar(nir_bcsel(&b, equal, t, x), 0);
   store_vec4(&b, nir_fadd(&b, u, v), VARYING_SLOT_POS);
   store_vec4(&b, nir_iand(&b, u, v), VARYING_SLOT_VAR0);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(diff, 0), nir_get_scalar(diff, 1),
                      nir_get_scalar(diff, 2), nir_get_scalar(less, 0)),
              VARYING_SLOT_VAR1);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(top, 0), nir_get_scalar(top, 1),
                      nir_get_scalar(top, 2), nir_get_scalar(more, 0)),
              VARYING_SLOT_VAR2);
   store_vec4(&b, vec4_of(&b, first, second, first, second), VARYING_SLOT_VAR3);
   return finish_shader(b);
}

/* Skips nir_lower_alu_to_scalar, which splits fdot3 into fmul and fadd. */
static struct nir_shader *make_uniform_fdot3_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *pos = load_attribute(&b, 0, 3);
   nir_def *u = load_uniform(&b, 3, 0);
   nir_scalar zxy[] = { nir_get_scalar(u, 2), nir_get_scalar(u, 0), nir_get_scalar(u, 1) };
   nir_def *direct = nir_fdot3(&b, u, pos);
   nir_def *reordered = nir_fdot3(&b, pos, nir_vec_scalars(&b, zxy, 3));
   nir_def *swizzled = nir_fdot3(&b, u, pos);
   nir_alu_instr *alu = nir_instr_as_alu(nir_def_instr(swizzled));
   for (unsigned i = 0; i < 3; i++)
      alu->src[0].swizzle[i] = (i + 1) % 3;
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(direct, 0), nir_get_scalar(reordered, 0),
                      nir_get_scalar(swizzled, 0), nir_get_scalar(direct, 0)),
              VARYING_SLOT_POS);
   nir_lower_io_to_scalar(b.shader, nir_var_shader_in, NULL, NULL);
   return b.shader;
}

static struct nir_shader *make_uniform_phi_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *before = load_uniform(&b, 1, 0);
   nir_push_if(&b, nir_ilt(&b, nir_imm_int(&b, 0), nir_imm_int(&b, 1)));
   nir_def *inside = load_uniform(&b, 1, 1);
   nir_pop_if(&b, NULL);
   nir_scalar first = nir_get_scalar(nir_if_phi(&b, inside, x), 0);
   nir_scalar second = nir_get_scalar(nir_if_phi(&b, x, before), 0);
   store_vec4(&b, vec4_of(&b, first, second, first, second), VARYING_SLOT_POS);
   return finish_shader(b);
}

/* select_loop never walks the else leg of the exit if, so the uniform is loaded
 * at its use in the latch. nir_lower_vars_to_ssa reads the phis through movs,
 * which the counter of a loop may not have. */
static struct nir_shader *make_uniform_loop_leg_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_variable *count = nir_local_variable_create(b.impl, glsl_int_type(), "count");
   nir_variable *sum = nir_local_variable_create(b.impl, glsl_float_type(), "sum");
   nir_store_var(&b, count, nir_imm_int(&b, 0), 0x1);
   nir_store_var(&b, sum, position_x(&b), 0x1);
   nir_push_loop(&b);
   nir_def *i = nir_load_var(&b, count);
   nir_push_if(&b, nir_ige(&b, i, nir_imm_int(&b, 3)));
   nir_jump(&b, nir_jump_break);
   nir_push_else(&b, NULL);
   nir_def *step = load_uniform(&b, 1, 0);
   nir_pop_if(&b, NULL);
   nir_store_var(&b, sum, nir_fadd(&b, nir_load_var(&b, sum), step), 0x1);
   nir_store_var(&b, count, nir_iadd(&b, i, nir_imm_int(&b, 1)), 0x1);
   nir_pop_loop(&b, NULL);
   store_position(&b, nir_load_var(&b, sum));
   nir_lower_vars_to_ssa(b.shader);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

/* The walk skips the else leg of the loop exit, so the store loads the uniform
 * after its own export. */
static struct nir_shader *make_uniform_leg_export_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_variable *count = nir_local_variable_create(b.impl, glsl_int_type(), "count");
   nir_store_var(&b, count, nir_imm_int(&b, 0), 0x1);
   nir_push_loop(&b);
   nir_def *i = nir_load_var(&b, count);
   nir_push_if(&b, nir_ige(&b, i, nir_imm_int(&b, 3)));
   nir_jump(&b, nir_jump_break);
   nir_push_else(&b, NULL);
   nir_def *position = load_uniform(&b, 4, 0);
   nir_pop_if(&b, NULL);
   store_vec4(&b, position, VARYING_SLOT_POS);
   nir_store_var(&b, count, nir_iadd(&b, i, nir_imm_int(&b, 1)), 0x1);
   nir_pop_loop(&b, NULL);
   nir_lower_vars_to_ssa(b.shader);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

/* The latch copy of sum loads the uniform, which the walk skipped in the else
 * leg of the loop exit. The three phis and the iadd fill the value table to 4
 * entries, so the load grows it. Without last it does not. */
static struct nir_shader *make_uniform_loop_copy_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_variable *sum = nir_local_variable_create(b.impl, glsl_float_type(), "sum");
   nir_variable *count = nir_local_variable_create(b.impl, glsl_int_type(), "count");
   nir_variable *last = nir_local_variable_create(b.impl, glsl_int_type(), "last");
   nir_store_var(&b, sum, nir_imm_float(&b, 0.0f), 0x1);
   nir_store_var(&b, count, nir_imm_int(&b, 0), 0x1);
   nir_store_var(&b, last, nir_imm_int(&b, 0), 0x1);
   nir_push_loop(&b);
   nir_def *i = nir_load_var(&b, count);
   nir_push_if(&b, nir_ige(&b, i, nir_imm_int(&b, 3)));
   nir_jump(&b, nir_jump_break);
   nir_push_else(&b, NULL);
   nir_def *step = load_uniform(&b, 1, 0);
   nir_pop_if(&b, NULL);
   nir_store_var(&b, sum, step, 0x1);
   nir_store_var(&b, last, i, 0x1);
   nir_store_var(&b, count, nir_iadd(&b, i, nir_imm_int(&b, 1)), 0x1);
   nir_pop_loop(&b, NULL);
   nir_scalar x = nir_get_scalar(nir_load_var(&b, sum), 0);
   nir_scalar y = nir_get_scalar(nir_load_var(&b, last), 0);
   store_vec4(&b, vec4_of(&b, x, y, x, y), VARYING_SLOT_POS);
   nir_lower_vars_to_ssa(b.shader);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_coord_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *color = sample(&b, nir_texop_tex, load_uniform(&b, 2, 0));
   store_vec4(&b, nir_fmul(&b, color, load_uniform(&b, 4, 1)), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The varying waits until after the sample, so emit_tex bases the result on the
 * coord (result_base, lg1xx_aco_isel.cpp:1867). */
static struct nir_shader *make_uniform_coord_varying_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *varying = load_varying(&b, bary, 0, 0, 4);
   nir_def *tint = load_uniform(&b, 4, 0);
   nir_def *color = sample(&b, nir_texop_tex, load_uniform(&b, 2, 1));
   store_vec4(&b, nir_fmul(&b, nir_fmul(&b, color, tint), varying), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The register allocator frees a wide load after the last read of its first
 * component (scan_class, lg1xx_aco_ra.cpp:383). The constants are not inline, so
 * each takes an SGPR, and those of the second channel take registers of u. */
static struct nir_shader *make_uniform_reuse_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *u = load_uniform(&b, 4, 0);
   nir_def *scale = nir_imm_vec4(&b, 0.1f, 0.2f, 0.3f, 0.4f);
   nir_def *bias = nir_imm_vec4(&b, 0.6f, 0.7f, 0.8f, 0.9f);
   store_vec4(&b, nir_ffma(&b, u, scale, bias), VARYING_SLOT_POS);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_if_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *limit = load_uniform(&b, 4, 0);
   nir_def *u = load_uniform(&b, 1, 1);
   nir_def *v = load_uniform(&b, 1, 2);
   nir_def *three = nir_imm_int(&b, 3);
   nir_def *early = nir_imm_float(&b, 0.3f);
   nir_def *late = nir_imm_float(&b, 0.7f);
   nir_push_if(&b, nir_ilt(&b, nir_channel(&b, limit, 1), three));
   nir_def *square = nir_fmul(&b, u, u);
   nir_pop_if(&b, NULL);
   nir_def *scalar = nir_if_phi(&b, u, v);
   nir_def *vector = nir_if_phi(&b, u, x);
   nir_def *product = nir_if_phi(&b, square, early);
   nir_push_if(&b, nir_ilt(&b, u, three));
   nir_pop_if(&b, NULL);
   nir_def *chained = nir_if_phi(&b, scalar, late);
   nir_def *r = nir_fadd(&b, x, scalar);
   nir_def *g = nir_fadd(&b, x, vector);
   nir_def *blue = nir_fadd(&b, x, product);
   nir_def *a = nir_fadd(&b, x, chained);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(r, 0), nir_get_scalar(g, 0), nir_get_scalar(blue, 0),
                      nir_get_scalar(a, 0)),
              VARYING_SLOT_POS);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

/* The two iadds of the nested step stay separate: select_loop marks the one
 * that feeds sum as uniform (lg1xx_aco_isel.cpp:3432), and a shared one would
 * mark the step of count too. */
static struct nir_shader *uniform_loop(const Fixture &fixture, bool nested_step)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *step = load_uniform(&b, 1, 0);
   nir_def *start = load_uniform(&b, 1, 1);
   nir_def *limit = nir_channel(&b, load_uniform(&b, 4, 2), 1);
   nir_variable *count = nir_local_variable_create(b.impl, glsl_int_type(), "count");
   nir_variable *sum = nir_local_variable_create(b.impl, glsl_int_type(), "sum");
   nir_store_var(&b, count, nir_imm_int(&b, 0), 0x1);
   nir_store_var(&b, sum, start, 0x1);
   nir_push_loop(&b);
   nir_def *i = nir_load_var(&b, count);
   nir_push_if(&b, nir_ige(&b, i, limit));
   nir_jump(&b, nir_jump_break);
   nir_pop_if(&b, NULL);
   nir_def *total = nested_step ? nir_iadd(&b, step, nir_imm_int(&b, 1))
                                : nir_iadd(&b, nir_load_var(&b, sum), step);
   nir_store_var(&b, sum, total, 0x1);
   nir_def *advance = nested_step ? nir_iadd(&b, step, nir_imm_int(&b, 1)) : step;
   nir_store_var(&b, count, nir_iadd(&b, i, advance), 0x1);
   nir_pop_loop(&b, NULL);
   store_position(&b, nir_fadd(&b, x, nir_load_var(&b, sum)));
   nir_lower_vars_to_ssa(b.shader);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_loop_vs(const Fixture &fixture)
{
   return uniform_loop(fixture, false);
}

static struct nir_shader *make_uniform_loop_nested_vs(const Fixture &fixture)
{
   return uniform_loop(fixture, true);
}

static struct nir_shader *make_uniform_loop_iadd_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *step = load_uniform(&b, 1, 0);
   nir_variable *count = nir_local_variable_create(b.impl, glsl_int_type(), "count");
   nir_variable *sum = nir_local_variable_create(b.impl, glsl_int_type(), "sum");
   nir_store_var(&b, count, nir_imm_int(&b, 0), 0x1);
   nir_store_var(&b, sum, nir_iadd(&b, step, nir_imm_int(&b, 1)), 0x1);
   nir_push_loop(&b);
   nir_def *i = nir_load_var(&b, count);
   nir_push_if(&b, nir_ige(&b, i, nir_imm_int(&b, 3)));
   nir_jump(&b, nir_jump_break);
   nir_pop_if(&b, NULL);
   nir_store_var(&b, sum, nir_iadd(&b, nir_load_var(&b, sum), nir_imm_int(&b, 1)), 0x1);
   nir_store_var(&b, count, nir_iadd(&b, i, nir_imm_int(&b, 1)), 0x1);
   nir_pop_loop(&b, NULL);
   store_position(&b, nir_fadd(&b, x, nir_load_var(&b, sum)));
   nir_lower_vars_to_ssa(b.shader);
   nir_opt_copy_prop(b.shader);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_phi_iadd_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *u = load_uniform(&b, 1, 0);
   nir_def *one = nir_imm_int(&b, 1);
   nir_push_if(&b, nir_ilt(&b, nir_imm_int(&b, 0), one));
   nir_def *next = nir_iadd(&b, u, one);
   nir_pop_if(&b, NULL);
   store_position(&b, nir_if_phi(&b, next, u));
   return finish_shader(b);
}

static struct nir_shader *make_uniform_dynamic_if_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *u = load_uniform_at(&b, 1, 3, x);
   nir_push_if(&b, nir_ilt(&b, u, nir_imm_int(&b, 3)));
   nir_pop_if(&b, NULL);
   store_position(&b, x);
   return finish_shader(b);
}

static struct nir_shader *make_uniform_tex_phi_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *color = sample(&b, nir_texop_tex, load_uniform(&b, 2, 0));
   nir_def *u = load_uniform(&b, 1, 1);
   nir_def *fallback = nir_imm_vec4(&b, 0.3f, 0.3f, 0.3f, 0.3f);
   nir_push_if(&b, nir_ilt(&b, u, nir_imm_int(&b, 3)));
   nir_pop_if(&b, NULL);
   nir_scalar s = nir_get_scalar(nir_if_phi(&b, color, fallback), 0);
   store_vec4(&b, vec4_of(&b, s, s, s, s), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_txb_const_coord_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_vec4(&b, sample(&b, nir_texop_txb, nir_imm_float(&b, 0.25f)), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* Two selects read each compare, so neither compare defers to its consumer. */
static struct nir_shader *make_compare_order_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *half = nir_imm_float(&b, 0.5f);
   nir_def *one = nir_imm_float(&b, 1.0f);
   nir_def *above = nir_flt(&b, half, x);
   nir_def *below = nir_fge(&b, one, x);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(nir_bcsel(&b, above, x, half), 0),
                      nir_get_scalar(nir_bcsel(&b, above, one, x), 0),
                      nir_get_scalar(nir_bcsel(&b, below, x, one), 0),
                      nir_get_scalar(nir_bcsel(&b, below, half, x), 0)),
              VARYING_SLOT_POS);
   return finish_shader(b);
}

static nir_def *load_flat_varying(nir_builder *b, unsigned base, unsigned component)
{
   nir_io_semantics sem = {};
   sem.location = VARYING_SLOT_VAR0 + base;
   sem.num_slots = 1;
   return nir_load_input(b, 1, 32, nir_imm_int(b, 0), .base = (int)base,
                         .component = component, .dest_type = nir_type_float32,
                         .io_semantics = sem);
}

static struct nir_shader *make_flat_varying_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_scalar x = nir_get_scalar(load_flat_varying(&b, 0, 1), 0);
   nir_scalar y = nir_get_scalar(load_flat_varying(&b, 1, 0), 0);
   store_vec4(&b, vec4_of(&b, x, y, x, y), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_vertex_id_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_position(&b, nir_load_vertex_id(&b));
   return finish_shader(b);
}

/* The uniform is SGPR temp 0 and the vertex id is VGPR temp 0. */
static struct nir_shader *make_vertex_id_uniform_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *id = nir_load_vertex_id(&b);
   store_position(&b, nir_fadd(&b, load_uniform(&b, 1, 0), id));
   return finish_shader(b);
}

/* The compares over and under have more than one user, so they are stored. */
static struct nir_shader *make_mask_forms_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *half = nir_imm_float(&b, 0.5f);
   nir_def *one = nir_imm_float(&b, 1.0f);
   nir_def *over = nir_flt(&b, half, x);
   nir_def *under = nir_flt(&b, x, one);
   nir_def *both = nir_iand(&b, over, under);
   nir_def *deferred = nir_bcsel(&b, nir_fge(&b, half, x), x, one);
   nir_def *stored = nir_fadd(&b, nir_bcsel(&b, over, half, x), nir_b2f32(&b, under));
   nir_def *combined = nir_fadd(&b, nir_bcsel(&b, both, x, half), nir_b2f32(&b, both));
   nir_def *signs = nir_fadd(&b, nir_fsign(&b, x), nir_isign(&b, x));
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(deferred, 0), nir_get_scalar(stored, 0),
                      nir_get_scalar(combined, 0), nir_get_scalar(signs, 0)),
              VARYING_SLOT_POS);
   return finish_shader(b);
}

static nir_def *varying_x(nir_builder *b)
{
   nir_def *bary = nir_load_barycentric_pixel(b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   return load_varying(b, bary, 0, 0, 1);
}

static struct nir_shader *make_mask_discard_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = varying_x(&b);
   nir_def *half = nir_imm_float(&b, 0.5f);
   nir_def *over = nir_flt(&b, half, x);
   nir_def *under = nir_flt(&b, x, nir_imm_float(&b, 0.25f));
   nir_terminate_if(&b, nir_fge(&b, half, x));
   nir_terminate_if(&b, over);
   nir_terminate_if(&b, nir_ior(&b, over, under));
   nir_scalar s = nir_get_scalar(nir_bcsel(&b, under, x, half), 0);
   store_vec4(&b, vec4_of(&b, s, s, s, s), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* Each fsign takes two of the 42 mask pairs. */
static nir_def *sign_chain(nir_builder *b, nir_def *x, unsigned count)
{
   for (unsigned i = 0; i < count; i++)
      x = nir_fsign(b, x);
   return x;
}

static nir_def *select_deferred(nir_builder *b, nir_def *x)
{
   return nir_bcsel(b, nir_flt(b, x, nir_imm_float(b, 0.5f)), x, nir_imm_float(b, 1.0f));
}

static struct nir_shader *make_mask_pool_full_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_position(&b, sign_chain(&b, position_x(&b), 21));
   return finish_shader(b);
}

static struct nir_shader *make_mask_pool_over_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_position(&b, sign_chain(&b, select_deferred(&b, position_x(&b)), 21));
   return finish_shader(b);
}

static struct nir_shader *make_mask_pool_select_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_position(&b, select_deferred(&b, sign_chain(&b, position_x(&b), 21)));
   return finish_shader(b);
}

static struct nir_shader *make_mask_pool_discard_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = varying_x(&b);
   nir_def *over = nir_flt(&b, nir_imm_float(&b, 0.5f), x);
   nir_def *under = nir_flt(&b, x, nir_imm_float(&b, 0.25f));
   nir_scalar s = nir_get_scalar(sign_chain(&b, x, 20), 0);
   nir_terminate_if(&b, nir_ior(&b, over, under));
   store_vec4(&b, vec4_of(&b, s, s, s, s), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The compare has two users, so it is stored in the mask pair pool. Nothing else
 * reads the values of the constant coord. */
static struct nir_shader *make_vtf_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *pos = load_attribute(&b, 0, 3);
   nir_def *x = nir_channel(&b, pos, 0);
   nir_def *half = nir_imm_float(&b, 0.5f);
   nir_def *over = nir_flt(&b, half, x);
   nir_def *first = sample_unit(&b, nir_texop_tex, load_attribute(&b, 1, 2), 1);
   nir_def *lit = nir_bcsel(&b, over, nir_channel(&b, first, 0), x);
   nir_def *second = sample(&b, nir_texop_tex, nir_imm_vec2(&b, 0.3f, 0.7f));
   nir_def *dark = nir_bcsel(&b, over, nir_channel(&b, second, 1), half);
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(lit, 0), nir_get_scalar(dark, 0), nir_get_scalar(pos, 1),
                      nir_get_scalar(pos, 2)),
              VARYING_SLOT_POS);
   return finish_shader(b);
}

static struct nir_shader *make_vtf_leg_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = position_x(&b);
   nir_def *uv = load_attribute(&b, 1, 2);
   nir_def *flat = nir_imm_float(&b, 0.3f);
   nir_push_if(&b, nir_ilt(&b, load_uniform(&b, 1, 0), nir_imm_int(&b, 3)));
   nir_def *height = nir_fadd(&b, x, nir_channel(&b, sample(&b, nir_texop_tex, uv), 0));
   nir_pop_if(&b, NULL);
   store_position(&b, nir_if_phi(&b, height, flat));
   return finish_shader(b);
}

/* The compare has two users, so it is stored before the first attribute load. */
static struct nir_shader *make_probe_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *low = nir_ilt(&b, load_uniform(&b, 1, 0), nir_imm_int(&b, 3));
   nir_def *pos = load_attribute(&b, 0, 3);
   nir_def *uv = load_attribute(&b, 1, 2);
   nir_def *first = nir_bcsel(&b, low, nir_channel(&b, pos, 0), nir_channel(&b, uv, 0));
   nir_def *second = nir_bcsel(&b, low, nir_channel(&b, uv, 1), nir_channel(&b, pos, 1));
   store_vec4(&b,
              vec4_of(&b, nir_get_scalar(first, 0), nir_get_scalar(second, 0),
                      nir_get_scalar(pos, 2), nir_get_scalar(pos, 2)),
              VARYING_SLOT_POS);
   return finish_shader(b);
}

/* Takes 4095 of the 4096 VGPR ids before the attribute load, counted as in
 * make_vgpr_temps_fs. */
static struct nir_shader *make_probe_no_vgpr_vs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *x = nir_fadd(&b, nir_imm_float(&b, 1.0f), nir_imm_float(&b, 2.0f));
   for (int i = 0; i < 818; i++)
      x = nir_fmod(&b, x, x);
   for (int i = 0; i < 3; i++)
      x = nir_fadd(&b, x, x);
   store_position(&b, position_x(&b));
   return finish_shader(b);
}

/* The tint waits at every read, and its first use comes before the second coord
 * loads. */
static struct nir_shader *make_multitex_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *tint = load_varying(&b, bary, 2, 0, 4);
   nir_def *base = sample_unit(&b, nir_texop_tex, load_varying(&b, bary, 0, 0, 2), 7);
   nir_def *lit = nir_fadd(&b, nir_channel(&b, base, 0), nir_channel(&b, tint, 0));
   nir_def *detail = sample_unit(&b, nir_texop_tex, load_varying(&b, bary, 1, 0, 2), 1);
   nir_def *tone = sample_unit(&b, nir_texop_tex, nir_imm_vec2(&b, 0.3f, 0.7f), 7);
   nir_def *color = nir_fadd(&b, nir_fmul(&b, base, detail), tone);
   store_vec4(&b, nir_fadd(&b, nir_fmul(&b, color, tint), nir_replicate(&b, lit, 4)),
              FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_tex_unit(const Fixture &fixture, unsigned unit)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *coord = load_varying(&b, bary, 0, 0, 2);
   store_vec4(&b, sample_unit(&b, nir_texop_tex, coord, unit), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_multitex_one_unit_fs(const Fixture &fixture)
{
   return make_tex_unit(fixture, 2);
}

static struct nir_shader *make_multitex_unit_zero_fs(const Fixture &fixture)
{
   return make_tex_unit(fixture, 0);
}

static struct nir_shader *make_multitex_unit_range_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *coord = load_varying(&b, bary, 0, 0, 2);
   nir_def *base = sample_unit(&b, nir_texop_tex, coord, 0);
   store_vec4(&b, nir_fmul(&b, base, sample_unit(&b, nir_texop_tex, coord, 8)),
              FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The coord has one component, so it is rejected before the unit is. */
static struct nir_shader *make_multitex_1d_const_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   store_vec4(&b, sample_unit(&b, nir_texop_tex, nir_imm_float(&b, 0.25f), 8), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

static struct nir_shader *make_multitex_leg_fs(const Fixture &fixture)
{
   nir_builder b = start_shader(fixture);
   nir_def *bary = nir_load_barycentric_pixel(&b, 32, .interp_mode = INTERP_MODE_SMOOTH);
   nir_def *base = nir_channel(
      &b, sample(&b, nir_texop_tex, load_varying(&b, bary, 0, 0, 2)), 0);
   nir_def *plain = nir_imm_float(&b, 0.3f);
   nir_push_if(&b, nir_ilt(&b, load_uniform(&b, 1, 0), nir_imm_int(&b, 3)));
   nir_def *detail = sample_unit(&b, nir_texop_tex, load_varying(&b, bary, 1, 0, 2), 2);
   nir_def *mixed = nir_fadd(&b, base, nir_channel(&b, detail, 0));
   nir_pop_if(&b, NULL);
   nir_scalar s = nir_get_scalar(nir_if_phi(&b, mixed, plain), 0);
   store_vec4(&b, vec4_of(&b, s, s, s, s), FRAG_RESULT_DATA0);
   return finish_shader(b);
}

/* The seed fixtures, the same names the xtask manifest lists. A test pins the
 * two lists agree. */
static const Fixture FIXTURES[] = {
   { "p4-trivial-vs", MESA_SHADER_VERTEX, make_empty_shader },
   { "p4-trivial-fs", MESA_SHADER_FRAGMENT, make_empty_shader },
   { "alu-vs", MESA_SHADER_VERTEX, make_alu_vs },
   { "alu-fs", MESA_SHADER_FRAGMENT, make_alu_fs },
   { "frag-coord-fs", MESA_SHADER_FRAGMENT, make_frag_coord_fs },
   { "txb-fs", MESA_SHADER_FRAGMENT, make_txb_fs },
   { "txl-fs", MESA_SHADER_FRAGMENT, make_txl_fs },
   { "tg4-fs", MESA_SHADER_FRAGMENT, make_tg4_fs },
   { "unsupported-alu-vs", MESA_SHADER_VERTEX, make_unsupported_alu_vs },
   { "bcsel-alu-cond-vs", MESA_SHADER_VERTEX, make_bcsel_alu_cond_vs },
   { "bcsel-undef-cond-vs", MESA_SHADER_VERTEX, make_bcsel_undef_cond_vs },
   { "sgpr-temps-vs", MESA_SHADER_VERTEX, make_sgpr_temps_vs },
   { "vgpr-temps-fs", MESA_SHADER_FRAGMENT, make_vgpr_temps_fs },
   { "interp-regs-fs", MESA_SHADER_FRAGMENT, make_interp_regs_fs },
   { "dynamic-uniform-vs", MESA_SHADER_VERTEX, make_dynamic_uniform_vs },
   { "dynamic-uniform-no-fix-vs", MESA_SHADER_VERTEX, make_dynamic_uniform_vs },
   { "const-component-vs", MESA_SHADER_VERTEX, make_const_component_vs },
   { "ra-recovered-vs", MESA_SHADER_VERTEX, make_ra_recovered_vs },
   { "spill-vgpr-vs", MESA_SHADER_VERTEX, make_spill_vgpr_vs },
   { "spill-both-vs", MESA_SHADER_VERTEX, make_spill_both_vs },
   { "spill-tex-fs", MESA_SHADER_FRAGMENT, make_spill_tex_fs },
   { "uniform-mvp-vs", MESA_SHADER_VERTEX, make_uniform_mvp_vs },
   { "uniform-ops-vs", MESA_SHADER_VERTEX, make_uniform_ops_vs },
   { "uniform-fdot3-vs", MESA_SHADER_VERTEX, make_uniform_fdot3_vs },
   { "uniform-phi-vs", MESA_SHADER_VERTEX, make_uniform_phi_vs },
   { "uniform-loop-leg-vs", MESA_SHADER_VERTEX, make_uniform_loop_leg_vs },
   { "uniform-coord-fs", MESA_SHADER_FRAGMENT, make_uniform_coord_fs },
   { "uniform-coord-varying-fs", MESA_SHADER_FRAGMENT, make_uniform_coord_varying_fs },
   { "uniform-reuse-vs", MESA_SHADER_VERTEX, make_uniform_reuse_vs },
   { "uniform-if-vs", MESA_SHADER_VERTEX, make_uniform_if_vs },
   { "uniform-loop-vs", MESA_SHADER_VERTEX, make_uniform_loop_vs },
   { "uniform-loop-nested-vs", MESA_SHADER_VERTEX, make_uniform_loop_nested_vs },
   { "uniform-phi-iadd-vs", MESA_SHADER_VERTEX, make_uniform_phi_iadd_vs },
   { "uniform-loop-iadd-vs", MESA_SHADER_VERTEX, make_uniform_loop_iadd_vs },
   { "uniform-tex-phi-fs", MESA_SHADER_FRAGMENT, make_uniform_tex_phi_fs },
   { "uniform-dynamic-if-vs", MESA_SHADER_VERTEX, make_uniform_dynamic_if_vs },
   { "uniform-leg-export-vs", MESA_SHADER_VERTEX, make_uniform_leg_export_vs },
   { "varying-export-fs", MESA_SHADER_FRAGMENT, make_varying_export_fs },
   { "partial-varying-vs", MESA_SHADER_VERTEX, make_partial_varying_vs },
   { "uniform-loop-copy-vs", MESA_SHADER_VERTEX, make_uniform_loop_copy_vs },
   { "tex-1d-const-fs", MESA_SHADER_FRAGMENT, make_tex_1d_const_fs },
   { "query-levels-fs", MESA_SHADER_FRAGMENT, make_query_levels_fs },
   { "txb-degrade-fs", MESA_SHADER_FRAGMENT, make_txb_fs },
   { "txl-degrade-fs", MESA_SHADER_FRAGMENT, make_txl_fs },
   { "txb-degrade-const-coord-fs", MESA_SHADER_FRAGMENT, make_txb_const_coord_fs },
   { "compare-order-vs", MESA_SHADER_VERTEX, make_compare_order_vs },
   { "compare-order-reg-vs", MESA_SHADER_VERTEX, make_compare_order_vs },
   { "flat-varying-fs", MESA_SHADER_FRAGMENT, make_flat_varying_fs },
   { "flat-fetch-fs", MESA_SHADER_FRAGMENT, make_flat_varying_fs },
   { "flat-reject-fs", MESA_SHADER_FRAGMENT, make_flat_varying_fs },
   { "vertex-id-vs", MESA_SHADER_VERTEX, make_vertex_id_vs },
   { "vertex-id-init-vs", MESA_SHADER_VERTEX, make_vertex_id_vs },
   { "vertex-id-uniform-init-vs", MESA_SHADER_VERTEX, make_vertex_id_uniform_vs },
   { "mask-forms-vs", MESA_SHADER_VERTEX, make_mask_forms_vs },
   { "mask-forms-pair-vs", MESA_SHADER_VERTEX, make_mask_forms_vs },
   { "mask-forms-gpupair-vs", MESA_SHADER_VERTEX, make_mask_forms_vs },
   { "mask-discard-fs", MESA_SHADER_FRAGMENT, make_mask_discard_fs },
   { "mask-discard-pair-fs", MESA_SHADER_FRAGMENT, make_mask_discard_fs },
   { "mask-pool-full-vs", MESA_SHADER_VERTEX, make_mask_pool_full_vs },
   { "mask-pool-over-vs", MESA_SHADER_VERTEX, make_mask_pool_over_vs },
   { "mask-pool-select-vs", MESA_SHADER_VERTEX, make_mask_pool_select_vs },
   { "mask-pool-discard-fs", MESA_SHADER_FRAGMENT, make_mask_pool_discard_fs },
   { "vtf-vs", MESA_SHADER_VERTEX, make_vtf_vs },
   { "vtf-pair-vs", MESA_SHADER_VERTEX, make_vtf_vs },
   { "vtf-off-vs", MESA_SHADER_VERTEX, make_vtf_vs },
   { "vtf-leg-vs", MESA_SHADER_VERTEX, make_vtf_leg_vs },
   { "multitex-fs", MESA_SHADER_FRAGMENT, make_multitex_fs },
   { "multitex-off-fs", MESA_SHADER_FRAGMENT, make_multitex_fs },
   { "multitex-one-unit-fs", MESA_SHADER_FRAGMENT, make_multitex_one_unit_fs },
   { "multitex-unit-zero-fs", MESA_SHADER_FRAGMENT, make_multitex_unit_zero_fs },
   { "multitex-unit-range-fs", MESA_SHADER_FRAGMENT, make_multitex_unit_range_fs },
   { "multitex-1d-const-fs", MESA_SHADER_FRAGMENT, make_multitex_1d_const_fs },
   { "multitex-leg-fs", MESA_SHADER_FRAGMENT, make_multitex_leg_fs },
   { "probe-scalar-vs", MESA_SHADER_VERTEX, make_uniform_mvp_vs },
   { "probe-mask-vs", MESA_SHADER_VERTEX, make_probe_vs },
   { "probe-vtf-vs", MESA_SHADER_VERTEX, make_vtf_vs },
   { "probe-off-vs", MESA_SHADER_VERTEX, make_probe_vs },
   { "probe-flat-fs", MESA_SHADER_FRAGMENT, make_flat_varying_fs },
   { "probe-no-vgpr-vs", MESA_SHADER_VERTEX, make_probe_no_vgpr_vs },
   { "ra-no-fallback-vs", MESA_SHADER_VERTEX, make_ra_recovered_vs },
   { "wide-alias-off-vs", MESA_SHADER_VERTEX, make_uniform_reuse_vs },
   { "wide-alias-off-later-vs", MESA_SHADER_VERTEX, make_uniform_mvp_vs },
   { "dump-alu-vs", MESA_SHADER_VERTEX, make_alu_vs },
   { "dump-uniform-if-vs", MESA_SHADER_VERTEX, make_uniform_if_vs },
   { "dump-mask-discard-fs", MESA_SHADER_FRAGMENT, make_mask_discard_fs },
   { "dump-unsupported-alu-vs", MESA_SHADER_VERTEX, make_unsupported_alu_vs },
   { "cfg-alu-vs", MESA_SHADER_VERTEX, make_alu_vs },
   { "cfg-uniform-if-vs", MESA_SHADER_VERTEX, make_uniform_if_vs },
   { "cfg-uniform-loop-vs", MESA_SHADER_VERTEX, make_uniform_loop_vs },
   { "cfg-mask-discard-fs", MESA_SHADER_FRAGMENT, make_mask_discard_fs },
   { "cfg-uniform-coord-fs", MESA_SHADER_FRAGMENT, make_uniform_coord_fs },
   { "cfg-ra-no-fallback-vs", MESA_SHADER_VERTEX, make_ra_recovered_vs },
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
      nir_validate_shader(nir, fx.name);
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
      printf("rejected\n");
      free(data);
      return 0;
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
