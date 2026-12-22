use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{NO_EXTRA_FLAGS, RUST_SIDE_SYMBOL, TARGET, check_side, compile, mesa, record_command};
use crate::parity::MESA_BUILD;
use crate::{Paths, capture_stdout};

pub(super) const WRAP_FLAG: &str = "-Wl,--wrap=lg1xx_surface_level_offset,--wrap=lg1xx_surface_level_layer_stride,\
     --wrap=lg1xx_surface_clear_zs_region_strided,--wrap=lg1xx_surface_mip_generate_layer,--wrap=usleep";
const LAYOUT_C_SYMBOL: &str = "lg1xx_surface_c_side";
const RUST_CALLS: [&str; 4] = [
    "lg1xx_rs_clear_zs_region_strided",
    "lg1xx_rs_mip_generate_layer",
    "lg1xx_rs_resource_level_layer_stride",
    "lg1xx_rs_resource_level_offset",
];

struct Run {
    mode: &'static str,
    env: &'static [(&'static str, &'static str)],
    calls: &'static [&'static str],
}

impl Run {
    fn label(&self) -> String {
        if self.env.is_empty() {
            return "default".into();
        }
        let names: Vec<&str> = self.env.iter().map(|(name, _)| *name).collect();
        names.join(" ")
    }
}

const RUNS: [Run; 18] = [
    Run {
        mode: "layout-texture",
        env: &[],
        calls: &["layout_offset_1 0x4000", "layout_offset_1 0x4000"],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_CLOSED_SRD", "1")],
        calls: &[
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
            "layout_offset_1 0x4000",
        ],
    },
    Run {
        mode: "layout-texture",
        env: &[("LG1XX_DRAW1_TEX", "1")],
        calls: &["layout_offset_1 0x4000", "layout_offset_1 0x4000"],
    },
    Run {
        mode: "layout-clear-level",
        env: &[],
        calls: &[
            "layout_clear_size 0x8000",
            "layout_clear_level 0x1",
            "layout_clear_layers 0x100000001",
            "layout_clear_stride 0x0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff1b",
            "layout_clear_hash 0x4834ea148a433985",
        ],
    },
    Run {
        mode: "layout-clear-padded",
        env: &[("LG1XX_PAD_256", "1")],
        calls: &[
            "layout_clear_size 0x8000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x1",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x4000",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0x3e1e0287c60c42a5",
        ],
    },
    Run {
        mode: "layout-clear-tiled",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x4000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffffc3",
            "layout_clear_hash 0xef421c58dd578325",
        ],
    },
    Run {
        mode: "layout-clear-tiled-merge",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1"), ("MALLOC_PERTURB_", "165")],
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x4000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x100",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0x69b9dc8cfdbda325",
        ],
    },
    Run {
        mode: "layout-clear-tiled-view",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x3000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0xc0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffff00",
            "layout_clear_hash 0xe46c960454bda325",
        ],
    },
    Run {
        mode: "layout-clear-narrow",
        env: &[("LG1XX_DEPTH_CLEAR_TILED", "1")],
        calls: &[
            "layout_offset_0 0x0",
            "layout_stride_0 0x3000",
            "layout_clear_size 0x8000",
            "layout_clear_level 0x0",
            "layout_clear_layers 0x0",
            "layout_clear_stride 0x0",
            "layout_clear_layer_stride 0x0",
            "layout_clear_word 0x3fffffc3",
            "layout_clear_hash 0x4c6fe72894978325",
        ],
    },
    Run {
        mode: "layout-mipmap",
        env: &[],
        calls: &[
            "layout_offset_1 0xc000",
            "layout_offset_0 0x0",
            "layout_offset_2 0xf000",
            "layout_offset_1 0xc000",
            "layout_stride_1 0xc00",
            "layout_stride_2 0x300",
            "layout_mip_size 0x10000",
            "layout_mip_src 0x4000",
            "layout_mip_src_stride 0x100",
            "layout_mip_src_extent 0x3000000040",
            "layout_mip_dst 0xcc00",
            "layout_mip_dst_stride 0x60",
            "layout_mip_dst_extent 0x1800000020",
            "layout_mip_format 0x15a",
            "layout_mip_size 0x10000",
            "layout_mip_src 0x8000",
            "layout_mip_src_stride 0x100",
            "layout_mip_src_extent 0x3000000040",
            "layout_mip_dst 0xd800",
            "layout_mip_dst_stride 0x60",
            "layout_mip_dst_extent 0x1800000020",
            "layout_mip_format 0x15a",
            "layout_mip_result 0x1",
            "layout_mip_size 0x10000",
            "layout_mip_src 0xcc00",
            "layout_mip_src_stride 0x60",
            "layout_mip_src_extent 0x1800000020",
            "layout_mip_dst 0xf300",
            "layout_mip_dst_stride 0x30",
            "layout_mip_dst_extent 0xc00000010",
            "layout_mip_format 0x15a",
            "layout_mip_size 0x10000",
            "layout_mip_src 0xd800",
            "layout_mip_src_stride 0x60",
            "layout_mip_src_extent 0x1800000020",
            "layout_mip_dst 0xf600",
            "layout_mip_dst_stride 0x30",
            "layout_mip_dst_extent 0xc00000010",
            "layout_mip_format 0x15a",
            "layout_mip_result 0x1",
            "layout_mip_hash 0xba875c6e8050aee5",
        ],
    },
    Run {
        mode: "layout-mipmap-integer",
        env: &[],
        calls: &[
            "layout_mip_result 0x0",
            "layout_mip_result 0x0",
            "layout_mip_hash 0xa2cde04e37602325",
        ],
    },
    Run {
        mode: "layout-mipmap-2x1",
        env: &[],
        calls: &[
            "layout_mip_result 0x0",
            "layout_mip_result 0x0",
            "layout_mip_hash 0xa2cde04e37602325",
        ],
    },
    Run {
        mode: "layout-access-subdata",
        env: &[],
        calls: &[
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xee56d155b87f4625",
        ],
    },
    Run {
        mode: "layout-access-map",
        env: &[],
        calls: &[
            "layout_offset_1 0x6000",
            "layout_access_stride 0x80",
            "layout_access_layer_stride 0x800",
            "layout_offset_3 0x7e00",
            "layout_access_stride 0x20",
            "layout_access_layer_stride 0x80",
            "layout_offset_0 0x0",
            "layout_access_stride 0x140",
            "layout_access_layer_stride 0x2800",
            "layout_offset_0 0x0",
            "layout_access_stride 0x3fc",
            "layout_access_layer_stride 0x3fc",
            "layout_access_buffer_at 0x5",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xbfeb8d626d55db65",
        ],
    },
    Run {
        mode: "layout-access-copy",
        env: &[],
        calls: &[
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_access_small_hash 0xd9543c3a30b6c69d",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0xa6f0fe2006496ead",
        ],
    },
    Run {
        mode: "layout-access-buffer",
        env: &[],
        calls: &[
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_0 0x0",
            "layout_access_buffer 0x9a2bc2e0958581c1",
            "layout_access_sleeps 0x4b",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x74a1aac385fae3e1",
        ],
    },
    Run {
        mode: "layout-access-blit",
        env: &[],
        calls: &[
            "layout_offset_0 0x0",
            "layout_offset_1 0x6000",
            "layout_offset_0 0x0",
            "layout_offset_1 0x6000",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_2 0x7800",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_2 0x3c00",
            "layout_offset_1 0x6000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_offset_3 0x7e00",
            "layout_offset_1 0x3000",
            "layout_access_small_hash 0x93580133dc6ebe1d",
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x42b313397406bded",
        ],
    },
    Run {
        mode: "layout-access-refuse",
        env: &[],
        calls: &[
            "layout_access_sleeps 0x0",
            "layout_access_size 0x7f80",
            "layout_access_hash 0x68e013c3ce050da5",
        ],
    },
];

/// Compiles the route driver and the C definitions of the four shim functions.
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
/// offset and stride helpers open in the depth clear.
fn check_calls(record: &str, expected: &[&str]) -> Result<(), String> {
    let mut calls: Vec<&str> = record
        .lines()
        .filter_map(|line| line.strip_prefix("obs "))
        .filter(|call| call.starts_with("layout_"))
        .collect();
    calls.sort_by_key(|call| {
        (
            call.starts_with("layout_clear_") || call.starts_with("layout_mip_"),
            call.starts_with("layout_stride_"),
        )
    });
    if calls != expected {
        return Err(format!("expected calls {expected:?}, got {calls:?}"));
    }
    Ok(())
}

fn check_run(paths: &Paths, work: &Path, binary: &Path, run: &Run) -> Result<(), Box<dyn Error>> {
    let (mut command, record) = record_command(paths, TARGET, work, binary, run.mode)?;
    command
        .env("LG1XX_NO_SUBMIT", "1")
        .env("LG1XX_IB_DUMP_FILE", "/dev/null")
        .envs(run.env.iter().copied());
    capture_stdout(command)?;
    let text = fs::read_to_string(&record).map_err(|e| format!("{}: {e}", record.display()))?;
    Ok(check_calls(&text, run.calls)?)
}

/// Fails unless Mesa's shim object calls the four Rust helpers.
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
                    run.label()
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    eprintln!(
        "winsys-difftest: Gallium mip layout, mip downscale, depth clear and texture access calls match on LoongArch ({} routes)",
        RUNS.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_calls_keeps_the_order_within_a_helper() {
        let record = "ioctl CREATE x\nobs layout_clear_size 0x8\nobs layout_stride_0 0x2\n\
                      obs layout_offset_1 0x4\n\
                      obs other 0x9\nobs layout_offset_0 0x0\n";
        let calls = [
            "layout_offset_1 0x4",
            "layout_offset_0 0x0",
            "layout_stride_0 0x2",
            "layout_clear_size 0x8",
        ];
        check_calls(record, &calls).unwrap();
        assert!(check_calls(record, &[calls[1], calls[0], calls[2], calls[3]]).is_err());
        assert!(check_calls(record, &calls[..3]).is_err());
        assert!(check_calls("", &calls).is_err());
    }
}
