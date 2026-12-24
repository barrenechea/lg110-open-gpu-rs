use std::collections::BTreeSet;
use std::error::Error;
use std::ffi::{c_char, c_void};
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

macro_rules! prototypes {
    ($($function:ident($($argument:tt),*)),* $(,)?) => {
        pub(crate) const PORTED: &[&str] = &[$(stringify!($function)),*];

        /// Spells the C type of each ported function.
        fn prototype_facts() -> Vec<String> {
            vec![$({
                let function: unsafe extern "C" fn($($argument),*) -> _ = abi::$function;
                format!(
                    "__builtin_types_compatible_p(__typeof__({}), {})",
                    stringify!($function),
                    function.spelling()
                )
            }),*]
        }
    };
}

prototypes! {
    gsgpu_bo_alloc(_, _, _),
    gsgpu_bo_cpu_map(_, _),
    gsgpu_bo_cpu_unmap(_),
    gsgpu_bo_export(_, _, _),
    gsgpu_bo_free(_),
    gsgpu_bo_import(_, _, _, _),
    gsgpu_bo_list_create(_, _, _, _, _),
    gsgpu_bo_list_destroy(_),
    gsgpu_bo_list_update(_, _, _, _),
    gsgpu_bo_query_info(_, _),
    gsgpu_bo_set_metadata(_, _),
    gsgpu_bo_va_op(_, _, _, _, _, _),
    gsgpu_bo_va_op_raw(_, _, _, _, _, _, _),
    gsgpu_bo_wait_for_idle(_, _, _),
    gsgpu_create_bo_from_user_mem(_, _, _, _),
    gsgpu_cs_create_semaphore(_),
    gsgpu_cs_ctx_create(_, _),
    gsgpu_cs_ctx_create2(_, _, _),
    gsgpu_cs_ctx_free(_),
    gsgpu_cs_destroy_semaphore(_),
    gsgpu_cs_query_fence_status(_, _, _, _),
    gsgpu_cs_query_reset_state(_, _, _),
    gsgpu_cs_signal_semaphore(_, _, _, _, _),
    gsgpu_cs_submit(_, _, _, _),
    gsgpu_cs_wait_fences(_, _, _, _, _, _),
    gsgpu_cs_wait_semaphore(_, _, _, _, _),
    gsgpu_device_deinitialize(_),
    gsgpu_device_initialize(_, _, _, _),
    gsgpu_get_marketing_name(_),
    gsgpu_query_buffer_size_alignment(_, _),
    gsgpu_query_crtc_from_id(_, _, _),
    gsgpu_query_firmware_version(_, _, _, _, _, _),
    gsgpu_query_gds_info(_, _),
    gsgpu_query_gpu_info(_, _),
    gsgpu_query_heap_info(_, _, _, _),
    gsgpu_query_hw_ip_count(_, _, _),
    gsgpu_query_hw_ip_info(_, _, _, _),
    gsgpu_query_info(_, _, _, _),
    gsgpu_query_sensor_info(_, _, _, _),
    gsgpu_query_sw_info(_, _, _),
    gsgpu_read_mm_registers(_, _, _, _, _, _),
    gsgpu_va_range_alloc(_, _, _, _, _, _, _, _),
    gsgpu_va_range_free(_),
    gsgpu_va_range_query(_, _, _, _),
}

trait Prototype {
    fn spelling(self) -> String;
}

macro_rules! arities {
    ($(($($argument:ident),*)),* $(,)?) => {
        $(impl<R: CType, $($argument: CType),*> Prototype
            for unsafe extern "C" fn($($argument),*) -> R
        {
            fn spelling(self) -> String {
                format!("{} ({})", R::base(), [$($argument::base()),*].join(", "))
            }
        })*
    };
}

arities!(
    (A),
    (A, B),
    (A, B, C),
    (A, B, C, D),
    (A, B, C, D, E),
    (A, B, C, D, E, F),
    (A, B, C, D, E, F, G),
    (A, B, C, D, E, F, G, H)
);

impl<T: CType> CType for *mut T {
    fn base() -> String {
        format!("{} *", T::base())
    }
}

impl<T: CType> CType for *const T {
    fn base() -> String {
        format!("{} const *", T::base())
    }
}

impl CType for c_void {
    fn base() -> String {
        String::from("void")
    }
}

impl CType for c_char {
    fn base() -> String {
        String::from("char")
    }
}

impl CType for u8 {
    fn base() -> String {
        String::from("__u8")
    }
}

impl CType for bool {
    fn base() -> String {
        String::from("_Bool")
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
    Device = "struct gsgpu_device",
    Semaphore = "struct gsgpu_semaphore",
    Va = "struct gsgpu_va",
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
    let soname = reference_soname(paths)?;
    for target in [Target::Host, Target::LoongArch] {
        let facts = work.join(format!("{}.c", target.name()));
        fs::write(&facts, facts_for(paths, target)?)?;
        let mut compile = Command::new(target.cc(paths));
        compile
            .args([C_STANDARD, "-fsyntax-only", "-Werror", "-include"])
            .arg(library.join(HEADER))
            .arg(facts);
        run_command(compile)?;
        check_library(
            &built_library(library_build(paths, target))?,
            &symbols,
            &soname,
        )?;
    }
    eprintln!(
        "libdrm-abi: {} facts match {C_LIBRARY}/{HEADER}, {soname} exports {} of {} symbols, on the host and {}",
        facts().len(),
        PORTED.len(),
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
    facts.extend(prototype_facts());
    facts
}

/// Spells the facts as C, with the kernel type names standing for the stdint types of the header.
fn facts_source() -> String {
    let asserts: String = facts().iter().map(|fact| static_assert(fact)).collect();
    format!(
        "#include <stddef.h>\ntypedef uint8_t __u8;\ntypedef int32_t __s32;\ntypedef uint32_t __u32;\ntypedef uint64_t __u64;\n{asserts}"
    )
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

/// Reads the soname of the C library from its build file.
pub(crate) fn reference_soname(paths: &Paths) -> Result<String, Box<dyn Error>> {
    let meson_build = paths.repo.join(C_LIBRARY).join(MESON_BUILD);
    Ok(soname(&fs::read_to_string(meson_build)?)?)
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

/// Prepares the cargo build of the Rust shared library for one target.
pub(crate) fn library_build(paths: &Paths, target: Target) -> Command {
    let args = [
        "build",
        "--locked",
        "--package",
        PACKAGE,
        "--message-format=json-render-diagnostics",
    ];
    match target {
        Target::Host => cargo(&paths.workspace, None, &args),
        Target::LoongArch => {
            paths.cross_cargo(&[args.as_slice(), &["--target", Paths::LOONGARCH]].concat())
        }
    }
}

/// Runs a build from `library_build` and returns the shared library.
pub(crate) fn built_library(build: Command) -> Result<PathBuf, Box<dyn Error>> {
    let messages = capture_stdout(build)?;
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

fn readelf(library: &Path, flag: &str) -> Result<String, Box<dyn Error>> {
    let mut command = Command::new(READELF);
    command
        .env("LC_ALL", "C")
        .args(["--wide", flag])
        .arg(library);
    Ok(String::from_utf8(capture_stdout(command)?)?)
}

/// Lists the names a shared library exports.
pub(super) fn library_exports(library: &Path) -> Result<BTreeSet<String>, Box<dyn Error>> {
    Ok(exports(&readelf(library, "--dyn-syms")?))
}

fn check_library(library: &Path, symbols: &str, soname: &str) -> Result<(), Box<dyn Error>> {
    let expected_soname = format!("Library soname: [{soname}]");
    if !readelf(library, "--dynamic")?
        .lines()
        .any(|line| line.ends_with(&expected_soname))
    {
        return Err(format!("{} lacks {expected_soname}", library.display()).into());
    }
    check_exports(&library_exports(library)?, symbols)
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

/// Requires the exports to be the ported functions, all of them symbols of the C library.
fn check_exports(exports: &BTreeSet<String>, symbols: &str) -> Result<(), Box<dyn Error>> {
    let ported = PORTED.iter().copied().map(String::from).collect();
    require_same("ported list", &ported, "Rust library", exports)?;
    let unknown: Vec<&str> = PORTED
        .iter()
        .copied()
        .filter(|name| !symbols.lines().any(|symbol| symbol == *name))
        .collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!("{SYMBOLS} lacks {unknown:?}").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public_items(keyword: &str) -> BTreeSet<String> {
        let sources = concat!(env!("CARGO_MANIFEST_DIR"), "/../drm-gsgpu/src");
        fs::read_dir(sources)
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .flat_map(|source| {
                source
                    .lines()
                    .filter_map(|line| line.strip_prefix("pub ")?.strip_prefix(keyword))
                    .filter_map(|rest| rest.split([':', ' ']).next())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn every_public_item_is_a_listed_constant_or_struct_or_a_function() {
        let consts = constants()
            .iter()
            .map(|constant| constant.rust.to_owned())
            .collect();
        let structs = RUST_STRUCTS
            .iter()
            .chain(RUST_HANDLES)
            .copied()
            .map(str::to_owned)
            .collect();

        assert_eq!(public_items("const "), consts);
        assert_eq!(public_items("struct "), structs);
        assert_eq!(
            public_items(""),
            ["const", "struct", "unsafe", "use"]
                .map(String::from)
                .into()
        );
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
    fn exports_must_be_the_ported_c_symbols() {
        let ported: BTreeSet<String> = PORTED.iter().copied().map(String::from).collect();
        let symbols = PORTED.join("\n");
        assert!(check_exports(&ported, &symbols).is_ok());
        assert!(check_exports(&ported, "").is_err());
        assert!(check_exports(&BTreeSet::new(), &symbols).is_err());

        let extra = ported.into_iter().chain([String::from("extra")]).collect();
        assert!(check_exports(&extra, &format!("{symbols}\nextra")).is_err());
    }

    #[test]
    fn a_prototype_spells_the_c_function_type() {
        let function: unsafe extern "C" fn(_, _) -> _ = abi::gsgpu_query_gpu_info;

        assert_eq!(
            function.spelling(),
            "__s32 (struct gsgpu_device *, struct gsgpu_gpu_info *)"
        );
    }
}
