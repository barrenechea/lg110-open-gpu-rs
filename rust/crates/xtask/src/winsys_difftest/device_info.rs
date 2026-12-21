use std::path::PathBuf;

use super::{
    CAPI_INCLUDE_DIR, DEVICE_INFO_FIELD_PREFIX, DEVICE_INFO_FIELDS_H, OVERLAY_DIR, WINSYS_DIR,
};
use crate::Paths;

pub(super) const WINSYS: &str = "lg1xx_winsys.h";
pub(super) const CAPI: &str = "lg1xx_rs.h";
const DEVICE: &str = "crates/lg1xx-winsys/src/device.rs";
const PROBE: &str = "crates/lg1xx-capi/src/lib.rs";
pub(super) const FIELDS: &str = "winsys_device_info_fields.h";

pub(super) fn check(paths: &Paths) -> Result<(), String> {
    let read = |path: PathBuf| {
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))
    };
    compare(
        &read(paths.repo.join(OVERLAY_DIR).join(WINSYS_DIR).join(WINSYS))?,
        &read(paths.workspace.join(CAPI_INCLUDE_DIR).join(CAPI))?,
        &read(paths.workspace.join(DEVICE))?,
        DEVICE_INFO_FIELDS_H,
        &read(paths.workspace.join(PROBE))?,
    )
}

fn compare(
    winsys: &str,
    capi: &str,
    device: &str,
    harness: &str,
    probe: &str,
) -> Result<(), String> {
    let fields = declarations(winsys, "struct lg1xx_device_info {", false)
        .map_err(|err| format!("{WINSYS}: {err}"))?;
    for (file, source, start, rust) in [
        (CAPI, capi, "struct lg1xx_rs_device_info {", false),
        (DEVICE, device, "pub struct DeviceInfo {", true),
    ] {
        let actual = declarations(source, start, rust).map_err(|err| format!("{file}: {err}"))?;
        check_order(file, &fields, &actual)?;
    }
    let names: Vec<_> = fields.iter().map(|&(name, _)| name).collect();
    let observations = calls(harness.lines(), DEVICE_INFO_FIELD_PREFIX, ")")
        .map_err(|err| format!("{FIELDS}: {err}"))?;
    check_order(FIELDS, &names, &observations)?;
    let probes = probe_calls(probe).map_err(|err| format!("{PROBE}: {err}"))?;
    check_order(PROBE, &names, &probes)
}

fn check_order<T: Eq + std::fmt::Debug>(
    file: &str,
    expected: &[T],
    actual: &[T],
) -> Result<(), String> {
    for index in 0..expected.len().max(actual.len()) {
        if expected.get(index) != actual.get(index) {
            return Err(format!(
                "{file} differs from {WINSYS} at field {}: expected {:?}, got {:?}",
                index + 1,
                expected.get(index),
                actual.get(index)
            ));
        }
    }
    Ok(())
}

fn body<'a>(source: &'a str, start: &str, end: &str) -> Result<Vec<&'a str>, String> {
    let mut lines = source.lines();
    let opening = lines
        .find(|line| line.trim() == start)
        .ok_or_else(|| format!("missing {start}"))?;
    if lines.clone().any(|line| line.trim() == start) {
        return Err(format!("duplicate {start}"));
    }
    let indent = opening.len() - opening.trim_start().len();
    let mut result = Vec::new();
    for line in lines {
        if line.trim() == end && (end != "}" || line.len() - line.trim_start().len() == indent) {
            return Ok(result);
        }
        result.push(line.trim());
    }
    Err(format!("missing {end} after {start}"))
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn declarations<'a>(
    source: &'a str,
    start: &str,
    rust: bool,
) -> Result<Vec<(&'a str, &'a str)>, String> {
    let mut fields = Vec::new();
    for mut line in body(source, start, if rust { "}" } else { "};" })? {
        if !rust && let Some((prefix, comment)) = line.split_once("/*") {
            if !matches!(comment.split_once("*/"), Some((_, ""))) {
                return Err(format!("invalid comment in {line}"));
            }
            line = prefix.trim_end();
        }
        if line.is_empty() || (rust && line.starts_with("///")) {
            continue;
        }
        let field = if rust {
            line.strip_prefix("pub ")
                .and_then(|s| s.strip_suffix(','))
                .and_then(|s| s.split_once(": "))
                .filter(|&(_, ty)| matches!(ty, "u32" | "u64" | "bool"))
        } else {
            line.strip_suffix(';')
                .and_then(|s| s.split_once(char::is_whitespace))
                .and_then(|(ty, name)| match ty {
                    "uint32_t" => Some((name.trim_start(), "u32")),
                    "uint64_t" => Some((name.trim_start(), "u64")),
                    "bool" => Some((name.trim_start(), "bool")),
                    _ => None,
                })
        };
        let (name, ty) = field
            .filter(|&(name, _)| identifier(name))
            .ok_or_else(|| format!("invalid declaration {line}"))?;
        if fields.iter().any(|&(previous, _)| previous == name) {
            return Err(format!("duplicate field {name}"));
        }
        fields.push((name, ty));
    }
    if fields.is_empty() {
        return Err(format!("empty {start}"));
    }
    Ok(fields)
}

fn calls<'a>(
    lines: impl Iterator<Item = &'a str>,
    prefix: &str,
    suffix: &str,
) -> Result<Vec<&'a str>, String> {
    lines
        .map(|line| {
            line.strip_prefix(prefix)
                .and_then(|s| s.strip_suffix(suffix))
                .filter(|name| identifier(name))
                .ok_or_else(|| format!("invalid field call {line:?}"))
        })
        .collect()
}

fn probe_calls(source: &str) -> Result<Vec<&str>, String> {
    let lines = body(source, "fn device_info_probe_source() -> String {", "}")?;
    let mut rest = lines.iter().copied();
    for marker in ["macro_rules! field {", "}"] {
        if !rest.any(|line| line == marker) {
            return Err(format!("missing {marker}"));
        }
    }
    let end = r#"let mut src = probes.join("\n");"#;
    let count = rest
        .clone()
        .position(|line| line == end)
        .ok_or_else(|| format!("missing {end}"))?;
    let fields = calls(rest.take(count), "field!(", ");")?;
    let compact: String = lines.concat().split_whitespace().collect();
    if compact.matches("field!").count() != fields.len() {
        return Err("unexpected field! outside the probe list".into());
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "uint32_t num_hw_gfx_contexts;\nuint64_t next;";
    const RUST: &str = "pub num_hw_gfx_contexts: u32,\npub next: u64,";
    const LIST: &str = "DEVICE_INFO_FIELD(num_hw_gfx_contexts)\nDEVICE_INFO_FIELD(next)";
    const CALLS: &str = "field!(num_hw_gfx_contexts);\nfield!(next);";

    fn fixture(c: &str, capi: &str, rust: &str, list: &str, calls: &str) -> Result<(), String> {
        compare(
            &format!("struct lg1xx_device_info {{\n{c}\n}};"),
            &format!("struct lg1xx_rs_device_info {{\n{capi}\n}};"),
            &format!("pub struct DeviceInfo {{\n{rust}\n}}"),
            list,
            &format!(
                "fn device_info_probe_source() -> String {{\n    macro_rules! field {{\n    }}\n\
                 {calls}\n    let mut src = probes.join(\"\\n\");\n}}"
            ),
        )
    }

    fn rejects(result: Result<(), String>, file: &str, detail: &str) {
        let err = result.unwrap_err();
        assert!(err.contains(file) && err.contains(detail), "{err}");
    }

    #[test]
    fn all_sources_match() -> Result<(), Box<dyn std::error::Error>> {
        check(&Paths::locate()?)?;
        Ok(())
    }

    #[test]
    fn padding_member_must_reach_every_list() {
        let c = C.replace('\n', "\nuint32_t added;\n");
        let rust = RUST.replace('\n', "\npub added: u32,\n");
        let list = LIST.replace('\n', "\nDEVICE_INFO_FIELD(added)\n");
        let calls = CALLS.replace('\n', "\nfield!(added);\n");
        rejects(fixture(&c, C, RUST, LIST, CALLS), WINSYS, "added");
        rejects(fixture(C, &c, RUST, LIST, CALLS), CAPI, "added");
        rejects(fixture(C, C, &rust, LIST, CALLS), DEVICE, "added");
        rejects(fixture(&c, &c, &rust, LIST, &calls), FIELDS, "added");
        rejects(fixture(&c, &c, &rust, &list, CALLS), PROBE, "added");
        assert_eq!(fixture(&c, &c, &rust, &list, &calls), Ok(()));
    }

    #[test]
    fn rejects_bad_declarations_and_calls() {
        let swapped = "field!(next);\nfield!(num_hw_gfx_contexts);";
        rejects(fixture(C, C, RUST, LIST, swapped), PROBE, "field 1");
        let wrong = RUST.replace("u64", "u32");
        rejects(fixture(C, C, &wrong, LIST, CALLS), DEVICE, "u64");
        rejects(fixture("", C, RUST, LIST, CALLS), WINSYS, "empty");
        rejects(
            fixture(&format!("{C}\n{C}"), C, RUST, LIST, CALLS),
            WINSYS,
            "duplicate",
        );
        for bad in ["uint32_t a, b;", "#if 1", "/* x */ uint32_t a;", "/*"] {
            rejects(fixture(bad, C, RUST, LIST, CALLS), WINSYS, bad);
        }
        rejects(fixture(C, C, "pub 9: u32,", LIST, CALLS), DEVICE, "invalid");
        rejects(
            fixture(C, C, RUST, &format!(" {LIST}"), CALLS),
            FIELDS,
            "invalid",
        );
        rejects(
            fixture(C, C, RUST, LIST, &format!("//{CALLS}")),
            PROBE,
            "invalid",
        );
    }

    #[test]
    fn requires_boundaries_and_no_extra_calls() {
        rejects(compare("", "", "", "", ""), WINSYS, "missing struct");
        rejects(
            compare("struct lg1xx_device_info {", "", "", "", ""),
            WINSYS,
            "missing };",
        );
        for call in ["field!(family);", "field !(family);"] {
            let extra = format!("{CALLS}\nlet mut src = probes.join(\"\\n\");\n{call}");
            rejects(
                fixture(C, C, RUST, LIST, &extra),
                PROBE,
                "unexpected field!",
            );
        }
    }
}
