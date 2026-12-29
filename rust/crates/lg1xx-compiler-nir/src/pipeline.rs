//! The NIR compile pipeline and the C ABI bridge.
//!
//! `compile_nir` chains the NIR pipeline stages, ported from the C++
//! `lg1xx_aco_pipeline.cpp` `compile_nir`: instruction selection (the
//! `select_nir` walk skeleton), the structural validation the core register
//! allocator requires, scheduling, the env-gated undef-temp init, the
//! liveness register allocator and assembly. `lg1xx_aco_compile_nir` is the
//! `extern "C"` entry the Gallium driver calls. It compiles into a fresh
//! buffer and hands the caller a block the C side owns and releases with
//! `free`.
//!
//! Even an empty `LG1XX_DUMP_IR` or a value of `0` enables the dump before
//! scheduling (`lg1xx_aco_pipeline.cpp:127-131`).

use std::fmt;

use lg1xx_compiler_core::asm::{AsmError, assemble};
use lg1xx_compiler_core::ir::{Opcode, Operand, Program, SpecialReg, validate};
use lg1xx_compiler_core::ra::{
    AllocResult, RaError, RaOptions, allocate_registers_liveness, init_undef_temps,
};
use lg1xx_compiler_core::sched::{TempUseBeforeDef, schedule};
use lg1xx_nir_bindings::generated::{mesa_shader_stage_MESA_SHADER_VERTEX, nir_shader};

use crate::isel::{Select, select_nir};

/// The NIR pipeline failed. `Select`, `Sched`, `Ra` and `Asm` name the C++
/// `compile_nir` false returns, so a caller can tell which stage went wrong.
/// `InvalidProgram` is a Rust addition: the core register allocator requires
/// `ir::validate` to pass first, which the C++ `compile_nir` does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NirCompileError {
    /// `select_nir` rejected the shader, the C++ `select_nir` false return, with
    /// the reason naming the unsupported NIR feature.
    Select(Select),
    /// The selected program failed the structural validation `ir::validate`
    /// enforces before the register allocator.
    InvalidProgram,
    /// The scheduler rejected a temp read before its first definition.
    Sched(TempUseBeforeDef),
    /// Register allocation failed, a class peak exceeded the ISA register bound.
    Ra(RaError),
    /// Assembly failed.
    Asm(AsmError),
}

/// Compile a NIR shader to `LG1xx` machine dwords: select, the structural
/// validation, schedule, the env-gated undef-temp init, allocate (liveness) and
/// assemble, appending the words to `out`. Returns the register allocation on
/// success.
///
/// The shader is mutable because `select_nir` runs the divergence analysis,
/// which writes divergent and loop flags into the impl in place, the C++
/// `compile_nir` takes a `struct nir_shader *` for the same reason.
///
/// The `LG1XX_RA_UNDEF_TEMP` knob, default off, zeroes temps that are only
/// read before the register allocator runs, the C++ `init_undef_temps` gate,
/// and prints a line for each. `LG1XX_RA_FALLBACK` and
/// `LG1XX_RA_WIDE_ALIAS_FIX`, both default on, set the allocator options.
///
/// # Errors
///
/// A [`NirCompileError`] naming the failing stage: the instruction selection,
/// the structural validation, the scheduler, the register allocator or the
/// assembler.
pub fn compile_nir(
    nir: &mut nir_shader,
    out: &mut Vec<u32>,
    attr_src_formats: &[u32],
) -> Result<AllocResult, NirCompileError> {
    let mut selected = select_nir(nir, attr_src_formats).map_err(NirCompileError::Select)?;
    if lg1xx_knobs::read("LG1XX_DUMP_IR") == Some(lg1xx_knobs::KnobValue::Bool(true)) {
        dump_program(nir, &selected);
    }
    if !validate(&selected) {
        return Err(NirCompileError::InvalidProgram);
    }
    schedule(&mut selected).map_err(|err| {
        lg1xx_log::stderr(format_args!("{err}\n"));
        NirCompileError::Sched(err)
    })?;
    // T-RA-UNDEF-TEMP (lg1xx_aco_pipeline.cpp:136-137): the default-off gate,
    // the rule the single owner lg1xx_knobs::truthy_whole carries.
    let uv = std::env::var_os("LG1XX_RA_UNDEF_TEMP");
    if lg1xx_knobs::truthy_whole(uv.as_deref().map(std::ffi::OsStr::as_encoded_bytes)) {
        for init in init_undef_temps(&mut selected) {
            lg1xx_log::stderr(format_args!("{init}\n"));
        }
    }
    let alloc = allocate_registers_liveness(&selected, ra_options()).map_err(|err| {
        lg1xx_log::stderr(format_args!("{err}\n"));
        NirCompileError::Ra(err)
    })?;
    if let Some((sgprs, vgprs)) = alloc.linear_peaks {
        lg1xx_log::stderr(format_args!(
            "lg1xx aco: RA recovered by CFG liveness/coloring (linear s/v peak {sgprs}/{vgprs} -> {}/{})\n",
            alloc.num_sgprs, alloc.num_vgprs
        ));
    }
    assemble(&selected, &alloc, out).map_err(NirCompileError::Asm)?;
    Ok(alloc)
}

/// The pure parse of the two allocator switches, each `None` when unset. The C++
/// cuts the fallback value to 32 bits (`lg1xx_aco_ra.cpp:98`).
fn ra_options_from_values(fallback: Option<&[u8]>, wide_alias_fix: Option<&[u8]>) -> RaOptions {
    RaOptions {
        coloring_fallback: lg1xx_knobs::env_uint(fallback, 1) & u64::from(u32::MAX) != 0,
        wide_alias_fix: !lg1xx_knobs::off_string(wide_alias_fix),
    }
}

/// The allocator options the environment asks for.
fn ra_options() -> RaOptions {
    let fallback = std::env::var_os("LG1XX_RA_FALLBACK");
    let wide_alias_fix = std::env::var_os("LG1XX_RA_WIDE_ALIAS_FIX");
    ra_options_from_values(
        fallback.as_deref().map(std::ffi::OsStr::as_encoded_bytes),
        wide_alias_fix
            .as_deref()
            .map(std::ffi::OsStr::as_encoded_bytes),
    )
}

fn opcode_name(op: Opcode) -> &'static str {
    match op {
        Opcode::SEndpgm => "s_endpgm",
        Opcode::SWaitcnt => "s_waitcnt",
        Opcode::SLoadDwordx4 => "s_load_dwordx4",
        Opcode::SLoadDwordx8 => "s_load_dwordx8",
        Opcode::SMovB32 => "s_mov_b32",
        Opcode::SMovB64 => "s_mov_b64",
        Opcode::SWqmB64 => "s_wqm_b64",
        Opcode::SAndB64 => "s_and_b64",
        Opcode::VMovB32 => "v_mov_b32",
        Opcode::VAddU32 => "v_add_u32",
        Opcode::VAddF32 => "v_add_f32",
        Opcode::VSubF32 => "v_sub_f32",
        Opcode::VMulF32 => "v_mul_f32",
        Opcode::VMadF32 => "v_mad_f32",
        Opcode::VFmaF32 => "v_fma_f32",
        Opcode::Exp => "exp",
        Opcode::BufferLoadFormatXy => "buffer_load_format_xy",
        Opcode::BufferLoadFormatXyzw => "buffer_load_format_xyzw",
        Opcode::ImageSample => "image_sample",
        Opcode::InterpP1 => "interp_p1",
        Opcode::InterpP2 => "interp_p2",
        _ => "?",
    }
}

struct IrOperand(Operand);

impl fmt::Display for IrOperand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Operand::None => f.write_str("-"),
            Operand::Temp { id, class } => write!(f, "{}{id}", class.letter()),
            Operand::Fixed { phys, class } => write!(f, "F{}{phys}", class.letter()),
            Operand::ImmI32(value) => write!(f, "i{value}"),
            Operand::ImmF32(value) => write!(f, "f{value}"),
            Operand::Special(reg) => f.write_str(match reg {
                SpecialReg::M0 => "sp0",
                SpecialReg::Vcc => "sp1",
                SpecialReg::Exec => "sp2",
                SpecialReg::Scc => "sp3",
            }),
        }
    }
}

fn dump_program(nir: &nir_shader, program: &Program) {
    let stage = if nir.info.stage() == mesa_shader_stage_MESA_SHADER_VERTEX {
        "VS"
    } else {
        "FS"
    };
    lg1xx_log::stderr(format_args!("[dbg-ir] stage={stage}\n"));
    for (bi, block) in program.blocks.iter().enumerate() {
        for (ii, ins) in block.instructions.iter().enumerate() {
            let op = opcode_name(ins.opcode);
            let dst = IrOperand(ins.dst);
            let [s0, s1, s2, s3] = ins.src.map(IrOperand);
            let [aux0, aux1, aux2, aux3] = ins.aux;
            lg1xx_log::stderr(format_args!(
                "  [{bi}.{ii}] {op} dst={dst} src0={s0} src1={s1} src2={s2} src3={s3} aux={aux0},{aux1},{aux2},{aux3}\n"
            ));
        }
    }
}

/// Compile a NIR shader across the C ABI, the entry the Gallium driver calls.
///
/// On success writes the machine dwords to a freshly allocated block through
/// `code`, the dword count through `num_dwords`, the register peaks through
/// `num_sgprs` and `num_vgprs`, and `scratch_size` (always 0, spill is
/// unsupported). On failure returns false and leaves the out-params untouched.
///
/// The shader is mutated during the compile: `select_nir` runs the divergence
/// analysis, which writes divergent and loop flags into the impl in place, the
/// C++ `lg1xx_aco_compile_nir` takes a `struct nir_shader *` and the Gallium
/// driver declares this entry with a mutable pointer for the same reason.
///
/// # Safety
///
/// `nir` must point to a valid, fully lowered `nir_shader` that the caller
/// grants write access to for the duration of the call. `code`,
/// `num_dwords`, `num_sgprs`, `num_vgprs` and `scratch_size` must be valid
/// writable `u32` slots. When `num_attr_formats` is non-zero,
/// `attr_src_formats` must point to that many readable `u32`. The block
/// written through `code` comes from the global allocator. The C side may
/// release it with `free` only if nothing in the link graph sets a custom
/// `#[global_allocator]`, so the default global allocator stays in use. On the
/// `x86_64` host and `loongarch64` that default is the system `malloc`.
#[expect(
    clippy::similar_names,
    reason = "SGPR and VGPR are parallel register files, the num_sgprs/num_vgprs out-params mirror the C++ signature"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lg1xx_aco_compile_nir(
    nir: *mut nir_shader,
    code: *mut *mut u32,
    num_dwords: *mut u32,
    num_sgprs: *mut u32,
    num_vgprs: *mut u32,
    scratch_size: *mut u32,
    attr_src_formats: *const u32,
    num_attr_formats: u32,
) -> bool {
    // SAFETY: the caller guarantees `nir` points to a valid shader and grants
    // write access for the call, which the divergence analysis needs.
    let nir = unsafe { &mut *nir };

    let attr: &[u32] = if num_attr_formats == 0 {
        &[]
    } else {
        // INFALLIBLE: u32 fits usize on every supported target (the x86_64
        // host and loongarch64), so try_from cannot fail. The arm is the
        // clippy-clean alternative to an `as` cast.
        let Ok(attr_len) = usize::try_from(num_attr_formats) else {
            return false;
        };
        // SAFETY: num_attr_formats is non-zero and, per the caller's safety
        // contract, attr_src_formats points to that many readable u32.
        unsafe { std::slice::from_raw_parts(attr_src_formats, attr_len) }
    };

    let mut words: Vec<u32> = Vec::new();
    let Ok(alloc) = compile_nir(nir, &mut words, attr) else {
        return false;
    };

    let n = words.len();
    // A compiled shader always ends in s_endpgm, so a successful compile is
    // never empty. This guard keeps the alloc below from a zero-sized layout,
    // which GlobalAlloc::alloc makes undefined behavior. The C++ reference
    // calls malloc(0), which has no such requirement.
    if n == 0 {
        return false;
    }
    // INFALLIBLE: a compiled shader is far below 2^32 dwords, so the count
    // fits u32. The arm is the clippy-clean alternative to an `as` cast.
    let Ok(dword_count) = u32::try_from(n) else {
        return false;
    };
    let Ok(layout) = std::alloc::Layout::array::<u32>(n) else {
        // INFALLIBLE: n * 4 overflows usize only above 2^61 dwords, impossible
        // for a shader. The arm is the clippy-clean alternative to an `as`.
        return false;
    };
    // SAFETY: n is at least one, so Layout::array::<u32>(n) has a non-zero size
    // and a power-of-two alignment, the two conditions alloc requires. The C
    // side frees this block with free. See the function safety doc.
    let ptr = unsafe { std::alloc::alloc(layout) };
    if ptr.is_null() {
        return false;
    }
    #[expect(
        clippy::cast_ptr_alignment,
        reason = "Layout::array::<u32> allocated the block with u32 alignment, so the *mut u8 to *mut u32 cast is sound"
    )]
    let dst = ptr.cast::<u32>();
    // SAFETY: dst points to n freshly allocated u32 slots and words holds n
    // u32, the two regions do not overlap.
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), dst, n) };

    // SAFETY: code is a caller-owned writable slot, written exactly once here.
    unsafe { *code = dst };
    // SAFETY: num_dwords is a caller-owned writable slot, written once here.
    unsafe { *num_dwords = dword_count };
    // SAFETY: num_sgprs is a caller-owned writable slot, written once here.
    unsafe { *num_sgprs = alloc.num_sgprs };
    // SAFETY: num_vgprs is a caller-owned writable slot, written once here.
    unsafe { *num_vgprs = alloc.num_vgprs };
    // SAFETY: scratch_size is a caller-owned writable slot, written once here.
    unsafe { *scratch_size = 0 };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{block, entrypoint_shader, wire_forward};
    use lg1xx_nir_bindings::generated::nir_shader;

    /// A shader the walk selects into a single `s_endpgm`: an entrypoint whose
    /// body is one empty block. The select walk appends the terminator. The
    /// shader comes back mutable because `compile_nir` and the divergence
    /// analysis write into it.
    fn trivial_shader() -> &'static mut nir_shader {
        let (nir, impl_) = entrypoint_shader();
        let b = block();
        wire_forward(&mut impl_.body, &mut [&mut b.cf_node.node]);
        nir
    }

    #[test]
    fn dump_negative_integer() {
        assert_eq!(IrOperand(Operand::ImmI32(-1)).to_string(), "i-1");
    }

    #[test]
    fn dump_other_opcodes() {
        for (op, expected) in [
            (Opcode::SLoadDwordx8, "s_load_dwordx8"),
            (Opcode::SWqmB64, "s_wqm_b64"),
            (Opcode::SAndB64, "s_and_b64"),
            (Opcode::VSubF32, "v_sub_f32"),
            (Opcode::VMadF32, "v_mad_f32"),
            (Opcode::VFmaF32, "v_fma_f32"),
            (Opcode::ImageSample, "image_sample"),
        ] {
            assert_eq!(opcode_name(op), expected);
        }
    }

    #[test]
    fn dump_other_operands() {
        let scc = IrOperand(Operand::Special(SpecialReg::Scc));
        assert_eq!(scc.to_string(), "sp3");
        let floats = [
            (0.5, "f0.5"),
            (-0.5, "f-0.5"),
            (1.0, "f1"),
            (-1.0, "f-1"),
            (2.0, "f2"),
            (-2.0, "f-2"),
            (4.0, "f4"),
            (-4.0, "f-4"),
        ];
        assert_eq!(floats.len(), crate::isel::INLINE_FLOAT_BITS.len());
        for (value, expected) in floats {
            assert_eq!(IrOperand(Operand::ImmF32(value)).to_string(), expected);
        }
    }

    #[test]
    fn ra_options_parse_both_switches() {
        let fallback = |raw| ra_options_from_values(raw, None).coloring_fallback;
        for on in [None, Some(&b""[..]), Some(b"1"), Some(b"-1")] {
            assert!(fallback(on), "{on:?}");
        }
        for off in [&b"0"[..], b"0x0", b"off", b"4294967296"] {
            assert!(!fallback(Some(off)), "{off:?}");
        }
        assert!(ra_options_from_values(None, Some(b"1")).wide_alias_fix);
        assert!(!ra_options_from_values(None, Some(b"Off")).wide_alias_fix);
        assert_eq!(ra_options_from_values(None, None), RaOptions::default());
    }

    #[test]
    fn compile_nir_chains_select_sched_ra_assemble() {
        let nir = trivial_shader();
        let mut out: Vec<u32> = Vec::new();
        let alloc = compile_nir(nir, &mut out, &[]).expect("a trivial shader selects");
        // The walk emits one s_endpgm: one word, the SOPP endpgm opcode byte
        // 0x01, and no register destination, so both register peaks are zero.
        assert_eq!(out.len(), 1);
        assert_eq!(out[0] & 0xFF, 0x01);
        assert_eq!(alloc.num_sgprs, 0);
        assert_eq!(alloc.num_vgprs, 0);
    }

    #[test]
    #[expect(
        clippy::similar_names,
        reason = "SGPR and VGPR are parallel register files, the num_sgprs/num_vgprs locals mirror the C++ out-params"
    )]
    fn bridge_compiles_a_trivial_shader_and_fills_the_out_params() {
        let nir = trivial_shader();
        let mut code: *mut u32 = std::ptr::null_mut();
        let mut num_dwords = 0u32;
        let mut num_sgprs = 0u32;
        let mut num_vgprs = 0u32;
        let mut scratch_size = 0u32;
        // SAFETY: the test supplies a valid nir_shader and writable u32 slots,
        // meeting the bridge's safety contract. `nir` is a valid mutable
        // reference, so `*nir` is a valid `nir_shader` place to take a mutable
        // raw pointer to, and the test grants the write access the divergence
        // analysis needs.
        let ok = unsafe {
            lg1xx_aco_compile_nir(
                &raw mut *nir,
                &raw mut code,
                &raw mut num_dwords,
                &raw mut num_sgprs,
                &raw mut num_vgprs,
                &raw mut scratch_size,
                std::ptr::null(),
                0,
            )
        };
        assert!(ok);
        assert_eq!(num_dwords, 1);
        assert_eq!(num_sgprs, 0);
        assert_eq!(num_vgprs, 0);
        assert_eq!(scratch_size, 0);
        assert!(!code.is_null());
        // The bridge block must hold exactly what compile_nir produces for the
        // same shader, so a wrong or missing copy fails here, not just a lucky
        // low byte.
        let mut expected: Vec<u32> = Vec::new();
        drop(compile_nir(nir, &mut expected, &[]).expect("a trivial shader selects"));
        assert_eq!(expected.len(), 1);
        // SAFETY: the bridge copied one u32 into the block, so the first word
        // is initialized and readable.
        assert_eq!(unsafe { *code }, expected[0]);
        // The C side owns and frees this block with free(). The test stands in
        // for the caller and lets the block go, the test process exits. The
        // allocator guarantee that makes free() valid is in the safety doc.
    }
}
