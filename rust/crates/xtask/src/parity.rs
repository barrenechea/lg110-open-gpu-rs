//! The parity corpus gate: the Rust and C++ compilers over the same serialized
//! NIR blobs, compared dword for dword.
//!
//! `cargo xtask parity-corpus` reads `rust/corpus/manifest.json`, verifies each
//! blob's sha256, builds a C++ replay that deserializes the blob and compiles it
//! through `lg1xx_aco_compile_nir`, builds the Rust replay (`rust/parity`, which
//! deserializes and compiles through `pipeline::compile_nir`), runs both under
//! `QEMU` on every entry and fails unless the dwords, the register counts, the
//! rejects and stderr agree on 100% of the corpus. Stderr must also equal the text
//! each fixture pins. `cargo xtask corpus-capture`
//! regenerates the blobs and the manifest from the seed fixtures.
//!
//! Both halves deserialize the same checked-in blob with the zeroed-options form
//! the driver replay uses (`lg1xx_nir_load`, `lg1xx_compiler.c:1020` to `:1069`),
//! so the two sides are driven from one value and a divergence is a real compiler
//! difference, not a harness artifact.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

use crate::mesa_flags::{DRIVER_C, DRIVER_CXX, driver_flags};
use crate::{Paths, cargo, gen_isa, run_command};

/// The corpus directory under the workspace, `rust/corpus`.
const CORPUS_DIR: &str = "corpus";
/// The manifest file name inside the corpus directory.
const MANIFEST: &str = "manifest.json";
/// The manifest format version this gate reads and writes.
const MANIFEST_VERSION: u64 = 1;
/// The blob file extension, shared with the C++ capture tool and pinned by a test.
const BLOB_EXT: &str = ".nirbin";
/// The compiled C++ parity tool, kept under the workspace target dir.
const PARITY_TOOL_DIR: &str = "target/parity";
/// The C++ tool source, shared by the capture and replay modes.
const PARITY_TOOL_SRC: &str = include_str!("parity_tool.cpp");

/// One seed fixture. The C++ tool source builds the same names, and a test pins
/// the two lists agree.
struct Fixture {
    name: &'static str,
    attr_src_formats: &'static [u32],
    knobs: &'static [(&'static str, &'static str)],
    reject_reason: Option<&'static str>,
    stderr: &'static str,
}

impl Fixture {
    /// A fixture without vertex formats or knobs that prints `stderr`.
    const fn printing(
        name: &'static str,
        reject_reason: Option<&'static str>,
        stderr: &'static str,
    ) -> Self {
        Self {
            name,
            attr_src_formats: &[],
            knobs: &[],
            reject_reason,
            stderr,
        }
    }

    fn blob(&self) -> String {
        format!("{}{BLOB_EXT}", self.name)
    }

    fn formats(&self) -> String {
        self.attr_src_formats
            .iter()
            .map(|format| format!("{format:x}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

const PIPE_FORMAT_R32G32B32_FLOAT: u32 = 23;
const PIPE_FORMAT_R32G32_FLOAT: u32 = 22;

const UNSUPPORTED_ALU_VS: Fixture = Fixture::printing(
    "unsupported-alu-vs",
    Some("Select(UnsupportedAluOp(86))"),
    "[lg1xx-aco] unsupported ALU op: bitfield_reverse\n",
);

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "p4-trivial-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "p4-trivial-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "alu-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "alu-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "frag-coord-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: Some("Select(UnsupportedIntrinsic(393))"),
        stderr: "",
    },
    Fixture::printing(
        "txb-fs",
        Some("Select(UnsupportedTexOp(1))"),
        "[lg1xx-aco] unsupported tex op txb (LG1XX_TEXBIAS_REJECT: bias/lod sampling not implemented; set LG1XX_ACO_TEXBIAS=degrade to sample at implicit lod)\n",
    ),
    Fixture::printing(
        "txl-fs",
        Some("Select(UnsupportedTexOp(2))"),
        "[lg1xx-aco] unsupported tex op txl (LG1XX_TEXBIAS_REJECT: bias/lod sampling not implemented; set LG1XX_ACO_TEXBIAS=degrade to sample at implicit lod)\n",
    ),
    Fixture::printing(
        "tg4-fs",
        Some("Select(UnsupportedTexOp(10))"),
        "[lg1xx-aco] unsupported tex op 0xa (LG1XX_TEXOP_REJECT)\n",
    ),
    UNSUPPORTED_ALU_VS,
    Fixture::printing(
        "bcsel-alu-cond-vs",
        Some("Select(UnsupportedAluOp(66))"),
        "[lg1xx-aco] bcsel cond unsupported: bcsel (1 comps)\n",
    ),
    Fixture::printing(
        "bcsel-undef-cond-vs",
        Some("Select(UnsupportedAluOp(66))"),
        "[lg1xx-aco] bcsel cond unsupported: non-alu (2 comps)\n",
    ),
    Fixture::printing(
        "sgpr-temps-vs",
        Some("Select(UnsupportedAluOp(141))"),
        "lg1xx aco: spill unsupported\n",
    ),
    Fixture::printing(
        "vgpr-temps-fs",
        Some("Select(UnsupportedTexOp(0))"),
        "lg1xx aco: spill unsupported\nlg1xx aco: spill unsupported\n",
    ),
    Fixture::printing(
        "interp-regs-fs",
        Some("Select(UnsupportedIntrinsic(468))"),
        "lg1xx aco: spill unsupported\n",
    ),
    Fixture::printing(
        "dynamic-uniform-vs",
        None,
        "lg1xx aco: T-UNIFORM-OFFSET-FIX: dynamic load_uniform offset (base=3) has no immediate; falling back to base*16 (column offset dropped)\n",
    ),
    Fixture {
        name: "dynamic-uniform-no-fix-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_UNIFORM_OFF_FIX", "0")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "const-component-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture::printing(
        "ra-recovered-vs",
        None,
        "lg1xx aco: RA recovered by CFG liveness/coloring (linear s/v peak 117/111 -> 67/61)\n",
    ),
    Fixture::printing(
        "spill-vgpr-vs",
        Some("Ra"),
        include_str!("../../../corpus/spill-vgpr-vs.stderr"),
    ),
    Fixture::printing(
        "spill-both-vs",
        Some("Ra"),
        include_str!("../../../corpus/spill-both-vs.stderr"),
    ),
    Fixture::printing(
        "spill-tex-fs",
        Some("Ra"),
        include_str!("../../../corpus/spill-tex-fs.stderr"),
    ),
    Fixture {
        name: "uniform-mvp-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-ops-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-fdot3-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-phi-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-loop-leg-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-coord-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-coord-varying-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-reuse-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-if-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-loop-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-loop-nested-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-phi-iadd-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: Some("Select(ControlFlow)"),
        stderr: "",
    },
    Fixture {
        name: "uniform-loop-iadd-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[],
        reject_reason: Some("Select(ControlFlow)"),
        stderr: "",
    },
    Fixture {
        name: "uniform-tex-phi-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture::printing(
        "uniform-dynamic-if-vs",
        Some("Select(ControlFlow)"),
        "lg1xx aco: T-UNIFORM-OFFSET-FIX: dynamic load_uniform offset (base=3) has no immediate; falling back to base*16 (column offset dropped)\n",
    ),
    Fixture::printing(
        "uniform-leg-export-vs",
        Some("Sched(TempUseBeforeDef { class: Sgpr, id: 1 })"),
        "lg1xx aco: schedule: temp (s1) used before its definition\n",
    ),
    Fixture {
        name: "varying-export-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "partial-varying-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "uniform-loop-copy-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "tex-1d-const-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: Some("Select(UnsupportedTexOp(0))"),
        stderr: "",
    },
    Fixture::printing(
        "query-levels-fs",
        Some("Select(UnsupportedTexOp(11))"),
        "[lg1xx-aco] unsupported tex op 0xb (LG1XX_TEXOP_REJECT)\n",
    ),
    Fixture {
        name: "txb-degrade-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_TEXBIAS", "degrade")],
        reject_reason: None,
        stderr: "[lg1xx-aco] tex txb degraded to implicit-lod sample (LG1XX_TEXBIAS_DEGRADE: bias/lod operand dropped)\n",
    },
    Fixture {
        name: "txl-degrade-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_TEXBIAS", "degrade")],
        reject_reason: None,
        stderr: "[lg1xx-aco] tex txl degraded to implicit-lod sample (LG1XX_TEXBIAS_DEGRADE: bias/lod operand dropped)\n",
    },
    Fixture {
        name: "txb-degrade-const-coord-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_TEXBIAS", "degrade")],
        reject_reason: Some("Select(UnsupportedTexOp(1))"),
        stderr: "[lg1xx-aco] tex txb degraded to implicit-lod sample (LG1XX_TEXBIAS_DEGRADE: bias/lod operand dropped)\n",
    },
    Fixture {
        name: "compare-order-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "compare-order-reg-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_CMP0", "reg")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "flat-varying-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "flat-fetch-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_FS_FLAT_INTERP", "0")],
        reject_reason: None,
        stderr: "lg1xx aco: D1-FS-FLAT-VERTEX-FETCH: FS load_input (flat varying) loc=32 comp=1 routed to the VS vertex-fetch path (set LG1XX_FS_FLAT_INTERP=1 for the interp path)\n",
    },
    Fixture {
        name: "flat-reject-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_FS_FLAT_INTERP", "reject")],
        reject_reason: Some("Select(UnsupportedIntrinsic(459))"),
        stderr: "lg1xx aco: D1-FS-FLAT-REJECT: FS load_input (flat varying) loc=32 comp=1 has no verified path (LG1XX_FS_FLAT_INTERP=reject)\n",
    },
    Fixture {
        name: "vertex-id-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "vertex-id-init-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_RA_UNDEF_TEMP", "1")],
        reject_reason: None,
        stderr: "[lg1xx-ra] undef-temp: init v0 = 0 (was never written)\n",
    },
    Fixture {
        name: "vertex-id-uniform-init-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_RA_UNDEF_TEMP", "1")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-forms-vs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-forms-pair-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-forms-gpupair-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "gpupair")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-discard-fs",
        attr_src_formats: &[],
        knobs: &[],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-discard-pair-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-pool-full-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "mask-pool-over-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: Some("Select(RegisterExhausted)"),
        stderr: "",
    },
    Fixture {
        name: "mask-pool-select-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: Some("Select(UnsupportedAluOp(66))"),
        stderr: "",
    },
    Fixture {
        name: "mask-pool-discard-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_ACO_MASK", "pair")],
        reject_reason: Some("Select(UnsupportedIntrinsic(936))"),
        stderr: "",
    },
    Fixture {
        name: "vtf-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_VTF", "1")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "vtf-pair-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_VTF", "1"), ("LG1XX_ACO_MASK", "pair")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "vtf-off-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_VTF", "0"), ("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "vtf-leg-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_VTF", "1")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "multitex-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: None,
        stderr: "[lg1xx-aco] G-MultiTex: 2 distinct FS tex unit(s) [1,7] -> per-unit SRD load (image +0x40u, sampler +0x40u+0x30) + one MIMG group per nir_tex; result pool v[4..v11]\n",
    },
    Fixture {
        name: "multitex-off-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "0")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "multitex-one-unit-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: None,
        stderr: "[lg1xx-aco] G-MultiTex: 1 distinct FS tex unit(s) [2] -> per-unit SRD load (image +0x40u, sampler +0x40u+0x30) + one MIMG group per nir_tex; result pool v[4..v7]\n",
    },
    Fixture {
        name: "multitex-unit-zero-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1"), ("LG1XX_VTF", "1")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "multitex-unit-range-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: Some("Select(TexUnitOutOfRange(8))"),
        stderr: "[lg1xx-aco] G-MultiTex: 2 distinct FS tex unit(s) [0,8] -> per-unit SRD load (image +0x40u, sampler +0x40u+0x30) + one MIMG group per nir_tex; result pool v[4..v11]\n[lg1xx-aco] tex unit 8 out of range (max 8) (LG1XX_MULTITEX_UNITS)\n",
    },
    Fixture {
        name: "multitex-1d-const-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: Some("Select(UnsupportedTexOp(0))"),
        stderr: "[lg1xx-aco] G-MultiTex: 1 distinct FS tex unit(s) [8] -> per-unit SRD load (image +0x40u, sampler +0x40u+0x30) + one MIMG group per nir_tex; result pool v[4..v7]\n",
    },
    Fixture {
        name: "multitex-leg-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_MULTITEX_UNITS", "1")],
        reject_reason: None,
        stderr: "[lg1xx-aco] G-MultiTex: 2 distinct FS tex unit(s) [0,2] -> per-unit SRD load (image +0x40u, sampler +0x40u+0x30) + one MIMG group per nir_tex; result pool v[4..v11]\n",
    },
    Fixture {
        name: "probe-scalar-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[("LG1XX_V0_PROBE", "1"), ("LG1XX_V0_PROBE_OFF", "0x1fc")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "probe-mask-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[
            ("LG1XX_V0_PROBE", "yes"),
            ("LG1XX_V0_PROBE_MODE", "mask"),
            ("LG1XX_V0_PROBE_OFF", "4"),
        ],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "probe-vtf-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[
            ("LG1XX_VTF", "1"),
            ("LG1XX_V0_PROBE", "1"),
            ("LG1XX_V0_PROBE_MODE", "MASK"),
        ],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "probe-off-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_V0_PROBE", "0"), ("LG1XX_V0_PROBE_MODE", "mask")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "probe-flat-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_FS_FLAT_INTERP", "0"), ("LG1XX_V0_PROBE", "1")],
        reject_reason: None,
        stderr: "lg1xx aco: D1-FS-FLAT-VERTEX-FETCH: FS load_input (flat varying) loc=32 comp=1 routed to the VS vertex-fetch path (set LG1XX_FS_FLAT_INTERP=1 for the interp path)\n",
    },
    Fixture {
        name: "probe-no-vgpr-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_V0_PROBE", "1"), ("LG1XX_V0_PROBE_MODE", "mask")],
        reject_reason: Some("Select(RegisterExhausted)"),
        stderr: "lg1xx aco: spill unsupported\n",
    },
    Fixture {
        name: "ra-no-fallback-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_RA_FALLBACK", "0x0")],
        reject_reason: Some("Ra"),
        stderr: include_str!("../../../corpus/ra-no-fallback-vs.stderr"),
    },
    Fixture {
        name: "wide-alias-off-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_RA_WIDE_ALIAS_FIX", "Off")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "wide-alias-off-later-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[("LG1XX_RA_WIDE_ALIAS_FIX", "Off")],
        reject_reason: None,
        stderr: "",
    },
    Fixture {
        name: "dump-alu-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_DUMP_IR", "0")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/dump-alu-vs.stderr"),
    },
    Fixture {
        name: "dump-uniform-if-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[("LG1XX_DUMP_IR", "1")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/dump-uniform-if-vs.stderr"),
    },
    Fixture {
        name: "dump-mask-discard-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_DUMP_IR", "")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/dump-mask-discard-fs.stderr"),
    },
    Fixture {
        name: "dump-unsupported-alu-vs",
        knobs: &[("LG1XX_DUMP_IR", "1")],
        ..UNSUPPORTED_ALU_VS
    },
    Fixture {
        name: "cfg-alu-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[("LG1XX_DUMP_IR", "0"), ("LG1XX_DUMP_CFG", "1")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/cfg-alu-vs.stderr"),
    },
    Fixture {
        name: "cfg-uniform-if-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[("LG1XX_DUMP_CFG", "")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/cfg-uniform-if-vs.stderr"),
    },
    Fixture {
        name: "cfg-uniform-loop-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT],
        knobs: &[("LG1XX_DUMP_CFG", "0")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/cfg-uniform-loop-vs.stderr"),
    },
    Fixture {
        name: "cfg-mask-discard-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_DUMP_CFG", "1")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/cfg-mask-discard-fs.stderr"),
    },
    Fixture {
        name: "cfg-uniform-coord-fs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_DUMP_CFG", "1")],
        reject_reason: None,
        stderr: include_str!("../../../corpus/cfg-uniform-coord-fs.stderr"),
    },
    Fixture {
        name: "cfg-ra-no-fallback-vs",
        attr_src_formats: &[],
        knobs: &[("LG1XX_RA_FALLBACK", "0x0"), ("LG1XX_DUMP_CFG", "1")],
        reject_reason: Some("Ra"),
        stderr: include_str!("../../../corpus/ra-no-fallback-vs.stderr"),
    },
];

/// The dev env Mesa source and build trees, relative to the repo root.
pub(crate) const MESA_SRC: &str = "build/trees/mesa-lg1xx-src";
pub(crate) const MESA_BUILD: &str = "build/trees/mesa-lg1xx-build";
pub(crate) const MESA_C_DEFINES: &[&str] = &[
    "-DHAVE_ENDIAN_H",
    "-DHAVE_FUNC_ATTRIBUTE_PACKED",
    "-DHAVE_PTHREAD",
    "-DHAVE_STRUCT_TIMESPEC",
];
/// The driver source dir under the Mesa source tree.
pub(crate) const DRV_DIR: &str = "src/gallium/drivers/lg1xx";
/// The ACO translation units compiled with the C++ cross compiler, the C++
/// reference objects.
const ACO_UNITS: &[&str] = &[
    "lg1xx_aco_ir",
    "lg1xx_aco_assembler",
    "lg1xx_aco_ra",
    "lg1xx_aco_scheduler",
    "lg1xx_aco_pipeline",
];
/// The ACO instruction selection unit, the C++ reference object.
const ACO_ISEL: &str = "lg1xx_aco/instruction_selection/lg1xx_aco_isel.cpp";
/// The C encoder, the byte-exact ISA table port, the C reference object.
const ENCODER_C: &str = "lg1xx_encoder.c";
/// The build-tree directories under the Mesa build tree that hold the C NIR
/// libraries, in link order. One owner for both the C++ tool link and
/// [`rust_link_flags`], so a dev env library move fails one place, not two.
const NIR_LIB_DIRS: &[&str] = &[
    "src/compiler/nir",
    "src/compiler",
    "src/util",
    "src/util/blake3",
    "src/c11/impl",
];
/// The C NIR libraries both halves link, in the same order as [`NIR_LIB_DIRS`].
const NIR_LIBS: &[&str] = &["nir", "compiler", "mesa_util", "blake3", "mesa_util_c11"];

/// Builds the C++ parity tool: the ACO units, the isel unit, the C encoder and
/// the tool source, linked against the dev env cross libnir and its
/// dependencies, the shape the slice 13z-ii probe validated. Returns the
/// binary path.
fn build_parity_tool(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    let dir = paths.workspace.join(PARITY_TOOL_DIR);
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("parity_tool.cpp");
    std::fs::write(&src, PARITY_TOOL_SRC)?;

    let drv = paths.repo.join(MESA_SRC).join(DRV_DIR);
    let c = (paths.cross_gcc(), driver_flags(paths, DRIVER_C)?);
    let cxx = (
        paths.cross_tool(Paths::CROSS_GXX),
        driver_flags(paths, DRIVER_CXX)?,
    );

    let mut sources: Vec<PathBuf> = ACO_UNITS
        .iter()
        .map(|unit| drv.join("lg1xx_aco").join(format!("{unit}.cpp")))
        .collect();
    sources.extend([drv.join(ACO_ISEL), drv.join(ENCODER_C), src]);
    let mut objects = Vec::new();
    for source in sources {
        let object = dir
            .join(source.file_name().ok_or("source without a name")?)
            .with_extension("o");
        let (compiler, flags) = if source.extension().is_some_and(|ext| ext == "c") {
            &c
        } else {
            &cxx
        };
        let mut command = Command::new(compiler);
        command
            .current_dir(paths.repo.join(MESA_BUILD))
            .args(flags)
            .arg("-c")
            .arg(source)
            .arg("-o")
            .arg(&object);
        run_command(command)?;
        objects.push(object);
    }

    let bin = dir.join("parity-tool");
    link(&cxx.0, &objects, &paths.repo.join(MESA_BUILD), &bin)?;
    Ok(bin)
}

/// Links the objects against the dev env cross libnir and its dependencies,
/// the link set the slice 13z-ii probe validated. The five libraries are
/// acyclic and the order below is topological, so no --start-group is needed,
/// the same as the Rust replay link.
fn link(
    cxx: &Path,
    objects: &[PathBuf],
    mesa_build: &Path,
    bin: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(cxx);
    command.args(objects);
    for dir in NIR_LIB_DIRS {
        command.arg("-L").arg(mesa_build.join(dir));
    }
    for lib in NIR_LIBS {
        command.arg(format!("-l{lib}"));
    }
    command.arg("-o").arg(bin);
    run_command(command)?;
    Ok(())
}

fn clean_env(command: &mut Command) {
    command.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
}

struct Captured {
    fixture: &'static Fixture,
    blob: String,
    bytes: Vec<u8>,
}

fn capture_fresh(paths: &Paths, tool: &Path) -> Result<Vec<Captured>, Box<dyn Error>> {
    let scratch = paths
        .workspace
        .join(PARITY_TOOL_DIR)
        .join(format!("capture-{}", std::process::id()));
    if let Err(err) = std::fs::remove_dir_all(&scratch)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(err.into());
    }
    std::fs::create_dir(&scratch)?;
    let mut command = paths.qemu_command(tool);
    clean_env(&mut command);
    command.arg("capture").arg(&scratch);
    run_command(command)?;

    let mut captures = Vec::new();
    for fixture in FIXTURES {
        let blob = fixture.blob();
        let path = scratch.join(&blob);
        let bytes =
            std::fs::read(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        if bytes.is_empty() {
            return Err(format!("empty capture at {}", path.display()).into());
        }
        captures.push(Captured {
            fixture,
            blob,
            bytes,
        });
    }
    std::fs::remove_dir_all(scratch)?;
    Ok(captures)
}

/// Regenerates the corpus blobs and the manifest from the seed fixtures.
pub(crate) fn capture(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let tool = build_parity_tool(paths)?;
    let captures = capture_fresh(paths, &tool)?;
    let corpus = paths.workspace.join(CORPUS_DIR);
    std::fs::create_dir_all(&corpus)?;
    let mut entries = Vec::new();
    for capture in captures {
        let fixture = capture.fixture;
        std::fs::write(corpus.join(&capture.blob), &capture.bytes)?;
        entries.push(json!({
            "name": fixture.name,
            "blob": capture.blob,
            "sha256": gen_isa::sha256_hex(&capture.bytes),
            "attr_src_formats": fixture.attr_src_formats,
            "knobs": fixture.knobs,
        }));
    }
    let manifest = json!({ "version": MANIFEST_VERSION, "entries": entries });
    let manifest_path = corpus.join(MANIFEST);
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;
    eprintln!(
        "corpus-capture: wrote {} blobs and {MANIFEST}",
        FIXTURES.len()
    );
    Ok(())
}

/// Runs the parity corpus gate: verify the blobs, compile both halves on every
/// entry and compare.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let corpus = paths.workspace.join(CORPUS_DIR);
    let manifest_path = corpus.join(MANIFEST);
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&manifest_path)?)?;
    let version = manifest["version"]
        .as_u64()
        .ok_or("manifest has no version")?;
    if version != MANIFEST_VERSION {
        return Err(
            format!("manifest version {version}, this gate reads {MANIFEST_VERSION}").into(),
        );
    }
    let entries = manifest["entries"]
        .as_array()
        .ok_or("manifest has no entries array")?;

    let manifest_names: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    let fixture_names: Vec<&str> = FIXTURES.iter().map(|fixture| fixture.name).collect();
    if manifest_names != fixture_names {
        return Err(format!(
            "manifest entries {manifest_names:?} do not match the fixtures {fixture_names:?}"
        )
        .into());
    }

    for (i, entry) in entries.iter().enumerate() {
        let name = entry["name"].as_str().ok_or("entry without a name")?;
        let blob = entry["blob"]
            .as_str()
            .ok_or_else(|| format!("{name}: entry without a blob"))?;
        let want = entry["sha256"]
            .as_str()
            .ok_or_else(|| format!("{name}: entry without a sha256"))?;
        let bytes =
            std::fs::read(corpus.join(blob)).map_err(|err| format!("cannot read {blob}: {err}"))?;
        check_blob_sha256(name, want, &bytes)?;
        check_entry_metadata(entry, &FIXTURES[i])?;
    }

    let tool = build_parity_tool(paths)?;
    check_corpus_fresh(paths, &tool)?;
    let rust_replay = build_rust_replay(paths)?;

    let mut mismatches = 0;
    for fixture in FIXTURES {
        let name = fixture.name;
        let cxx = run_replay(&tool, paths, &corpus, fixture)?;
        let rust = run_replay(&rust_replay, paths, &corpus, fixture)?;

        if replays_agree(fixture, &cxx, &rust) {
            eprintln!("  {name}: parity");
        } else {
            mismatches += 1;
            eprintln!(
                "  MISMATCH {name}: expected reject reason {:?}\n      stderr {:?}",
                fixture.reject_reason, fixture.stderr
            );
            let raw = paths
                .workspace
                .join(PARITY_TOOL_DIR)
                .join(format!("{name}.stderr"));
            std::fs::write(&raw, &cxx.stderr)?;
            eprintln!("    C++ stderr written to {}", raw.display());
            for (side, output) in [("cxx ", &cxx), ("rust", &rust)] {
                eprintln!(
                    "    {side} {}\n      stdout {:?}\n      stderr {:?}",
                    output.status,
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }

    if mismatches > 0 {
        return Err(format!("{mismatches} of {} corpus entries mismatch", entries.len()).into());
    }
    eprintln!(
        "parity-corpus: {}/{} entries match",
        entries.len(),
        entries.len()
    );
    Ok(())
}

/// Re-captures the corpus into a scratch dir and fails if any blob differs
/// from the checked-in corpus, so a changed fixture shape fails ci even when
/// nobody re-ran `corpus-capture`. The capture is deterministic, so a fresh
/// corpus and the checked-in one are byte-identical.
fn check_corpus_fresh(paths: &Paths, tool: &Path) -> Result<(), Box<dyn Error>> {
    let corpus = paths.workspace.join(CORPUS_DIR);
    for capture in capture_fresh(paths, tool)? {
        let blob = capture.blob;
        let checked = std::fs::read(corpus.join(&blob))
            .map_err(|err| format!("cannot read {blob}: {err}"))?;
        if capture.bytes != checked {
            return Err(format!(
                "{blob} differs from the checked-in corpus, re-run cargo xtask corpus-capture"
            )
            .into());
        }
    }
    Ok(())
}

fn replay_env(command: &mut Command, fixture: &Fixture) {
    clean_env(command);
    for (name, value) in fixture.knobs {
        command.env(name, value);
    }
}

fn run_replay(
    bin: &Path,
    paths: &Paths,
    corpus: &Path,
    fixture: &Fixture,
) -> Result<Output, Box<dyn Error>> {
    let mut command = paths.qemu_command(bin);
    replay_env(&mut command, fixture);
    command.arg(corpus.join(fixture.blob()));
    let formats = fixture.formats();
    if !formats.is_empty() {
        command.arg(formats);
    }
    eprintln!("== {command:?}");
    Ok(command.output()?)
}

/// Builds the Rust replay crate for the `LoongArch` target with the dev env
/// cross linker and the C NIR libraries through `CARGO_ENCODED_RUSTFLAGS`, the
/// link set the slice 13z-ii probe validated. Returns the binary path.
fn build_rust_replay(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    let manifest_path = paths.workspace.join("parity/Cargo.toml");
    let target_dir = paths.workspace.join("target/parity-replay");
    let mut command = cargo(&paths.workspace, None, &["build", "--locked"]);
    command
        .arg("--manifest-path")
        .arg(&manifest_path)
        .arg("--target")
        .arg(Paths::LOONGARCH)
        .arg("--target-dir")
        .arg(&target_dir)
        .env(
            crate::target_env(Paths::LOONGARCH, "LINKER"),
            paths.cross_gcc(),
        )
        .env(
            "CARGO_ENCODED_RUSTFLAGS",
            rust_link_flags(&paths.repo.join(MESA_BUILD)),
        );
    run_command(command)?;
    Ok(target_dir.join(Paths::LOONGARCH).join("debug/lg1xx-parity"))
}

/// The link set of the Rust replay in the form of `CARGO_ENCODED_RUSTFLAGS`: the
/// same libraries the C++ tool links, in the same topological order. rustc
/// forwards each `-l` to the linker, which resolves the archives in
/// command-line order, and these five are acyclic, so no --start-group is
/// needed.
fn rust_link_flags(build: &Path) -> String {
    let mut flags: Vec<String> = Vec::new();
    for dir in NIR_LIB_DIRS {
        flags.push(format!("-L{}", build.join(dir).display()));
    }
    for lib in NIR_LIBS {
        flags.push(format!("-l{lib}"));
    }
    flags.join("\x1f")
}

fn decimal(field: &str) -> Option<u32> {
    if field.starts_with('+') || (field.len() > 1 && field.starts_with('0')) {
        return None;
    }
    field.parse().ok()
}

fn replays_agree(fixture: &Fixture, cxx: &Output, rust: &Output) -> bool {
    if !cxx.status.success()
        || !rust.status.success()
        || cxx.stderr != rust.stderr
        || cxx.stderr != fixture.stderr.as_bytes()
    {
        return false;
    }
    match fixture.reject_reason {
        Some(reason) => {
            cxx.stdout == b"rejected\n" && rust.stdout == format!("rejected {reason}\n").as_bytes()
        }
        None => cxx.stdout == rust.stdout && is_compile_record(&cxx.stdout),
    }
}

fn is_compile_record(stdout: &[u8]) -> bool {
    let Ok(output) = str::from_utf8(stdout) else {
        return false;
    };
    let Some((words, regs)) = output
        .strip_prefix("words ")
        .and_then(|s| s.strip_suffix('\n'))
        .and_then(|s| s.split_once("\nregs "))
    else {
        return false;
    };
    let Some((scalar, vector)) = regs.split_once(' ') else {
        return false;
    };
    let mut fields = words.split(' ');
    let Some(count) = fields.next().and_then(decimal) else {
        return false;
    };
    count > 0
        && decimal(scalar).is_some()
        && decimal(vector).is_some()
        && u32::try_from(fields.clone().count()) == Ok(count)
        && fields.all(|word| {
            word.len() == 8 && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// Checks one blob's bytes against the sha256 the manifest pins, returning the
/// error the gate reports on a mismatch.
fn check_blob_sha256(name: &str, want: &str, bytes: &[u8]) -> Result<(), String> {
    let got = gen_isa::sha256_hex(bytes);
    if got == want {
        Ok(())
    } else {
        Err(format!("{name}: blob sha256 {got}, manifest says {want}"))
    }
}

/// Checks one manifest entry's compile metadata against its seed fixture: the
/// blob name, the `attr_src_formats` and the env knobs must agree, so a stale or
/// hand-edited manifest fails the gate instead of running with the wrong inputs.
fn check_entry_metadata(entry: &Value, fixture: &Fixture) -> Result<(), Box<dyn Error>> {
    let name = entry["name"].as_str().unwrap_or("?");
    let blob = entry["blob"]
        .as_str()
        .ok_or_else(|| format!("{name}: entry without a blob"))?;
    let want_blob = fixture.blob();
    if blob != want_blob {
        return Err(format!("{name}: manifest blob {blob}, fixtures {want_blob}").into());
    }
    for (field, want) in [
        ("attr_src_formats", json!(fixture.attr_src_formats)),
        ("knobs", json!(fixture.knobs)),
    ] {
        let got = &entry[field];
        if *got != want {
            return Err(format!("{name}: manifest {field} {got}, fixtures {want}").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use super::*;
    use crate::capture_stdout;

    /// The fixture names and stages the C++ tool source builds, in source
    /// order, read from its `FIXTURES[]` array.
    fn cpp_tool_fixtures() -> Vec<(&'static str, &'static str)> {
        let mut fixtures = Vec::new();
        let mut in_array = false;
        for line in PARITY_TOOL_SRC.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("static const Fixture FIXTURES[]") {
                in_array = true;
                continue;
            }
            if !in_array {
                continue;
            }
            if trimmed == "};" {
                break;
            }
            let Some(rest) = trimmed.strip_prefix("{ \"") else {
                continue;
            };
            let Some(name_end) = rest.find('"') else {
                continue;
            };
            let name = &rest[..name_end];
            let after_name = &rest[name_end + 1..];
            let Some(comma) = after_name.find(',') else {
                continue;
            };
            let stage_field = &after_name[comma + 1..];
            let stage = stage_field
                .find([',', '}'])
                .map_or(stage_field, |end| &stage_field[..end])
                .trim();
            fixtures.push((name, stage));
        }
        fixtures
    }

    const EXPECTED_STAGES: &[(&str, &str)] = &[
        ("p4-trivial-vs", "MESA_SHADER_VERTEX"),
        ("p4-trivial-fs", "MESA_SHADER_FRAGMENT"),
        ("alu-vs", "MESA_SHADER_VERTEX"),
        ("alu-fs", "MESA_SHADER_FRAGMENT"),
        ("frag-coord-fs", "MESA_SHADER_FRAGMENT"),
        ("txb-fs", "MESA_SHADER_FRAGMENT"),
        ("txl-fs", "MESA_SHADER_FRAGMENT"),
        ("tg4-fs", "MESA_SHADER_FRAGMENT"),
        ("unsupported-alu-vs", "MESA_SHADER_VERTEX"),
        ("bcsel-alu-cond-vs", "MESA_SHADER_VERTEX"),
        ("bcsel-undef-cond-vs", "MESA_SHADER_VERTEX"),
        ("sgpr-temps-vs", "MESA_SHADER_VERTEX"),
        ("vgpr-temps-fs", "MESA_SHADER_FRAGMENT"),
        ("interp-regs-fs", "MESA_SHADER_FRAGMENT"),
        ("dynamic-uniform-vs", "MESA_SHADER_VERTEX"),
        ("dynamic-uniform-no-fix-vs", "MESA_SHADER_VERTEX"),
        ("const-component-vs", "MESA_SHADER_VERTEX"),
        ("ra-recovered-vs", "MESA_SHADER_VERTEX"),
        ("spill-vgpr-vs", "MESA_SHADER_VERTEX"),
        ("spill-both-vs", "MESA_SHADER_VERTEX"),
        ("spill-tex-fs", "MESA_SHADER_FRAGMENT"),
        ("uniform-mvp-vs", "MESA_SHADER_VERTEX"),
        ("uniform-ops-vs", "MESA_SHADER_VERTEX"),
        ("uniform-fdot3-vs", "MESA_SHADER_VERTEX"),
        ("uniform-phi-vs", "MESA_SHADER_VERTEX"),
        ("uniform-loop-leg-vs", "MESA_SHADER_VERTEX"),
        ("uniform-coord-fs", "MESA_SHADER_FRAGMENT"),
        ("uniform-coord-varying-fs", "MESA_SHADER_FRAGMENT"),
        ("uniform-reuse-vs", "MESA_SHADER_VERTEX"),
        ("uniform-if-vs", "MESA_SHADER_VERTEX"),
        ("uniform-loop-vs", "MESA_SHADER_VERTEX"),
        ("uniform-loop-nested-vs", "MESA_SHADER_VERTEX"),
        ("uniform-phi-iadd-vs", "MESA_SHADER_VERTEX"),
        ("uniform-loop-iadd-vs", "MESA_SHADER_VERTEX"),
        ("uniform-tex-phi-fs", "MESA_SHADER_FRAGMENT"),
        ("uniform-dynamic-if-vs", "MESA_SHADER_VERTEX"),
        ("uniform-leg-export-vs", "MESA_SHADER_VERTEX"),
        ("varying-export-fs", "MESA_SHADER_FRAGMENT"),
        ("partial-varying-vs", "MESA_SHADER_VERTEX"),
        ("uniform-loop-copy-vs", "MESA_SHADER_VERTEX"),
        ("tex-1d-const-fs", "MESA_SHADER_FRAGMENT"),
        ("query-levels-fs", "MESA_SHADER_FRAGMENT"),
        ("txb-degrade-fs", "MESA_SHADER_FRAGMENT"),
        ("txl-degrade-fs", "MESA_SHADER_FRAGMENT"),
        ("txb-degrade-const-coord-fs", "MESA_SHADER_FRAGMENT"),
        ("compare-order-vs", "MESA_SHADER_VERTEX"),
        ("compare-order-reg-vs", "MESA_SHADER_VERTEX"),
        ("flat-varying-fs", "MESA_SHADER_FRAGMENT"),
        ("flat-fetch-fs", "MESA_SHADER_FRAGMENT"),
        ("flat-reject-fs", "MESA_SHADER_FRAGMENT"),
        ("vertex-id-vs", "MESA_SHADER_VERTEX"),
        ("vertex-id-init-vs", "MESA_SHADER_VERTEX"),
        ("vertex-id-uniform-init-vs", "MESA_SHADER_VERTEX"),
        ("mask-forms-vs", "MESA_SHADER_VERTEX"),
        ("mask-forms-pair-vs", "MESA_SHADER_VERTEX"),
        ("mask-forms-gpupair-vs", "MESA_SHADER_VERTEX"),
        ("mask-discard-fs", "MESA_SHADER_FRAGMENT"),
        ("mask-discard-pair-fs", "MESA_SHADER_FRAGMENT"),
        ("mask-pool-full-vs", "MESA_SHADER_VERTEX"),
        ("mask-pool-over-vs", "MESA_SHADER_VERTEX"),
        ("mask-pool-select-vs", "MESA_SHADER_VERTEX"),
        ("mask-pool-discard-fs", "MESA_SHADER_FRAGMENT"),
        ("vtf-vs", "MESA_SHADER_VERTEX"),
        ("vtf-pair-vs", "MESA_SHADER_VERTEX"),
        ("vtf-off-vs", "MESA_SHADER_VERTEX"),
        ("vtf-leg-vs", "MESA_SHADER_VERTEX"),
        ("multitex-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-off-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-one-unit-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-unit-zero-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-unit-range-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-1d-const-fs", "MESA_SHADER_FRAGMENT"),
        ("multitex-leg-fs", "MESA_SHADER_FRAGMENT"),
        ("probe-scalar-vs", "MESA_SHADER_VERTEX"),
        ("probe-mask-vs", "MESA_SHADER_VERTEX"),
        ("probe-vtf-vs", "MESA_SHADER_VERTEX"),
        ("probe-off-vs", "MESA_SHADER_VERTEX"),
        ("probe-flat-fs", "MESA_SHADER_FRAGMENT"),
        ("probe-no-vgpr-vs", "MESA_SHADER_VERTEX"),
        ("ra-no-fallback-vs", "MESA_SHADER_VERTEX"),
        ("wide-alias-off-vs", "MESA_SHADER_VERTEX"),
        ("wide-alias-off-later-vs", "MESA_SHADER_VERTEX"),
        ("dump-alu-vs", "MESA_SHADER_VERTEX"),
        ("dump-uniform-if-vs", "MESA_SHADER_VERTEX"),
        ("dump-mask-discard-fs", "MESA_SHADER_FRAGMENT"),
        ("dump-unsupported-alu-vs", "MESA_SHADER_VERTEX"),
        ("cfg-alu-vs", "MESA_SHADER_VERTEX"),
        ("cfg-uniform-if-vs", "MESA_SHADER_VERTEX"),
        ("cfg-uniform-loop-vs", "MESA_SHADER_VERTEX"),
        ("cfg-mask-discard-fs", "MESA_SHADER_FRAGMENT"),
        ("cfg-uniform-coord-fs", "MESA_SHADER_FRAGMENT"),
        ("cfg-ra-no-fallback-vs", "MESA_SHADER_VERTEX"),
    ];

    #[test]
    fn fixture_names_and_stages_match_the_cpp_tool_source() {
        let cpp = cpp_tool_fixtures();
        let xtask: Vec<&'static str> = FIXTURES.iter().map(|fixture| fixture.name).collect();
        let cpp_names: Vec<&'static str> = cpp.iter().copied().map(|(name, _)| name).collect();
        assert_eq!(xtask, cpp_names);
        assert_eq!(cpp, EXPECTED_STAGES);
    }

    #[test]
    fn pipe_formats_match_the_cpp_tool_source() {
        for assertion in [
            format!("PIPE_FORMAT_R32G32B32_FLOAT == {PIPE_FORMAT_R32G32B32_FLOAT});"),
            format!("PIPE_FORMAT_R32G32_FLOAT == {PIPE_FORMAT_R32G32_FLOAT});"),
        ] {
            assert!(PARITY_TOOL_SRC.contains(&assertion), "{assertion}");
        }
    }

    #[test]
    fn blob_extension_matches_the_cpp_tool_source() {
        // The C++ capture tool names each blob with a "%s/%s<ext>" snprintf
        // format. Pull the extension it appends and pin it to BLOB_EXT so the
        // Rust and C++ halves cannot drift apart.
        let after_anchor = PARITY_TOOL_SRC
            .split_once("\"%s/%s")
            .map_or("", |(_, rest)| rest);
        let ext = after_anchor.split_once('"').map_or("", |(head, _)| head);
        assert_eq!(
            ext, BLOB_EXT,
            "the C++ tool blob extension differs from BLOB_EXT"
        );
    }

    #[test]
    fn replay_uses_only_explicit_knobs() {
        let fixture = Fixture {
            name: "x",
            attr_src_formats: &[],
            knobs: &[("LG1XX_VTF", "1")],
            reject_reason: None,
            stderr: "",
        };
        let mut command = Command::new("env");
        command.arg("-0").env("LG1XX_FS_UBO_FIX", "0");
        replay_env(&mut command, &fixture);
        let output = capture_stdout(command).unwrap();
        let vars: Vec<_> = output
            .split(|b| *b == 0)
            .filter(|line| !line.is_empty() && !line.starts_with(b"PATH="))
            .collect();
        assert_eq!(vars, [b"LG1XX_VTF=1"]);
    }

    #[test]
    fn rust_link_flags_keep_a_path_with_a_space_in_one_flag() {
        let flags = rust_link_flags(Path::new("/a b/build"));
        let flags: Vec<&str> = flags.split('\x1f').collect();
        let want: Vec<String> = NIR_LIB_DIRS
            .iter()
            .map(|dir| format!("-L/a b/build/{dir}"))
            .chain(NIR_LIBS.iter().map(|lib| format!("-l{lib}")))
            .collect();
        assert_eq!(flags, want);
    }

    const COMPILES: &str = "words 2 00000000 abcdef01\nregs 0 4294967295\n";
    const CXX_REJECT: &str = "rejected\n";
    const RUST_REJECT: &str = "rejected Reason(1)\n";
    const EXIT_0: i32 = 0;
    const EXIT_1: i32 = 1 << 8;
    const SIGABRT: i32 = 6;

    fn expecting(reject_reason: Option<&'static str>, stderr: &'static str) -> Fixture {
        Fixture::printing("x", reject_reason, stderr)
    }

    fn output(wait_status: i32, stdout: impl AsRef<[u8]>, stderr: &str) -> Output {
        Output {
            status: ExitStatus::from_raw(wait_status),
            stdout: stdout.as_ref().to_vec(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn replays_agree_compares_status_and_stderr_of_every_fixture() {
        for (reject_reason, cxx, rust) in [
            (None, COMPILES, COMPILES),
            (Some("Reason(1)"), CXX_REJECT, RUST_REJECT),
        ] {
            for (cxx_status, rust_status, cxx_stderr, rust_stderr, pinned, agree) in [
                (EXIT_0, EXIT_0, "", "", "", true),
                (EXIT_0, EXIT_0, "line\n", "line\n", "line\n", true),
                (EXIT_0, EXIT_0, "line\n", "line\n", "other\n", false),
                (EXIT_0, EXIT_0, "", "", "line\n", false),
                (EXIT_0, EXIT_0, "line\n", "", "line\n", false),
                (EXIT_0, EXIT_0, "", "line\n", "line\n", false),
                (EXIT_1, EXIT_0, "", "", "", false),
                (EXIT_0, EXIT_1, "", "", "", false),
                (SIGABRT, EXIT_0, "", "", "", false),
                (EXIT_0, SIGABRT, "", "", "", false),
                (EXIT_1, EXIT_1, "", "", "", false),
            ] {
                assert_eq!(
                    replays_agree(
                        &expecting(reject_reason, pinned),
                        &output(cxx_status, cxx, cxx_stderr),
                        &output(rust_status, rust, rust_stderr)
                    ),
                    agree,
                    "{reject_reason:?} {cxx_status} {rust_status} {cxx_stderr:?} {rust_stderr:?} {pinned:?}"
                );
            }
        }
    }

    #[test]
    fn replays_agree_pins_the_outcome_to_the_fixture() {
        for (reject_reason, cxx, rust) in [
            (
                None,
                COMPILES,
                "words 2 00000001 abcdef01\nregs 0 4294967295\n",
            ),
            (None, CXX_REJECT, RUST_REJECT),
            (None, CXX_REJECT, CXX_REJECT),
            (Some("Reason(1)"), CXX_REJECT, "rejected Reason(2)\n"),
            (Some("Reason(1)"), COMPILES, RUST_REJECT),
            (Some("Reason(1)"), CXX_REJECT, COMPILES),
            (Some("Reason(1)"), COMPILES, COMPILES),
        ] {
            assert!(
                !replays_agree(
                    &expecting(reject_reason, ""),
                    &output(EXIT_0, cxx, ""),
                    &output(EXIT_0, rust, "")
                ),
                "{reject_reason:?} {cxx:?} {rust:?}"
            );
        }
    }

    #[test]
    fn identical_invalid_replays_fail() {
        for bad in [
            b"".as_slice(),
            b"words 0\nregs 0 0\n",
            b"words 1 00000000\n",
            b"words 1 00000000\nregs 0 0",
            b"words 2 00000000\nregs 0 0\n",
            b"words 1 00000000 00000001\nregs 0 0\n",
            b"words 1 0000000\nregs 0 0\n",
            b"words 1 0000000g\nregs 0 0\n",
            b"words 1 0000000\xff\nregs 0 0\n",
            b"words 1 00000000\nregs 0\n",
            b"words 1 00000000\nregs 0 0 0\n",
            b"words 1 00000000\nregs +1 0\n",
            b"words 1 00000000\nregs 0 4294967296\n",
            b"words 1 00000000\nregs 0 0\n\n",
        ] {
            let bad = output(EXIT_0, bad, "");
            assert!(!replays_agree(&expecting(None, ""), &bad, &bad), "{bad:?}");
        }
    }

    #[test]
    fn check_blob_sha256_detects_a_corrupted_blob() {
        let bytes = b"a serialized nir blob";
        let good = gen_isa::sha256_hex(bytes);
        assert!(check_blob_sha256("f", &good, bytes).is_ok());
        assert!(check_blob_sha256("f", "00", bytes).is_err());
    }

    #[test]
    fn check_entry_metadata_pins_blob_formats_and_knobs_to_the_fixture() {
        const FORMATS: &[u32] = &[16, 32];
        const KNOBS: &[(&str, &str)] = &[("A", "1")];
        let fixture = Fixture {
            name: "x",
            attr_src_formats: FORMATS,
            knobs: KNOBS,
            reject_reason: None,
            stderr: "",
        };
        let good = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&good, &fixture).is_ok());
        assert_eq!(fixture.formats(), "10,20");
        let bad_blob = json!({
            "name": "x",
            "blob": "y.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&bad_blob, &fixture).is_err());
        let bad_formats = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&bad_formats, &fixture).is_err());
        let bad_knobs = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": []
        });
        assert!(check_entry_metadata(&bad_knobs, &fixture).is_err());
    }
}
