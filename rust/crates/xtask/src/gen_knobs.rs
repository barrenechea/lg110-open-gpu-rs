//! `cargo xtask gen-knobs` generates the C header and `rust/KNOBS.md` from the
//! `lg1xx-knobs` declarative table, and checks that the checked-in files match a
//! fresh regeneration (`RUST_PORT.md` 6.5).
//!
//! The table is the one source of truth: the Rust `lg1xx-knobs` crate carries the
//! declarative `KNOBS` list, and this generator projects it into a C header the C
//! side can read the same knobs from and into `rust/KNOBS.md`. A `check` run
//! regenerates both and fails on any difference, so a table edit without a
//! regeneration is caught. The generator also cross-checks every knob name against
//! the frozen C read sites, the durable pin the standing literal-watch item asks
//! for: it walks the C source tree, collects the name each `os_get_option`,
//! `getenv`, `debug_get_bool_option`, `lg1xx_test_env`, `env_uint` and
//! `lg1xx_shader_bin_override` call reads, and fails when the C names and the
//! table names disagree in either direction. The `check` run also compiles the
//! generated header with the host C compiler, so a syntax slip in the projection
//! fails the check.

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lg1xx_knobs::{KNOBS, KnobRule};

use crate::Paths;

/// The generated C header, relative to the rust workspace.
const KNOBS_HEADER: &str = "crates/lg1xx-knobs/generated/lg1xx_knobs.h";

/// The generated documentation, relative to the rust workspace.
const KNOBS_DOC: &str = "KNOBS.md";

/// The C source directories the knob-name cross-check walks, relative to the repo
/// root. The Gallium driver (with its `lg1xx_aco` subdirectory) and the winsys
/// hold every C knob read site today. The check collects names only from these two
/// dirs. A read site outside them is not collected, so a knob read only outside them
/// would stay missing from the table and the check would pass.
const C_SOURCE_DIRS: &[&str] = &[
    "src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx",
    "src/userspace/mesa-lg1xx/src/gallium/winsys/lg1xx/drm",
];

/// The C functions whose first argument is the knob name, and the indirect
/// `lg1xx_shader_bin_override` helper whose fourth argument is the name. The
/// cross-check finds each call and reads the name from its argument list, the
/// first `"LG1XX_*"` literal before the matching close paren, which is the name
/// for the direct calls and the name argument for the helper (its other string
/// arguments, the stage tags, do not start with `LG1XX_`). A definition, a
/// declaration, or a helper body that reads a name variable also matches the
/// scan, but its argument list carries no `"LG1XX_*"` literal, so it yields no
/// name and only the genuine literal reads fill the set. The scan is textual with
/// no comment stripping. A comment quoting a read call also contributes its name,
/// which can keep a name in the set after its read site is gone.
const C_READ_FUNCS: &[&str] = &[
    "os_get_option(",
    "getenv(",
    "debug_get_bool_option(",
    "lg1xx_test_env(",
    "env_uint(",
    "lg1xx_shader_bin_override(",
];

/// Generates the C header and `rust/KNOBS.md`, or with `check` compares a fresh
/// regeneration against the checked-in files and fails on any difference.
pub(crate) fn run(paths: &Paths, check: bool) -> Result<(), Box<dyn Error>> {
    let header = generate_header();
    let doc = generate_doc();
    let header_path = paths.workspace.join(KNOBS_HEADER);
    let doc_path = paths.workspace.join(KNOBS_DOC);

    if check {
        let on_disk_header = fs::read_to_string(&header_path)
            .map_err(|err| format!("cannot read {KNOBS_HEADER}: {err}"))?;
        if on_disk_header != header {
            return Err(format!(
                "{KNOBS_HEADER} is stale, run `cargo xtask gen-knobs` after editing the KNOBS table"
            )
            .into());
        }
        let on_disk_doc = fs::read_to_string(&doc_path)
            .map_err(|err| format!("cannot read {KNOBS_DOC}: {err}"))?;
        if on_disk_doc != doc {
            return Err(format!(
                "{KNOBS_DOC} is stale, run `cargo xtask gen-knobs` after editing the KNOBS table"
            )
            .into());
        }
        eprintln!("gen-knobs: {KNOBS_HEADER} and {KNOBS_DOC} match the KNOBS table");
        cross_check_c_names(paths)?;
        compile_header(&header_path)?;
        Ok(())
    } else {
        if let Some(parent) = header_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&header_path, header)?;
        fs::write(&doc_path, doc)?;
        eprintln!("gen-knobs: wrote {KNOBS_HEADER} and {KNOBS_DOC}");
        Ok(())
    }
}

/// The ci entry point: regenerate and compare, failing on a stale file.
pub(crate) fn check(paths: &Paths) -> Result<(), Box<dyn Error>> {
    run(paths, true)
}

/// The C enum name for one rule, the family the rule belongs to. The rule
/// parameter (the default, the literal, the mask) stays in the Rust table, the C
/// enum carries only the family so the C side can enumerate and dispatch.
fn rule_kind(rule: &KnobRule) -> &'static str {
    match rule {
        KnobRule::TruthyFirstChar => "LG1XX_KNOB_RULE_TRUTHY_FIRST_CHAR",
        KnobRule::TruthyWhole => "LG1XX_KNOB_RULE_TRUTHY_WHOLE",
        KnobRule::OffString => "LG1XX_KNOB_RULE_OFF_STRING",
        KnobRule::DefaultOnOffIfZero => "LG1XX_KNOB_RULE_DEFAULT_ON_OFF_IF_ZERO",
        KnobRule::NotFirstByteZero => "LG1XX_KNOB_RULE_NOT_FIRST_BYTE_ZERO",
        KnobRule::FirstByteZero => "LG1XX_KNOB_RULE_FIRST_BYTE_ZERO",
        KnobRule::FirstByteOne => "LG1XX_KNOB_RULE_FIRST_BYTE_ONE",
        KnobRule::SetFirstByteNotZero => "LG1XX_KNOB_RULE_SET_FIRST_BYTE_NOT_ZERO",
        KnobRule::SetNonEmpty => "LG1XX_KNOB_RULE_SET_NON_EMPTY",
        KnobRule::Set => "LG1XX_KNOB_RULE_SET",
        KnobRule::DebugBool(_) => "LG1XX_KNOB_RULE_DEBUG_BOOL",
        KnobRule::EqualsLiteral(_) => "LG1XX_KNOB_RULE_EQUALS_LITERAL",
        KnobRule::EqualsOneOf(_) => "LG1XX_KNOB_RULE_EQUALS_ONE_OF",
        KnobRule::RetryCount => "LG1XX_KNOB_RULE_RETRY_COUNT",
        KnobRule::WaitMs => "LG1XX_KNOB_RULE_WAIT_MS",
        KnobRule::Uint(_) => "LG1XX_KNOB_RULE_UINT",
        KnobRule::EnvUint(_) => "LG1XX_KNOB_RULE_ENV_UINT",
        KnobRule::CbRetry => "LG1XX_KNOB_RULE_CB_RETRY",
        KnobRule::OracleTimeoutMs => "LG1XX_KNOB_RULE_ORACLE_TIMEOUT_MS",
        KnobRule::StrictDword(_) => "LG1XX_KNOB_RULE_STRICT_DWORD",
        KnobRule::UintGuarded { .. } => "LG1XX_KNOB_RULE_UINT_GUARDED",
        KnobRule::PositiveUint { .. } => "LG1XX_KNOB_RULE_POSITIVE_UINT",
        KnobRule::MaskedUint { .. } => "LG1XX_KNOB_RULE_MASKED_UINT",
        KnobRule::SignedStrtol { .. } => "LG1XX_KNOB_RULE_SIGNED_STRTOL",
        KnobRule::FlatMode => "LG1XX_KNOB_RULE_FLAT_MODE",
        KnobRule::RbSwapFix => "LG1XX_KNOB_RULE_RB_SWAP_FIX",
        KnobRule::SrdPow2Pad => "LG1XX_KNOB_RULE_SRD_POW2PAD",
        KnobRule::TilePermUnify => "LG1XX_KNOB_RULE_TILE_PERM_UNIFY",
        KnobRule::TbMetadata => "LG1XX_KNOB_RULE_TB_METADATA",
        KnobRule::FboPinZsBuf => "LG1XX_KNOB_RULE_FBO_PIN_ZSBUF",
        KnobRule::V0ProbeWhen => "LG1XX_KNOB_RULE_V0_PROBE_WHEN",
        KnobRule::ReadDetile => "LG1XX_KNOB_RULE_READ_DETILE",
        KnobRule::CbSrdOffscreen => "LG1XX_KNOB_RULE_CB_SRD_OFFSCREEN",
        KnobRule::Path => "LG1XX_KNOB_RULE_PATH",
    }
}

/// The Rust rule family name for one rule, the short form the documentation uses.
fn rule_family(rule: &KnobRule) -> &'static str {
    match rule {
        KnobRule::TruthyFirstChar => "TruthyFirstChar",
        KnobRule::TruthyWhole => "TruthyWhole",
        KnobRule::OffString => "OffString",
        KnobRule::DefaultOnOffIfZero => "DefaultOnOffIfZero",
        KnobRule::NotFirstByteZero => "NotFirstByteZero",
        KnobRule::FirstByteZero => "FirstByteZero",
        KnobRule::FirstByteOne => "FirstByteOne",
        KnobRule::SetFirstByteNotZero => "SetFirstByteNotZero",
        KnobRule::SetNonEmpty => "SetNonEmpty",
        KnobRule::Set => "Set",
        KnobRule::DebugBool(_) => "DebugBool",
        KnobRule::EqualsLiteral(_) => "EqualsLiteral",
        KnobRule::EqualsOneOf(_) => "EqualsOneOf",
        KnobRule::RetryCount => "RetryCount",
        KnobRule::WaitMs => "WaitMs",
        KnobRule::Uint(_) => "Uint",
        KnobRule::EnvUint(_) => "EnvUint",
        KnobRule::CbRetry => "CbRetry",
        KnobRule::OracleTimeoutMs => "OracleTimeoutMs",
        KnobRule::StrictDword(_) => "StrictDword",
        KnobRule::UintGuarded { .. } => "UintGuarded",
        KnobRule::PositiveUint { .. } => "PositiveUint",
        KnobRule::MaskedUint { .. } => "MaskedUint",
        KnobRule::SignedStrtol { .. } => "SignedStrtol",
        KnobRule::FlatMode => "FlatMode",
        KnobRule::RbSwapFix => "RbSwapFix",
        KnobRule::SrdPow2Pad => "SrdPow2Pad",
        KnobRule::TilePermUnify => "TilePermUnify",
        KnobRule::TbMetadata => "TbMetadata",
        KnobRule::FboPinZsBuf => "FboPinZsBuf",
        KnobRule::V0ProbeWhen => "V0ProbeWhen",
        KnobRule::ReadDetile => "ReadDetile",
        KnobRule::CbSrdOffscreen => "CbSrdOffscreen",
        KnobRule::Path => "Path",
    }
}

/// The polarity and value semantics of one rule, the on/off or numeric meaning
/// the rule name carries, recorded in `rust/KNOBS.md` per the unit 16d watch
/// item. The boolean rules state the on condition, the inverted rule states the
/// off condition the caller negates, the bit rules state the bit they read, and
/// the numeric and mode rules state the value they return. The match is
/// exhaustive over the `KnobRule` variants like [`rule_kind`] and [`rule_family`],
/// so a new variant fails the build here too. The strings summarize the rule
/// functions in `lg1xx-knobs`, nothing pins the prose to the rule behaviour, so a
/// rule change must update the matching string here.
fn rule_polarity(rule: &KnobRule) -> &'static str {
    match rule {
        KnobRule::TruthyFirstChar => "on when set, non-empty and the first byte is not `'0'`",
        KnobRule::TruthyWhole => "on when set, non-empty and not exactly `\"0\"`",
        KnobRule::OffString => {
            "off for `\"0\"`, `\"off\"`, `\"no\"`, `\"false\"`, the caller negates it for on"
        }
        KnobRule::DefaultOnOffIfZero => "on unless the value is exactly `\"0\"`",
        KnobRule::NotFirstByteZero => "on unless the first byte is `'0'`",
        KnobRule::FirstByteZero => "true when the first byte is `'0'`, a bit the caller reads",
        KnobRule::FirstByteOne => "true when the first byte is `'1'`, a bit the caller reads",
        KnobRule::SetFirstByteNotZero => "on when set with the first byte not `'0'`, empty on",
        KnobRule::SetNonEmpty => "on when set and non-empty",
        KnobRule::Set => "on when the value is set, bare presence",
        KnobRule::DebugBool(_) => {
            "the Mesa debug bool, the carried default for NULL and unparseable"
        }
        KnobRule::EqualsLiteral(_) => "on when the value equals the literal exactly",
        KnobRule::EqualsOneOf(_) => "on when the value equals one of the literals",
        KnobRule::RetryCount => {
            "a retry count, base-10 `atoi` parse with the default and the clamp"
        }
        KnobRule::WaitMs => "milliseconds, base-0 parse with the default",
        KnobRule::Uint(_) => "an unsigned value, base-0 parse, the default kept when unset",
        KnobRule::EnvUint(_) => "an unsigned value, the default for unset and empty",
        KnobRule::CbRetry => "a retry attempt count, unset one retry, the return retries plus one",
        KnobRule::OracleTimeoutMs => {
            "milliseconds, base-10 parse in `(0, 600000]` with the default"
        }
        KnobRule::StrictDword(_) => "a u32 dword, base 16 only for a `0x` prefix, whole string",
        KnobRule::UintGuarded { .. } => {
            "an unsigned value guarded to `[lo, hi]`, the default outside"
        }
        KnobRule::PositiveUint { .. } => "a positive unsigned value clamped to the carried max",
        KnobRule::MaskedUint { .. } => "an unsigned value masked to the carried mask",
        KnobRule::SignedStrtol { .. } => "a signed base-0 parse with the sentinel for unset",
        KnobRule::CbSrdOffscreen => "a tri-state, leading `'0'` zero, `'1'` one, else auto",
        KnobRule::FlatMode => "the flat-varying dispatch enum",
        KnobRule::RbSwapFix => "the channel-order fix mode, 0, 1 or 2",
        KnobRule::SrdPow2Pad => "the pow2-pad mode, 0, 1 or 2",
        KnobRule::TilePermUnify => "the tile permutation unify mode",
        KnobRule::TbMetadata => "the metadata value",
        KnobRule::FboPinZsBuf => "the pin-ZS-buffer mode",
        KnobRule::V0ProbeWhen => "the probe-when mode",
        KnobRule::ReadDetile => "the read-detile mode, the two alias names each carry it",
        KnobRule::Path => "on when the path is set, the path string read by the consumer",
    }
}

/// The multi-shape knobs the C reads two ways, the row-specific facts the table
/// does not carry, recorded in `rust/KNOBS.md` per the unit 16d watch item. Each
/// entry names the knob and its two C readers, the table carrying the primary.
fn multi_shape_notes() -> Vec<(&'static str, &'static str)> {
    vec![(
        "LG1XX_CLOSED_SRD",
        "the C reads it two ways, the debug-bool feature gate (`lg1xx_context.c:2456`) \
         and a truthy pitch gate (`lg1xx_screen.c:736`), which diverge on the off words. \
         The table carries the primary reader `DebugBool(false)`, the pitch gate the \
         secondary not encoded.",
    )]
}

/// Generates the C header from the table.
fn generate_header() -> String {
    let mut lines: Vec<String> = Vec::with_capacity(KNOBS.len() + 32);
    lines.push("/* lg1xx_knobs.h: the LG110 env knob table, generated from the".to_owned());
    lines.push(" * lg1xx-knobs declarative table (RUST_PORT.md 6.5). Do not edit by".to_owned());
    lines.push(" * hand. Regenerate with `cargo xtask gen-knobs`.".to_owned());
    lines.push(" *".to_owned());
    lines.push(" * One source of truth: the Rust lg1xx-knobs crate carries the".to_owned());
    lines.push(" * declarative KNOBS table, and this header is generated from it, so".to_owned());
    lines.push(" * the C side reads the same knob names and rule kinds the Rust side".to_owned());
    lines.push(" * uses. The rule parameter (the default, the literal, the mask) stays".to_owned());
    lines.push(" * in the Rust table. The C enum carries only the rule family.".to_owned());
    lines.push(" */".to_owned());
    lines.push("#ifndef LG1XX_KNOBS_H".to_owned());
    lines.push("#define LG1XX_KNOBS_H".to_owned());
    lines.push(String::new());
    lines.push(
        "/* The distinct env parse rules, one entry per rule kind the table uses. */".to_owned(),
    );
    lines.push("enum lg1xx_knob_rule {".to_owned());
    for kind in distinct_rule_kinds() {
        lines.push(format!("    {kind},"));
    }
    lines.push("};".to_owned());
    lines.push(String::new());
    lines.push("/* One declarative knob: its environment name and its parse rule. */".to_owned());
    lines.push("struct lg1xx_knob {".to_owned());
    lines.push("    const char *name;".to_owned());
    lines.push("    enum lg1xx_knob_rule rule;".to_owned());
    lines.push("};".to_owned());
    lines.push(String::new());
    lines.push("/* The declarative table, the same list the Rust lg1xx-knobs crate".to_owned());
    lines.push(" * carries. */".to_owned());
    lines.push("static const struct lg1xx_knob lg1xx_knobs[] = {".to_owned());
    for knob in KNOBS {
        lines.push(format!(
            "    {{ \"{}\", {} }},",
            knob.name,
            rule_kind(&knob.rule)
        ));
    }
    lines.push("};".to_owned());
    lines.push(String::new());
    lines.push(format!("#define LG1XX_KNOBS_COUNT {}", KNOBS.len()));
    lines.push(String::new());
    lines.push("#endif /* LG1XX_KNOBS_H */".to_owned());
    join_lines(&lines)
}

/// The distinct rule kinds in table order, for the enum.
fn distinct_rule_kinds() -> Vec<&'static str> {
    distinct(KNOBS.iter().map(|k| rule_kind(&k.rule)))
}

/// The distinct items of an iterator, in first-seen order.
fn distinct<I>(items: I) -> Vec<&'static str>
where
    I: Iterator<Item = &'static str>,
{
    let mut seen: Vec<&'static str> = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen
}

/// Generates `rust/KNOBS.md` from the table.
fn generate_doc() -> String {
    let mut lines: Vec<String> = Vec::with_capacity(KNOBS.len() + 64);
    lines.push("# LG110 env knobs".to_owned());
    lines.push(String::new());
    lines.push("> Generated from the `lg1xx-knobs` declarative table by".to_owned());
    lines.push("> `cargo xtask gen-knobs`. Do not edit by hand.".to_owned());
    lines.push(String::new());
    lines.push(format!(
        "The {}-knob matrix the LG110 driver reads. One source of truth: the Rust",
        KNOBS.len()
    ));
    lines.push("`lg1xx-knobs` crate carries the declarative `KNOBS` table, and this".to_owned());
    lines.push("file and the generated C header are projections of it (`RUST_PORT.md`".to_owned());
    lines.push("6.5).".to_owned());
    lines.push(String::new());
    lines.push("## Rule families".to_owned());
    lines.push(String::new());
    lines
        .push("Each knob's value parses under one distinct C helper. The family is the".to_owned());
    lines.push("rule the table carries. The parameter (the default, the literal, the".to_owned());
    lines.push("mask) stays in the Rust table.".to_owned());
    let mut families: Vec<(&str, usize, &'static str)> = Vec::new();
    for knob in KNOBS {
        let family = rule_family(&knob.rule);
        if let Some(entry) = families.iter_mut().find(|entry| entry.0 == family) {
            entry.1 += 1;
        } else {
            families.push((family, 1, rule_polarity(&knob.rule)));
        }
    }
    for (family, count, polarity) in families {
        lines.push(String::new());
        lines.push(format!("### {family}"));
        lines.push(String::new());
        let label = if count == 1 {
            "1 knob".to_owned()
        } else {
            format!("{count} knobs")
        };
        lines.push(format!("{label}. Semantics: {polarity}."));
    }
    lines.push(String::new());
    lines.push("## Multi-shape knobs".to_owned());
    lines.push(String::new());
    lines.push("Knobs the C reads two ways, the table carrying the primary reader and".to_owned());
    lines.push("the secondary not encoded.".to_owned());
    for (name, note) in multi_shape_notes() {
        lines.push(String::new());
        lines.push(format!("### {name}"));
        lines.push(String::new());
        lines.push(note.to_owned());
    }
    lines.push(String::new());
    lines.push("## Full table".to_owned());
    lines.push(String::new());
    lines.push("| Knob | Rule |".to_owned());
    lines.push("|---|---|".to_owned());
    for knob in KNOBS {
        lines.push(format!(
            "| `{}` | `{}` |",
            knob.name,
            rule_family(&knob.rule)
        ));
    }
    join_lines(&lines)
}

/// Joins the generated lines with newlines and a trailing newline.
fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Cross-checks every knob name against the frozen C read sites. Walks the C
/// source tree, collects the name each read call reads, and fails when the C
/// names and the table names disagree in either direction. The check is name-based
/// only. It does not compare each row's rule to the C parse shape. That fidelity
/// rests on the rule unit tests and the row comments.
fn cross_check_c_names(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let mut c_names: Vec<String> = Vec::new();
    for dir in C_SOURCE_DIRS {
        walk_c_files(&paths.repo.join(dir), &mut c_names)?;
    }
    c_names.sort();
    c_names.dedup();

    let table_names: Vec<&str> = KNOBS.iter().map(|k| k.name).collect();
    let mut missing_in_table: Vec<&str> = Vec::new();
    for name in &c_names {
        if !table_names.contains(&name.as_str()) {
            missing_in_table.push(name);
        }
    }
    let mut missing_in_c: Vec<&str> = Vec::new();
    for name in &table_names {
        if !c_names.iter().any(|c| c == name) {
            missing_in_c.push(name);
        }
    }
    if !missing_in_table.is_empty() || !missing_in_c.is_empty() {
        let mut msg = String::from("gen-knobs: the C read sites and the KNOBS table disagree");
        for name in &missing_in_table {
            let _ = write!(msg, "\n  C reads {name} but the table does not list it");
        }
        for name in &missing_in_c {
            let _ = write!(
                msg,
                "\n  the table lists {name} but no C read site names it"
            );
        }
        return Err(msg.into());
    }
    eprintln!(
        "gen-knobs: {} C knob names match the KNOBS table",
        c_names.len()
    );
    Ok(())
}

/// Compiles the generated header with the host C compiler, so a syntax slip in
/// the projection fails the check instead of passing every content gate. The
/// header is self-contained, so a syntax-only pass with warnings as errors is
/// enough. Negative control: emitting a broken line from `generate_header`,
/// regenerating, and rerunning the check fails here.
fn compile_header(path: &Path) -> Result<(), Box<dyn Error>> {
    let status = Command::new(crate::HOST_CC)
        .arg("-fsyntax-only")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-Werror")
        .arg(path)
        .status()?;
    if !status.success() {
        return Err(format!("{KNOBS_HEADER} does not compile as C").into());
    }
    eprintln!("gen-knobs: {KNOBS_HEADER} compiles as C");
    Ok(())
}

/// Walks a directory tree and collects the knob names its C, C++ and header
/// sources read.
fn walk_c_files(dir: &Path, out: &mut Vec<String>) -> Result<(), Box<dyn Error>> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current)? {
            let entry = entry?;
            let path: PathBuf = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let is_c_source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e == "c" || e == "cpp" || e == "h");
            if !is_c_source {
                continue;
            }
            let text = fs::read_to_string(&path)?;
            collect_names(&text, out);
        }
    }
    Ok(())
}

/// Collects the name each read call in `text` reads, appending to `out`.
fn collect_names(text: &str, out: &mut Vec<String>) {
    for func in C_READ_FUNCS {
        let mut from = 0usize;
        while let Some(rel) = text[from..].find(func) {
            let after = from + rel + func.len();
            if let Some(name) = first_lg1xx_literal(&text[after..]) {
                out.push(name);
            }
            from = after;
        }
    }
}

/// The first `"LG1XX_*"` literal in the argument list of one read call. `text`
/// starts just after the call's opening paren. The scan tracks the paren depth so
/// it stops at the matching close paren and skips string literals, so a paren
/// inside a string does not close the call. A call whose argument list carries no
/// `"LG1XX_*"` literal, a definition, a declaration, or a helper body that reads a
/// name variable, yields None instead of drifting to a literal later in the file.
fn first_lg1xx_literal(text: &str) -> Option<String> {
    let mut from = 0usize;
    let mut depth = 1usize;
    while from < text.len() {
        match text.as_bytes()[from] {
            b'"' => {
                let rest = &text[from + 1..];
                let end = rest.find('"')?;
                let name = &rest[..end];
                if name.starts_with("LG1XX_") {
                    return Some(name.to_string());
                }
                from += 1 + end + 1;
            }
            b'(' => {
                depth += 1;
                from += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
                from += 1;
            }
            _ => {
                from += 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{first_lg1xx_literal, multi_shape_notes, rule_family, rule_kind, rule_polarity};
    use lg1xx_knobs::{KNOBS, KnobRule};

    /// The scan reads the name argument of a read call and stops at the matching
    /// close paren, so a definition or declaration whose argument list carries no
    /// literal yields None instead of drifting to a literal in a later function.
    /// Negative control: dropping the paren-depth bound makes the definition input
    /// drift onto `LG1XX_LATER` and fails the None assert.
    #[test]
    fn first_lg1xx_literal_stops_at_the_argument_list() {
        // A direct-literal read yields the name.
        assert_eq!(
            first_lg1xx_literal("\"LG1XX_DIRECT\")"),
            Some("LG1XX_DIRECT".to_owned())
        );
        // The fourth-argument helper call yields its name argument.
        assert_eq!(
            first_lg1xx_literal("sh, buf, 1024, \"LG1XX_HELPER\", \"STAGE\")"),
            Some("LG1XX_HELPER".to_owned())
        );
        // A nested call yields the inner literal.
        assert_eq!(
            first_lg1xx_literal("getenv(\"LG1XX_NESTED\"))"),
            Some("LG1XX_NESTED".to_owned())
        );
        // A string carrying a paren does not close the call early.
        assert_eq!(
            first_lg1xx_literal("f(\"a(b\", \"LG1XX_PAREN\")"),
            Some("LG1XX_PAREN".to_owned())
        );
        // A definition or declaration whose argument list has no literal yields
        // None, not a literal from a later function.
        assert_eq!(
            first_lg1xx_literal("const char *name) { use(\"LG1XX_LATER\"); }"),
            None
        );
    }

    /// The three rule projections map the signed rule the C uses. The exhaustive
    /// matches enforce this at compile time, the test pins the strings.
    #[test]
    fn rule_projections_map_the_signed_rule() {
        let rule = KnobRule::SignedStrtol { sentinel: -1 };
        assert_eq!(rule_kind(&rule), "LG1XX_KNOB_RULE_SIGNED_STRTOL");
        assert_eq!(rule_family(&rule), "SignedStrtol");
        assert_eq!(
            rule_polarity(&rule),
            "a signed base-0 parse with the sentinel for unset"
        );
    }

    /// Every multi-shape note names a knob the table lists, so a renamed or dropped
    /// knob cannot leave a stale note in `KNOBS.md`. The note citations point at the
    /// frozen C, so they do not drift. Negative control: renaming a note's name to
    /// one the table does not list fails the assert.
    #[test]
    fn multi_shape_notes_name_table_knobs() {
        for (name, _) in multi_shape_notes() {
            assert!(
                KNOBS.iter().any(|k| k.name == name),
                "the multi-shape note {name} is not a KNOBS table row"
            );
        }
    }
}
