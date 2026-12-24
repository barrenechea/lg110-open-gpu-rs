//! `cargo xtask gen-nir` generates the three checked-in files of
//! `lg1xx-nir-bindings` from the dev env Mesa trees, and checks that they match a
//! fresh regeneration.
//!
//! The bindings come from bindgen over Mesa's `src/compiler/rust/bindings.h` with
//! the C standard, defines and include paths of the driver build, for `LoongArch`.
//! A missing define can change a struct layout without an error: `ENUM_PACKED` in
//! `src/util/macros.h` is empty without `HAVE_FUNC_ATTRIBUTE_PACKED`. So
//! `nir_layout` also compiles the generated layout as C++17 with the cross `g++`
//! and the driver's flags.
//!
//! The `index_map` table holds what the generated C accessors read from
//! `nir_intrinsic_infos`. The body of each accessor is
//! `instr->const_index[nir_intrinsic_infos[instr->intrinsic].index_map[FLAG] - 1]`.
//! The bindings only declare that array and the cargo tests link no C library. The
//! opcode names come from `nir_op_infos` for the same reason.

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::mesa_flags::{DRIVER_C, driver_flags};
use crate::parity::{MESA_BUILD, MESA_SRC};
use crate::{Paths, capture_stdout, nir_layout, run_command};

const BINDINGS_H: &str = "src/compiler/rust/bindings.h";

const BINDINGS_MODULE: &str = "crates/lg1xx-nir-bindings/src/generated/mod.rs";

const BINDGEN_VERSION: &str = "0.73.2";

const BINDINGS_NAMES: &str = "nir_.*|exec_.*|util_.*|glsl_.*";

/// The generated NIR intrinsics source and header, relative to the build tree.
const NIR_INTRINSICS_C: &str = "src/compiler/nir/nir_intrinsics.c";
const NIR_INTRINSICS_H: &str = "src/compiler/nir/nir_intrinsics.h";

/// The generated module in the bindings crate, relative to the rust workspace.
const GENERATED_MODULE: &str = "crates/lg1xx-nir-bindings/src/nir_intrinsics_meta.rs";

const NIR_OPCODES_C: &str = "src/compiler/nir/nir_opcodes.c";

const OP_NAMES_MODULE: &str = "crates/lg1xx-nir-bindings/src/nir_opcodes_meta.rs";

/// `nir_num_opcodes`.
const OP_COUNT: usize = 452;

/// `nir_num_intrinsics`, the number of `nir_intrinsic_infos` entries and rows of
/// the generated table. A source whose entry count differs fails generation so a
/// drifted Mesa tree cannot emit a short or misaligned table.
const INTRINSIC_COUNT: usize = 965;

/// `NIR_INTRINSIC_NUM_INDEX_FLAGS`, the number of index flags and the width of
/// each generated row. A source whose flag count differs fails generation.
const INDEX_FLAG_COUNT: usize = 93;

/// The largest `const_index` slot an `index_map` may name, `NIR_INTRINSIC_MAX_CONST_INDEX`.
/// Slots are 1-based positions, so a parsed slot above this fails generation.
const MAX_CONST_INDEX: u8 = 9;

/// The `nir_intrinsic_index_flag` sentinel, which names the flag count and is not
/// a flag itself. The parser skips it.
const NUM_INDEX_FLAGS_SENTINEL: &str = "NIR_INTRINSIC_NUM_INDEX_FLAGS";

/// Regenerates the files, or with `check` compares them with the checked-in ones.
pub(crate) fn run(paths: &Paths, check: bool) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join(format!("target/gen-nir/{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let bindings = generate_bindings(paths, &dir)?;
    nir_layout::check(paths, &bindings_header(paths), &bindings, &dir)?;
    let index_map = generate_index_map(paths)?;
    let op_names = generate_op_names(&parse_op_names(
        &read_build_file(paths, NIR_OPCODES_C)?,
        OP_COUNT,
    )?);
    publish(paths, BINDINGS_MODULE, &bindings, check)?;
    publish(paths, GENERATED_MODULE, &index_map, check)?;
    publish(paths, OP_NAMES_MODULE, &op_names, check)?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn bindings_header(paths: &Paths) -> PathBuf {
    paths.repo.join(MESA_SRC).join(BINDINGS_H)
}

fn publish(paths: &Paths, module: &str, content: &str, check: bool) -> Result<(), Box<dyn Error>> {
    let path = paths.workspace.join(module);
    if !check {
        fs::write(&path, content)?;
        eprintln!("gen-nir: wrote {}", path.display());
        return Ok(());
    }
    let on_disk =
        fs::read_to_string(&path).map_err(|err| format!("cannot read {module}: {err}"))?;
    if on_disk != content {
        return Err(format!(
            "{module} is stale, run `cargo xtask gen-nir` after regenerating the Mesa tree"
        )
        .into());
    }
    eprintln!("gen-nir: {module} matches {MESA_BUILD}");
    Ok(())
}

fn bindgen_install() -> String {
    format!("cargo install bindgen-cli --version {BINDGEN_VERSION} --locked")
}

fn generate_bindings(paths: &Paths, dir: &Path) -> Result<String, Box<dyn Error>> {
    let mut version = Command::new("bindgen");
    version.arg("--version");
    let install = format!("Run {}", bindgen_install());
    let found = capture_stdout(version).map_err(|err| format!("bindgen: {err}. {install}"))?;
    let found = String::from_utf8(found)?;
    if found.trim() != format!("bindgen {BINDGEN_VERSION}") {
        return Err(format!("found {:?}, not {BINDGEN_VERSION}. {install}", found.trim()).into());
    }

    let output = dir.join("bindings.rs");
    let mut bindgen = Command::new("bindgen");
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .starts_with("BINDGEN_EXTRA_CLANG_ARGS")
        {
            bindgen.env_remove(name);
        }
    }
    bindgen
        .current_dir(paths.repo.join(MESA_BUILD))
        .arg(bindings_header(paths));
    for kind in ["function", "type", "var"] {
        bindgen.args([&format!("--allowlist-{kind}"), BINDINGS_NAMES]);
    }
    bindgen
        .args(["--with-derive-default", "--formatter", "none", "-o"])
        .arg(&output)
        .arg("--")
        .args(driver_flags(paths, DRIVER_C)?)
        .arg(format!("--target={}", Paths::LOONGARCH))
        .arg(format!("--sysroot={}", paths.sysroot().display()));
    run_command(bindgen)?;

    let mut rustfmt = Command::new("rustfmt");
    rustfmt
        .current_dir(&paths.workspace)
        .args(["--edition", "2024"])
        .arg(&output);
    run_command(rustfmt)?;
    Ok(fs::read_to_string(output)?)
}

fn read_build_file(paths: &Paths, file: &str) -> Result<String, String> {
    let path = paths.repo.join(MESA_BUILD).join(file);
    fs::read_to_string(&path).map_err(|err| format!("{}: {err}. Run setup.sh", path.display()))
}

fn generate_index_map(paths: &Paths) -> Result<String, Box<dyn Error>> {
    let flags = parse_index_flags(&read_build_file(paths, NIR_INTRINSICS_H)?)?;
    let table = parse_infos(
        &read_build_file(paths, NIR_INTRINSICS_C)?,
        &flags,
        INTRINSIC_COUNT,
    )?;
    Ok(generate(&table))
}

/// The `.name` of every `nir_op_infos` entry in array order, the order of the
/// `nir_op` enum.
fn parse_op_names(c_source: &str, expected_count: usize) -> Result<Vec<&str>, Box<dyn Error>> {
    let array = "\nconst nir_op_info nir_op_infos[nir_num_opcodes] = {\n";
    let (_, body) = c_source
        .split_once(array)
        .ok_or_else(|| format!("{NIR_OPCODES_C} lacks {:?}", array.trim()))?;
    let (body, _) = body
        .split_once("\n};")
        .ok_or_else(|| format!("{NIR_OPCODES_C} does not close nir_op_infos"))?;
    let names: Vec<&str> = body
        .lines()
        .filter_map(|line| line.trim().strip_prefix(".name = \"")?.strip_suffix("\","))
        .collect();
    if names.len() != expected_count {
        return Err(format!(
            "expected {expected_count} nir_op_infos names, found {}",
            names.len()
        )
        .into());
    }
    Ok(names)
}

fn generate_op_names(names: &[&str]) -> String {
    let mut out = format!(
        "//! Generated NIR opcode metadata. `cargo xtask gen-nir` writes this file from\n\
         //! the dev env Mesa build tree's `nir_opcodes.c`. Do not edit it by hand.\n\n\
         /// `nir_op_infos[op].name` of each NIR opcode, indexed by the `nir_op` value.\n\
         pub static NIR_OP_NAMES: [&str; {}] = [\n",
        names.len()
    );
    for name in names {
        let _ = writeln!(out, "    \"{name}\",");
    }
    out.push_str("];\n");
    out
}

/// The `nir_intrinsic_index_flag` names in enum order, `NIR_INTRINSIC_BASE`
/// first, with the `NIR_INTRINSIC_NUM_INDEX_FLAGS` sentinel skipped. The C enum
/// assigns implicit values 0, 1, 2, ... in declaration order, so the position in
/// this list is the flag's value.
fn parse_index_flags(header: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let end_marker = "} nir_intrinsic_index_flag;";
    let end = header
        .find(end_marker)
        .ok_or_else(|| format!("{NIR_INTRINSICS_H} lacks {end_marker}"))?;
    let start = header[..end]
        .rfind("typedef enum")
        .ok_or_else(|| format!("{NIR_INTRINSICS_H} has no enum before {end_marker}"))?;
    let body = &header[start..end];

    // The parser below maps each flag to its declaration position, which equals
    // its value only while the C enum assigns implicit values. An explicit
    // `= value` would shift the position away from the value and misalign every
    // row that maps the flag, so reject it instead of emitting a wrong table.
    if body.contains('=') {
        return Err(format!(
            "{NIR_INTRINSICS_H} index flag enum assigns an explicit value, the position parser needs implicit values"
        )
        .into());
    }

    let mut flags: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in body.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
        } else {
            flush_flag(&mut word, &mut flags);
        }
    }
    flush_flag(&mut word, &mut flags);

    if flags.len() != INDEX_FLAG_COUNT {
        return Err(format!(
            "expected {INDEX_FLAG_COUNT} index flags, found {}",
            flags.len()
        )
        .into());
    }
    Ok(flags)
}

/// Appends `word` to `flags` when it is a real flag, a `NIR_INTRINSIC_` identifier
/// that is not the count sentinel. The enum body holds only identifiers, commas,
/// braces and whitespace, so any other word is not a flag.
fn flush_flag(word: &mut String, flags: &mut Vec<String>) {
    if word.starts_with("NIR_INTRINSIC_") && word != NUM_INDEX_FLAGS_SENTINEL {
        flags.push(word.clone());
    }
    word.clear();
}

/// One parsed `nir_intrinsic_infos` entry's `index_map`, a row of the generated
/// table, `index_map[flag_value] = slot` for every flag the entry maps and `0`
/// for the rest.
type InfoRow = [u8; INDEX_FLAG_COUNT];

/// The `index_map` of every `nir_intrinsic_infos` entry, in array order, which is
/// the intrinsic enum order the C++ accessor indexes by. `expected_count` is the
/// number of entries the source must hold, `INTRINSIC_COUNT` for the real tree.
fn parse_infos(
    c_source: &str,
    flags: &[String],
    expected_count: usize,
) -> Result<Vec<InfoRow>, Box<dyn Error>> {
    let mut table: Vec<InfoRow> = Vec::new();
    let mut in_array = false;
    let mut current: Option<InfoRow> = None;

    for line in c_source.lines() {
        if !in_array {
            if line.starts_with("const nir_intrinsic_info nir_intrinsic_infos") {
                in_array = true;
            }
            continue;
        }
        // The array closes with a column-0 `};` before the next array.
        if line == "};" {
            break;
        }
        // Entries open with a column-0 `{` and close with a column-0 `},`. The
        // nested `src_components`, `indices` and `index_map` braces are indented,
        // so an exact column-0 match is an entry boundary.
        if line == "{" {
            current = Some([0; INDEX_FLAG_COUNT]);
            continue;
        }
        if line == "}," {
            if let Some(row) = current.take() {
                table.push(row);
            }
            continue;
        }
        if let Some((flag, slot)) = parse_index_map_entry(line)? {
            let value = flags
                .iter()
                .position(|name| *name == flag)
                .ok_or_else(|| format!("index_map names unknown flag {flag:?}"))?;
            if slot == 0 || slot > MAX_CONST_INDEX {
                return Err(format!(
                    "index_map for {flag:?} has slot {slot}, outside 1..{MAX_CONST_INDEX}"
                )
                .into());
            }
            if let Some(row) = current.as_mut() {
                row[value] = slot;
            }
        }
    }

    if table.len() != expected_count {
        return Err(format!(
            "expected {expected_count} nir_intrinsic_infos entries, found {}",
            table.len()
        )
        .into());
    }
    Ok(table)
}

/// Parses one `[NIR_INTRINSIC_FLAG] = slot,` line of an `index_map`, or `None`
/// for any other line. Only `index_map` uses the bracketed `flag = slot` form, so
/// this never matches the bare `indices` or `src_components` lists. Once a line
/// opens with a `[NIR_INTRINSIC_` flag its value must parse, a malformed slot is
/// drift and fails loudly instead of dropping the entry into a silent zero row.
fn parse_index_map_entry(line: &str) -> Result<Option<(String, u8)>, Box<dyn Error>> {
    let line = line.trim();
    if !line.starts_with('[') {
        return Ok(None);
    }
    let Some(bracket_end) = line.find(']') else {
        return Ok(None);
    };
    let flag = line[1..bracket_end].trim();
    if !flag.starts_with("NIR_INTRINSIC_") {
        return Ok(None);
    }
    let rest = line[bracket_end + 1..].trim();
    let Some(rest) = rest.strip_prefix('=') else {
        return Ok(None);
    };
    let slot_str = rest.trim().trim_end_matches(',').trim();
    let slot = slot_str
        .parse::<u8>()
        .map_err(|err| format!("index_map slot {slot_str:?} for {flag:?} does not parse: {err}"))?;
    Ok(Some((flag.to_owned(), slot)))
}

/// The full content of the generated module: the header prose and the table.
fn generate(table: &[InfoRow]) -> String {
    let mut out = String::with_capacity(table.len() * 200 + 512);
    out.push_str("//! Generated NIR intrinsic metadata. `cargo xtask gen-nir` writes\n");
    out.push_str("//! this file from the dev env Mesa build tree's `nir_intrinsics.c` and\n");
    out.push_str("//! `nir_intrinsics.h`. Do not edit it by hand.\n");
    out.push('\n');
    out.push_str("/// The `index_map` of each NIR intrinsic, indexed by intrinsic enum value\n");
    let _ = writeln!(
        out,
        "/// `0..{}`, each row the `NIR_INTRINSIC_NUM_INDEX_FLAGS` index-flag slots.",
        INTRINSIC_COUNT - 1
    );
    out.push_str("/// The row for intrinsic `i` is `nir_intrinsic_infos[i].index_map`, and\n");
    out.push_str("/// `row[flag]` is the 1-based `const_index` slot the flag lives at, `0`\n");
    out.push_str("/// when the intrinsic does not map it. Ported data for the\n");
    out.push_str("/// `nir_intrinsic_write_mask` and `nir_intrinsic_component` accessors.\n");
    out.push_str("#[rustfmt::skip]\n");
    let _ = writeln!(
        out,
        "pub static NIR_INTRINSIC_INDEX_MAP: [[u8; {INDEX_FLAG_COUNT}]; {}] = [",
        table.len()
    );
    for row in table {
        let cells: Vec<String> = row.iter().map(ToString::to_string).collect();
        out.push_str("    [");
        out.push_str(&cells.join(", "));
        out.push_str("],\n");
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::{
        INDEX_FLAG_COUNT, bindgen_install, generate, generate_op_names, parse_index_flags,
        parse_index_map_entry, parse_infos, parse_op_names,
    };

    const OPCODES_C: &str = "\
const nir_other_info others[1] = {
{
   .name = \"before\",
},
};

const nir_op_info nir_op_infos[nir_num_opcodes] = {
{
   .name = \"fadd\",
   .num_inputs = 2,
},
{
   .name = \"bcsel\",
   .num_inputs = 3,
},
};

   .name = \"after\",
";

    #[test]
    fn op_name_parser_reads_the_infos_in_array_order() {
        let names = parse_op_names(OPCODES_C, 2).unwrap();
        assert_eq!(names, ["fadd", "bcsel"]);
        assert!(generate_op_names(&names).ends_with(
            "pub static NIR_OP_NAMES: [&str; 2] = [\n    \"fadd\",\n    \"bcsel\",\n];\n"
        ));
    }

    #[test]
    fn op_name_parser_rejects_a_wrong_count_and_a_missing_array() {
        let err = parse_op_names(OPCODES_C, 3).unwrap_err().to_string();
        assert!(
            err.contains("expected 3 nir_op_infos names, found 2"),
            "{err}"
        );
        let err = parse_op_names("no array", 2).unwrap_err().to_string();
        assert!(err.contains("lacks"), "{err}");
    }

    #[test]
    fn readme_and_workflow_install_the_checked_bindgen() {
        for (file, text) in [
            ("rust/README.md", include_str!("../../../README.md")),
            (
                "ci.yml",
                include_str!("../../../../.github/workflows/ci.yml"),
            ),
        ] {
            assert!(text.contains(&bindgen_install()), "{file}");
        }
    }

    fn synthetic_header() -> String {
        let mut body = String::from("typedef enum {\n");
        for index in 0..INDEX_FLAG_COUNT {
            let _ = writeln!(body, "   NIR_INTRINSIC_FLAG_{index},");
        }
        body.push_str("   NIR_INTRINSIC_NUM_INDEX_FLAGS,\n} nir_intrinsic_index_flag;\n");
        body
    }

    #[test]
    fn flag_parser_keeps_enum_order_and_skips_the_sentinel() {
        let flags = parse_index_flags(&synthetic_header()).unwrap();
        assert_eq!(flags.len(), INDEX_FLAG_COUNT);
        assert_eq!(flags[0], "NIR_INTRINSIC_FLAG_0");
        assert_eq!(flags[INDEX_FLAG_COUNT - 1], "NIR_INTRINSIC_FLAG_92");
        assert!(!flags.iter().any(|f| f == "NIR_INTRINSIC_NUM_INDEX_FLAGS"));
    }

    #[test]
    fn flag_parser_rejects_a_missing_enum() {
        let err = parse_index_flags("no enum here").unwrap_err().to_string();
        assert!(err.contains("lacks"), "{err}");
    }

    #[test]
    fn flag_parser_rejects_a_wrong_flag_count() {
        let header = synthetic_header().replace("NIR_INTRINSIC_FLAG_92,", "");
        let err = parse_index_flags(&header).unwrap_err().to_string();
        assert!(err.contains("expected 93 index flags"), "{err}");
    }

    #[test]
    fn flag_parser_rejects_an_explicit_value() {
        // An explicit value would shift the flag position away from its value,
        // so the position parser rejects it instead of misaligning every row.
        let header =
            synthetic_header().replace("NIR_INTRINSIC_FLAG_5,", "NIR_INTRINSIC_FLAG_5 = 50,");
        let err = parse_index_flags(&header).unwrap_err().to_string();
        assert!(err.contains("explicit value"), "{err}");
    }

    #[test]
    fn index_map_entry_parser_reads_bracketed_slots() {
        assert_eq!(
            parse_index_map_entry("      [NIR_INTRINSIC_BASE] = 1,").unwrap(),
            Some(("NIR_INTRINSIC_BASE".to_owned(), 1))
        );
        assert_eq!(parse_index_map_entry("   .name = \"x\",").unwrap(), None);
        assert_eq!(
            parse_index_map_entry("      NIR_INTRINSIC_BASE,").unwrap(),
            None
        );
        assert_eq!(
            parse_index_map_entry("   .src_components = {").unwrap(),
            None
        );
    }

    #[test]
    fn index_map_entry_parser_rejects_an_unparseable_slot() {
        // A slot above the u8 range, a hex value or a negative is drift,
        // the parser must fail instead of dropping the entry into a silent
        // zero row.
        for slot in ["300", "0x2", "-1"] {
            let line = format!("      [NIR_INTRINSIC_BASE] = {slot},");
            let err = parse_index_map_entry(&line).unwrap_err().to_string();
            assert!(err.contains("does not parse"), "{err}");
        }
    }

    fn synthetic_c(entries: &[(&str, &[(&str, u8)])]) -> String {
        let mut out =
            String::from("const nir_intrinsic_info nir_intrinsic_infos[nir_num_intrinsics] = {\n");
        for (name, map) in entries {
            out.push_str("{\n   .name = \"");
            out.push_str(name);
            out.push_str("\",\n");
            if !map.is_empty() {
                out.push_str("   .index_map = {\n");
                for (flag, slot) in *map {
                    out.push_str("      [");
                    out.push_str(flag);
                    out.push_str("] = ");
                    out.push_str(&slot.to_string());
                    out.push_str(",\n");
                }
                out.push_str("    },\n");
            }
            out.push_str("   .flags = 0,\n},\n");
        }
        out.push_str("};\n");
        out.push_str("const char *nir_intrinsic_index_names[93] = {\n   \"base\",\n};\n");
        out
    }

    fn flags() -> Vec<String> {
        (0..INDEX_FLAG_COUNT)
            .map(|index| format!("NIR_INTRINSIC_FLAG_{index}"))
            .collect()
    }

    #[test]
    fn info_parser_reads_rows_in_array_order() {
        let source = synthetic_c(&[
            ("abort", &[]),
            (
                "store_output",
                &[("NIR_INTRINSIC_FLAG_1", 3), ("NIR_INTRINSIC_FLAG_10", 4)],
            ),
        ]);
        let rows = parse_infos(&source, &flags(), 2).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], [0; INDEX_FLAG_COUNT]);
        assert_eq!(rows[1][1], 3);
        assert_eq!(rows[1][10], 4);
        assert_eq!(rows[1][0], 0);
    }

    #[test]
    fn info_parser_rejects_a_wrong_entry_count() {
        let source = synthetic_c(&[("abort", &[])]);
        let err = parse_infos(&source, &flags(), 965).unwrap_err().to_string();
        assert!(err.contains("expected 965"), "{err}");
    }

    #[test]
    fn info_parser_rejects_an_unknown_flag() {
        let source = synthetic_c(&[("x", &[("NIR_INTRINSIC_NOPE", 1)])]);
        let err = parse_infos(&source, &flags(), 1).unwrap_err().to_string();
        assert!(err.contains("unknown flag"), "{err}");
    }

    #[test]
    fn info_parser_rejects_a_slot_out_of_range() {
        let source = synthetic_c(&[("x", &[("NIR_INTRINSIC_FLAG_0", 0)])]);
        let err = parse_infos(&source, &flags(), 1).unwrap_err().to_string();
        assert!(err.contains("outside 1..9"), "{err}");

        let source = synthetic_c(&[("x", &[("NIR_INTRINSIC_FLAG_0", 10)])]);
        let err = parse_infos(&source, &flags(), 1).unwrap_err().to_string();
        assert!(err.contains("outside 1..9"), "{err}");
    }

    #[test]
    fn generate_emits_one_row_per_intrinsic() {
        let table = vec![[0; INDEX_FLAG_COUNT], {
            let mut row = [0; INDEX_FLAG_COUNT];
            row[1] = 3;
            row
        }];
        let content = generate(&table);
        assert!(content.contains("pub static NIR_INTRINSIC_INDEX_MAP: [[u8; 93]; 2] = ["));
        // Two rows, so two `],` cell closings after the header.
        assert_eq!(content.matches("],\n").count(), 2);
    }
}
