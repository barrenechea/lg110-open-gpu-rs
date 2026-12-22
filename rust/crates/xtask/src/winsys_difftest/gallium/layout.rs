use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{NO_EXTRA_FLAGS, RUST_SIDE_SYMBOL, TARGET, check_side, compile, mesa, record_command};
use crate::parity::MESA_BUILD;
use crate::{Paths, capture_stdout};

pub(super) const WRAP_FLAG: &str =
    "-Wl,--wrap=lg1xx_surface_level_offset,--wrap=lg1xx_surface_level_layer_stride";
const LAYOUT_C_SYMBOL: &str = "lg1xx_surface_c_side";
const RUST_CALLS: [&str; 2] = [
    "lg1xx_rs_resource_level_layer_stride",
    "lg1xx_rs_resource_level_offset",
];

struct Run {
    mode: &'static str,
    option: Option<&'static str>,
    calls: &'static [&'static str],
}

const RUNS: [Run; 5] = [
    Run {
        mode: "layout-texture",
        option: None,
        calls: &["layout_offset_1 0x4000", "layout_offset_1 0x4000"],
    },
    Run {
        mode: "layout-texture",
        option: Some("LG1XX_CLOSED_SRD"),
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
        ],
    },
    Run {
        mode: "layout-texture",
        option: Some("LG1XX_DRAW1_TEX"),
        calls: &["layout_offset_1 0x4000", "layout_offset_1 0x4000"],
    },
    Run {
        mode: "layout-depth",
        option: Some("LG1XX_DEPTH_CLEAR_TILED"),
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x4000",
            "layout_stride_0 0x4000",
        ],
    },
    Run {
        mode: "layout-mipmap",
        option: None,
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_0 0x0",
            "layout_offset_2 0x5000",
            "layout_offset_1 0x4000",
            "layout_stride_1 0x1000",
            "layout_stride_2 0x400",
        ],
    },
];

/// Compiles the route driver and the C definitions of the two shim functions.
pub(super) fn compile_objects(
    paths: &Paths,
    flags: &[String],
    sources: &Path,
    objects: &Path,
) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    let build = |name: &str, body: &str| -> Result<PathBuf, Box<dyn Error>> {
        let source = sources.join(name);
        let object = objects.join(name).with_extension("o");
        fs::write(&source, body).map_err(|err| format!("{}: {err}", source.display()))?;
        compile(paths, TARGET, flags, NO_EXTRA_FLAGS, &source, &object)?;
        Ok(object)
    };
    Ok((
        build("winsys_layout.c", include_str!("../../winsys_layout.c"))?,
        build("winsys_layout_c.c", include_str!("../../winsys_layout_c.c"))?,
    ))
}

/// Compares the calls of each helper in call order. C leaves the order between the
/// two helpers open in the depth clear.
fn check_calls(record: &str, expected: &[&str]) -> Result<(), String> {
    let mut calls: Vec<&str> = record
        .lines()
        .filter_map(|line| line.strip_prefix("obs "))
        .filter(|call| call.starts_with("layout_"))
        .collect();
    calls.sort_by_key(|call| call.starts_with("layout_stride_"));
    if calls != expected {
        return Err(format!("expected calls {expected:?}, got {calls:?}"));
    }
    Ok(())
}

fn check_run(paths: &Paths, work: &Path, binary: &Path, run: &Run) -> Result<(), Box<dyn Error>> {
    let (mut command, record) = record_command(paths, TARGET, work, binary, run.mode)?;
    command
        .env("LG1XX_NO_SUBMIT", "1")
        .env("LG1XX_IB_DUMP_FILE", "/dev/null");
    if let Some(option) = run.option {
        command.env(option, "1");
    }
    capture_stdout(command)?;
    let text = fs::read_to_string(&record).map_err(|e| format!("{}: {e}", record.display()))?;
    Ok(check_calls(&text, run.calls)?)
}

/// Fails unless Mesa's shim object calls both Rust helpers.
fn check_shim(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let object = paths
        .repo
        .join(MESA_BUILD)
        .join(mesa::surface_shim_object());
    let mut nm = Command::new(TARGET.nm(paths));
    nm.arg("--undefined-only").arg(&object);
    let listing = String::from_utf8(capture_stdout(nm)?)?;
    for call in RUST_CALLS {
        if !listing
            .lines()
            .any(|line| line.split_whitespace().last() == Some(call))
        {
            return Err(format!("{} does not call {call}", object.display()).into());
        }
    }
    Ok(())
}

pub(super) fn run(paths: &Paths, work: &Path, c: &Path, rust: &Path) -> Result<(), Box<dyn Error>> {
    check_side(paths, TARGET, c, LAYOUT_C_SYMBOL, RUST_SIDE_SYMBOL)?;
    check_side(paths, TARGET, rust, RUST_SIDE_SYMBOL, LAYOUT_C_SYMBOL)?;
    check_shim(paths)?;
    let mut errors = Vec::new();
    for binary in [c, rust] {
        for run in &RUNS {
            if let Err(err) = check_run(paths, work, binary, run) {
                errors.push(format!(
                    "{} {} {}: {err}",
                    binary.display(),
                    run.mode,
                    run.option.unwrap_or("default")
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    eprintln!(
        "winsys-difftest: Gallium mip layout calls match on LoongArch ({} routes)",
        RUNS.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_calls_keeps_the_order_within_a_helper() {
        let record = "ioctl CREATE x\nobs layout_stride_0 0x2\nobs layout_offset_1 0x4\n\
                      obs other 0x9\nobs layout_offset_0 0x0\n";
        let calls = [
            "layout_offset_1 0x4",
            "layout_offset_0 0x0",
            "layout_stride_0 0x2",
        ];
        check_calls(record, &calls).unwrap();
        assert!(check_calls(record, &[calls[1], calls[0], calls[2]]).is_err());
        assert!(check_calls(record, &calls[..2]).is_err());
        assert!(check_calls("", &calls).is_err());
    }
}
