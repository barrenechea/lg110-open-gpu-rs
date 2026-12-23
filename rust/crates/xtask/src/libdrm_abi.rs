use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::mem::{align_of, offset_of, size_of};
use std::path::{Path, PathBuf};
use std::process::Command;

use libdrm_gsgpu_rs as abi;
use serde_json::Value;

use crate::uapi_layout::{
    C_STANDARD, CHeader, CType, Preprocessors, constant_assertion, field_spelling,
    member_type_fact, static_assert,
};
use crate::winsys_difftest::Target;
use crate::{HOST_CC, Paths, capture_stdout, cargo, run_command};

const C_LIBRARY: &str = "bridge/libdrm-gsgpu/gsgpu";
const HEADER: &str = "gsgpu.h";
const HEADER_GUARD: &str = "_GSGPU_H_";
const SYMBOLS: &str = "gsgpu-symbols.txt";
const MESON_BUILD: &str = "meson.build";
const PACKAGE: &str = "drm-gsgpu";
const WORK_DIR: &str = "target/libdrm-abi";
const READELF: &str = "readelf";

const NOT_PORTED: &[&str] = &[
    "gsgpu_bo_alloc",
    "gsgpu_bo_cpu_map",
    "gsgpu_bo_cpu_unmap",
    "gsgpu_bo_export",
    "gsgpu_bo_free",
    "gsgpu_bo_import",
    "gsgpu_bo_list_create",
    "gsgpu_bo_list_destroy",
    "gsgpu_bo_list_update",
    "gsgpu_bo_query_info",
    "gsgpu_bo_set_metadata",
    "gsgpu_bo_va_op",
    "gsgpu_bo_va_op_raw",
    "gsgpu_bo_wait_for_idle",
    "gsgpu_create_bo_from_user_mem",
    "gsgpu_cs_chunk_fence_info_to_data",
    "gsgpu_cs_chunk_fence_to_dep",
    "gsgpu_cs_create_semaphore",
    "gsgpu_cs_create_syncobj",
    "gsgpu_cs_create_syncobj2",
    "gsgpu_cs_ctx_create",
    "gsgpu_cs_ctx_create2",
    "gsgpu_cs_ctx_free",
    "gsgpu_cs_destroy_semaphore",
    "gsgpu_cs_destroy_syncobj",
    "gsgpu_cs_export_syncobj",
    "gsgpu_cs_fence_to_handle",
    "gsgpu_cs_import_syncobj",
    "gsgpu_cs_query_fence_status",
    "gsgpu_cs_query_reset_state",
    "gsgpu_query_sw_info",
    "gsgpu_cs_signal_semaphore",
    "gsgpu_cs_submit",
    "gsgpu_cs_submit_raw",
    "gsgpu_cs_syncobj_export_sync_file",
    "gsgpu_cs_syncobj_import_sync_file",
    "gsgpu_cs_syncobj_reset",
    "gsgpu_cs_syncobj_signal",
    "gsgpu_cs_syncobj_wait",
    "gsgpu_cs_wait_fences",
    "gsgpu_cs_wait_semaphore",
    "gsgpu_device_deinitialize",
    "gsgpu_device_initialize",
    "gsgpu_get_marketing_name",
    "gsgpu_hw_sema_get",
    "gsgpu_hw_sema_put",
    "gsgpu_query_buffer_size_alignment",
    "gsgpu_query_crtc_from_id",
    "gsgpu_query_firmware_version",
    "gsgpu_query_gds_info",
    "gsgpu_query_gpu_info",
    "gsgpu_query_heap_info",
    "gsgpu_query_hw_ip_count",
    "gsgpu_query_hw_ip_info",
    "gsgpu_query_info",
    "gsgpu_query_sensor_info",
    "gsgpu_read_mm_registers",
    "gsgpu_va_range_alloc",
    "gsgpu_va_range_free",
    "gsgpu_va_range_query",
    "gsgpu_vm_reserve_vmid",
    "gsgpu_vm_unreserve_vmid",
];

impl<T: CType> CType for *mut T {
    fn base() -> String {
        format!("{} *", T::base())
    }
}

macro_rules! handles {
    ($($rust:ident = $c_type:literal),* $(,)?) => {
        $(impl CType for abi::$rust {
            fn base() -> String {
                String::from($c_type)
            }
        })*

        #[cfg(test)]
        const RUST_HANDLES: &[&str] = &[$(stringify!($rust)),*];
    };
}

handles! {
    Bo = "struct gsgpu_bo",
    BoList = "struct gsgpu_bo_list",
    Context = "struct gsgpu_context",
}

macro_rules! constants {
    ($kind:literal, $($c_name:ident = $rust:ident),* $(,)?) => {
        [$(Constant {
            kind: $kind,
            name: stringify!($c_name),
            #[cfg(test)]
            rust: stringify!($rust),
            value: i128::from(abi::$rust),
        }),*]
    };
}

macro_rules! structs {
    ($($rust:ident = $c_type:literal { $($field:ident),* $(,)? }),* $(,)?) => {
        $(impl CType for abi::$rust {
            fn base() -> String {
                String::from($c_type)
            }
        })*

        const STRUCT_MEMBERS: &[(&str, &[&str])] = &[
            $(($c_type, &[$(stringify!($field)),*])),*
        ];

        #[cfg(test)]
        const RUST_STRUCTS: &[&str] = &[$(stringify!($rust)),*];

        fn struct_facts() -> Vec<String> {
            let mut facts = Vec::new();
            $(
                let _every_field_is_listed: fn(&abi::$rust) = |abi::$rust { $($field: _),* }| {};
                facts.push(format!("sizeof({}) == {}", $c_type, size_of::<abi::$rust>()));
                facts.push(format!("_Alignof({}) == {}", $c_type, align_of::<abi::$rust>()));
                $(
                    let member = stringify!($field);
                    facts.push(format!(
                        "offsetof({}, {member}) == {}",
                        $c_type,
                        offset_of!(abi::$rust, $field),
                    ));
                    facts.extend(member_type_fact(
                        $c_type,
                        member,
                        &field_spelling(|value: &abi::$rust| &raw const value.$field),
                    ));
                )*
            )*
            facts
        }
    };
}

structs! {
    BoAllocRequest = "struct gsgpu_bo_alloc_request" { alloc_size, phys_alignment, preferred_heap, flags },
    BoMetadata = "struct gsgpu_bo_metadata" { flags, tiling_info, size_metadata, umd_metadata },
    BoInfo = "struct gsgpu_bo_info" { alloc_size, phys_alignment, preferred_heap, alloc_flags, metadata },
    BoImportResult = "struct gsgpu_bo_import_result" { buf_handle, alloc_size },
    GdsResourceInfo = "struct gsgpu_gds_resource_info" { gds_gfx_partition_size, compute_partition_size, gds_total_size, gws_per_gfx_partition, gws_per_compute_partition, oa_per_gfx_partition, oa_per_compute_partition },
    CsFence = "struct gsgpu_cs_fence" { context, ip_type, ip_instance, ring, fence },
    CsIbInfo = "struct gsgpu_cs_ib_info" { flags, ib_mc_address, size },
    CsFenceInfo = "struct gsgpu_cs_fence_info" { handle, offset },
    CsRequest = "struct gsgpu_cs_request" { flags, ip_type, ip_instance, ring, resources, number_of_dependencies, dependencies, number_of_ibs, ibs, seq_no, fence_info },
    BufferSizeAlignments = "struct gsgpu_buffer_size_alignments" { size_local, size_remote },
    HeapInfo = "struct gsgpu_heap_info" { heap_size, heap_usage, max_allocation },
    GpuInfo = "struct gsgpu_gpu_info" { asic_id, chip_rev, chip_external_rev, family_id, ids_flags, max_engine_clk, max_memory_clk, num_shader_engines, num_shader_arrays_per_engine, avail_quad_shader_pipes, max_quad_shader_pipes, cache_entries_per_quad_pipe, num_hw_gfx_contexts, rb_pipes, enabled_rb_pipes_mask, gpu_counter_freq, backend_disable, mc_arb_ramcfg, gb_addr_cfg, gb_tile_mode, gb_macro_tile_mode, pa_sc_raster_cfg, pa_sc_raster_cfg1, cu_active_number, cu_ao_mask, cu_bitmap, vram_type, vram_bit_width, ce_ram_size, vce_harvest_config, pci_rev_id },
}

#[derive(Debug)]
struct Constant {
    kind: &'static str,
    name: &'static str,
    #[cfg(test)]
    rust: &'static str,
    value: i128,
}

fn constants() -> Vec<Constant> {
    let mut constants = Vec::from(constants!(
        "define",
        GSGPU_CS_MAX_IBS_PER_SUBMIT = GSGPU_CS_MAX_IBS_PER_SUBMIT,
        GSGPU_TIMEOUT_INFINITE = GSGPU_TIMEOUT_INFINITE,
        GSGPU_QUERY_FENCE_TIMEOUT_IS_ABSOLUTE = GSGPU_QUERY_FENCE_TIMEOUT_IS_ABSOLUTE,
        GSGPU_VA_RANGE_32_BIT = GSGPU_VA_RANGE_32_BIT,
        GSGPU_VA_RANGE_HIGH = GSGPU_VA_RANGE_HIGH,
    ));
    constants.extend(constants!(
        "enum constant",
        gsgpu_bo_handle_type_gem_flink_name = GSGPU_BO_HANDLE_TYPE_GEM_FLINK_NAME,
        gsgpu_bo_handle_type_kms = GSGPU_BO_HANDLE_TYPE_KMS,
        gsgpu_bo_handle_type_dma_buf_fd = GSGPU_BO_HANDLE_TYPE_DMA_BUF_FD,
        gsgpu_gpu_va_range_general = GSGPU_GPU_VA_RANGE_GENERAL,
        gsgpu_sw_info_address32_hi = GSGPU_SW_INFO_ADDRESS32_HI,
    ));
    constants
}

/// Checks the ABI of the `drm-gsgpu` shared library against the C one.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let library = paths.repo.join(C_LIBRARY);
    let work = paths.workspace.join(WORK_DIR);
    fs::create_dir_all(&work)?;
    check_completeness(paths, &library.join(HEADER), &work)?;
    let symbols = fs::read_to_string(library.join(SYMBOLS))?;
    let soname = soname(&fs::read_to_string(library.join(MESON_BUILD))?)?;
    for target in [Target::Host, Target::LoongArch] {
        let facts = work.join(format!("{}.c", target.name()));
        fs::write(&facts, facts_for(paths, target)?)?;
        let mut compile = Command::new(target.cc(paths));
        compile
            .args([C_STANDARD, "-fsyntax-only", "-Werror", "-include"])
            .arg(library.join(HEADER))
            .arg(facts);
        run_command(compile)?;
        check_library(&build(paths, target)?, &symbols, &soname)?;
    }
    eprintln!(
        "libdrm-abi: {} facts match {C_LIBRARY}/{HEADER}, {soname} exports {} of {} symbols, on the host and {}",
        facts().len(),
        symbols.lines().count() - NOT_PORTED.len(),
        symbols.lines().count(),
        Paths::LOONGARCH
    );
    Ok(())
}

/// Prints the C facts of the Rust library on this target.
pub(crate) fn print_facts() -> Result<(), Box<dyn Error>> {
    io::stdout().lock().write_all(facts_source().as_bytes())?;
    Ok(())
}

fn facts_for(paths: &Paths, target: Target) -> Result<Vec<u8>, Box<dyn Error>> {
    match target {
        Target::Host => Ok(facts_source().into_bytes()),
        Target::LoongArch => paths.cross_xtask("libdrm-facts"),
    }
}

fn facts() -> Vec<String> {
    let mut facts: Vec<String> = constants()
        .iter()
        .map(|constant| constant_assertion(constant.name, constant.value))
        .collect();
    facts.extend(struct_facts());
    facts
}

/// Spells the facts as C, with the kernel type names standing for the stdint types of the header.
fn facts_source() -> String {
    let asserts: String = facts().iter().map(|fact| static_assert(fact)).collect();
    format!("#include <stddef.h>\ntypedef uint32_t __u32;\ntypedef uint64_t __u64;\n{asserts}")
}

/// Requires the header and the Rust mirror to have the same structs, members and constants.
fn check_completeness(paths: &Paths, header: &Path, work: &Path) -> Result<(), Box<dyn Error>> {
    let includes = work.join("includes.h");
    fs::write(&includes, "#include <stdint.h>\n#include <stdbool.h>\n")?;
    let preprocessors = Preprocessors {
        compilers: [Path::new(HOST_CC), &paths.cross_gcc()],
        include: work,
    };
    let c = CHeader::read_with_all(header, HEADER_GUARD, &includes, &preprocessors)?.summary();
    require_same("header", &c, "Rust mirror", &rust_summary())
}

fn rust_summary() -> BTreeSet<String> {
    let constants = constants();
    let constants = constants
        .iter()
        .map(|constant| format!("{} {}", constant.kind, constant.name));
    let members = STRUCT_MEMBERS.iter().flat_map(|(c_type, members)| {
        members
            .iter()
            .map(move |member| format!("{c_type} member {member}"))
            .chain([String::from(*c_type)])
    });
    constants.chain(members).collect()
}

fn require_same(
    left_name: &str,
    left: &BTreeSet<String>,
    right_name: &str,
    right: &BTreeSet<String>,
) -> Result<(), Box<dyn Error>> {
    if left == right {
        return Ok(());
    }
    let only = |ours: &BTreeSet<String>, theirs| {
        let names: Vec<&str> = ours.difference(theirs).map(String::as_str).collect();
        names.join(", ")
    };
    Err(format!(
        "only in the {left_name}: [{}], only in the {right_name}: [{}]",
        only(left, right),
        only(right, left)
    )
    .into())
}

/// Derives the soname meson gives the C library.
fn soname(meson_build: &str) -> Result<String, String> {
    let quoted = |line: &str| line.split('\'').nth(1).map(str::to_owned);
    let mut library = meson_build
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.ends_with("= library("))
        .skip(1)
        .take_while(|line| *line != ")");
    let name = library.next().and_then(quoted);
    let arguments: Vec<&str> = library.collect();
    if let Some(argument) = arguments
        .iter()
        .find(|line| line.starts_with("soversion") || line.starts_with("name_prefix"))
    {
        return Err(format!(
            "{C_LIBRARY}/{MESON_BUILD} sets the soname with {argument}"
        ));
    }
    let version = arguments
        .iter()
        .find(|line| line.starts_with("version :"))
        .and_then(|line| quoted(line));
    let (Some(name), Some(version)) = (name, version) else {
        return Err(format!(
            "{C_LIBRARY}/{MESON_BUILD} has no library name and version"
        ));
    };
    let major = version.split('.').next().unwrap_or(&version);
    Ok(format!("lib{name}.so.{major}"))
}

/// Builds the Rust shared library for one target.
fn build(paths: &Paths, target: Target) -> Result<PathBuf, Box<dyn Error>> {
    let args = [
        "build",
        "--locked",
        "--package",
        PACKAGE,
        "--message-format=json-render-diagnostics",
    ];
    let messages = capture_stdout(match target {
        Target::Host => cargo(&paths.workspace, None, &args),
        Target::LoongArch => {
            paths.cross_cargo(&[args.as_slice(), &["--target", Paths::LOONGARCH]].concat())
        }
    })?;
    String::from_utf8(messages)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            let kinds = message["target"]["kind"].as_array();
            kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == "cdylib"))
        })
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|filename| filename.as_str().map(PathBuf::from))
        .find(|filename| {
            filename
                .extension()
                .is_some_and(|extension| extension == "so")
        })
        .ok_or_else(|| format!("cargo reported no shared library for {PACKAGE}").into())
}

fn check_library(library: &Path, symbols: &str, soname: &str) -> Result<(), Box<dyn Error>> {
    let readelf = |flag: &str| -> Result<String, Box<dyn Error>> {
        let mut command = Command::new(READELF);
        command
            .env("LC_ALL", "C")
            .args(["--wide", flag])
            .arg(library);
        Ok(String::from_utf8(capture_stdout(command)?)?)
    };
    let expected_soname = format!("Library soname: [{soname}]");
    if !readelf("--dynamic")?
        .lines()
        .any(|line| line.ends_with(&expected_soname))
    {
        return Err(format!("{} lacks {expected_soname}", library.display()).into());
    }
    check_exports(&exports(&readelf("--dyn-syms")?), symbols)
}

/// Lists the names a dynamic symbol table defines.
fn exports(dyn_syms: &str) -> BTreeSet<String> {
    dyn_syms
        .lines()
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            match columns.as_slice() {
                [_, _, _, _, bind, _, section, name, ..]
                    if *bind != "LOCAL" && *section != "UND" && *section != "Ndx" =>
                {
                    Some(String::from(*name))
                }
                _ => None,
            }
        })
        .collect()
}

/// Requires the exports and `NOT_PORTED` to split the C library's symbols.
fn check_exports(exports: &BTreeSet<String>, symbols: &str) -> Result<(), Box<dyn Error>> {
    let not_ported: BTreeSet<String> = NOT_PORTED.iter().copied().map(String::from).collect();
    let both: Vec<&String> = exports.intersection(&not_ported).collect();
    if !both.is_empty() {
        return Err(format!("exported, but still on NOT_PORTED: {both:?}").into());
    }
    let c = symbols.lines().map(String::from).collect();
    require_same(SYMBOLS, &c, "Rust library", &(exports | &not_ported))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPES_RS: &str = include_str!("../../drm-gsgpu/src/types.rs");

    fn public_items(keyword: &str) -> BTreeSet<&'static str> {
        TYPES_RS
            .lines()
            .filter_map(|line| line.strip_prefix("pub ")?.strip_prefix(keyword))
            .filter_map(|rest| rest.split([':', ' ']).next())
            .collect()
    }

    #[test]
    fn every_public_item_of_types_rs_is_a_listed_constant_or_struct() {
        let consts: BTreeSet<&str> = constants().iter().map(|constant| constant.rust).collect();
        let structs: BTreeSet<&str> = RUST_STRUCTS.iter().chain(RUST_HANDLES).copied().collect();

        assert_eq!(public_items("const "), consts);
        assert_eq!(public_items("struct "), structs);
        assert_eq!(public_items(""), BTreeSet::from(["const", "struct"]));
    }

    #[test]
    fn soname_follows_the_library_call() {
        let meson = "x = other(\n  'first',\n  version : '9.0',\n)\n\
                     lib = library(\n  'some_name',\n  [\n    'a.c',\n  ],\n  version : '3.1.4',\n)\n\
                     pkg.generate(\n  version : '7',\n)\n";

        assert_eq!(soname(meson).unwrap(), "libsome_name.so.3");
    }

    #[test]
    fn soname_requires_a_version_inside_the_library_call() {
        let meson = "lib = library(\n  'some_name',\n)\npkg.generate(\n  version : '7',\n)\n";

        assert!(soname(meson).is_err());
    }

    #[test]
    fn soname_rejects_arguments_that_override_it() {
        for argument in ["soversion : '2'", "name_prefix : 'x'"] {
            let meson = format!("l = library(\n  'a',\n  {argument},\n  version : '1.0',\n)\n");

            assert!(soname(&meson).is_err(), "{argument}");
        }
    }

    #[test]
    fn exports_are_the_defined_global_and_weak_symbols() {
        let table = "Symbol table '.dynsym' contains 5 entries:\n   \
                     Num:    Value          Size Type    Bind   Vis      Ndx Name\n     \
                     0: 0000000000000000     0 NOTYPE  LOCAL  DEFAULT  UND \n     \
                     1: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND malloc@GLIBC_2.2.5 (2)\n     \
                     2: 0000000000001000     8 FUNC    GLOBAL DEFAULT   12 strong\n     \
                     3: 0000000000002000     8 FUNC    WEAK   DEFAULT   12 weak\n     \
                     4: 0000000000003000     8 FUNC    LOCAL  DEFAULT   12 local\n";

        assert_eq!(exports(table), ["strong", "weak"].map(String::from).into());
    }

    #[test]
    fn exports_must_complete_the_symbol_list_without_overlap() {
        let mut symbols = NOT_PORTED.join("\n");
        assert!(check_exports(&BTreeSet::new(), &symbols).is_ok());

        let exported = BTreeSet::from([String::from("gsgpu_new")]);
        assert!(check_exports(&exported, &symbols).is_err());
        symbols.push_str("\ngsgpu_new\n");
        assert!(check_exports(&exported, &symbols).is_ok());
        assert!(check_exports(&BTreeSet::new(), &symbols).is_err());

        let both = exported
            .into_iter()
            .chain([String::from(NOT_PORTED[0])])
            .collect();
        assert!(check_exports(&both, &symbols).is_err());
    }
}
