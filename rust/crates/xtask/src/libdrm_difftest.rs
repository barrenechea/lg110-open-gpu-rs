use std::collections::BTreeMap;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::libdrm_abi;
use crate::winsys_difftest::Target;
use crate::{Paths, capture_stdout, run_command};

const LIBDRM: &str = "bridge/libdrm-gsgpu";
const WORK_DIR: &str = "target/libdrm-difftest";
const ID_TABLE_VARIABLE: &str = "GSGPU_ASIC_ID_TABLE";
const ID_TABLE: &str = "gsgpu.ids";
const FOURCC_TABLE: &str = "generated_static_table_fourcc.h";
const CORE_SOURCES: [&str; 3] = ["xf86drm.c", "xf86drmHash.c", "xf86drmRandom.c"];
const DEFINES: [&str; 4] = [
    "-D_GNU_SOURCE",
    "-DMAJOR_IN_SYSMACROS=1",
    "-DHAVE_LIBDRM_ATOMIC_PRIMITIVES=1",
    "-DHAVE_VISIBILITY=1",
];
const HARNESS: [(&str, &str); 3] = [
    ("libdrm_fake_kernel.h", include_str!("libdrm_fake_kernel.h")),
    ("libdrm_fake_kernel.c", include_str!("libdrm_fake_kernel.c")),
    ("libdrm_scenarios.c", include_str!("libdrm_scenarios.c")),
];

#[derive(Debug)]
struct IntendedDifference {
    parity_row: &'static str,
    scenario: &'static str,
    c: &'static str,
    rust: &'static str,
}

const NO_VERSION: &str = "gsgpu_device_initialize: drmGetVersion failed\n\
                          gsgpu_device_initialize = -9 errno 13\n\
                          version 0xaaaaaaaa.0xbbbbbbbb, no device\n\
                          exit 0\n";

const INTENDED_DIFFERENCES: [IntendedDifference; 4] = [
    IntendedDifference {
        parity_row: "libdrm-flink-fd-replaced",
        scenario: "authenticate_twice",
        c: "  dup(7) = 8\n",
        rust: "  dup(7) = 8\n  close(6)\n",
    },
    IntendedDifference {
        parity_row: "libdrm-version-refused",
        scenario: "refuse_the_version",
        c: "signal 11\n",
        rust: NO_VERSION,
    },
    IntendedDifference {
        parity_row: "libdrm-version-refused",
        scenario: "refuse_the_version_strings",
        c: "signal 11\n",
        rust: NO_VERSION,
    },
    IntendedDifference {
        parity_row: "libdrm-device-name-stored",
        scenario: "open_with_one_free_descriptor",
        c: "\x20 ioctl(3, 0xc0406400) VERSION name=0 date=0 desc=0 = 0\n\
             \x20 ioctl(3, 0xc0406400) VERSION name=0 date=0 desc=0 = 0\n\
             \x20 dup(3) = 5\n\
             \x20 ioctl(5, 0x40206445) INFO query=0 size=4 request=0,0,0,0 = 0\n\
             \x20 ioctl(5, 0x40206445) INFO query=0x16 size=352 request=0,0,0,0 = 0\n\
             gsgpu_device_initialize = 0\n\
             version 0x1.0x5, device\n\
             same 0\n\
             \x20 close(4)\n\
             gsgpu_device_deinitialize = 0\n\
             \x20 close(5)\n",
        rust: "\x20 ioctl(4, 0xc0286405) GET_CLIENT idx=0 auth=0 pid=0 uid=0 magic=0 iocs=0 = 0\n\
             gsgpu_device_initialize = 0\n\
             version 0x1.0x5, device\n\
             same 1\n\
             gsgpu_device_deinitialize = 0\n\
             \x20 close(4)\n",
    },
];

/// Compares the C and the Rust library on the host and on `LoongArch`.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let work = paths
        .workspace
        .join(WORK_DIR)
        .join(format!("work-{}", std::process::id()));
    let scenarios = run_in(paths, &work)
        .map_err(|err| format!("{err}. The work dir is kept at {}", work.display()))?;
    drop(fs::remove_dir_all(&work));
    eprintln!(
        "libdrm-difftest: {scenarios} scenarios match on the host and {}",
        Paths::LOONGARCH
    );
    Ok(())
}

fn run_in(paths: &Paths, work: &Path) -> Result<usize, Box<dyn Error>> {
    let sources = work.join("src");
    fs::create_dir_all(&sources)?;
    for (name, text) in HARNESS {
        fs::write(sources.join(name), text)?;
    }
    let libdrm = paths.repo.join(LIBDRM);
    let mut generate = Command::new("python3");
    generate
        .arg(libdrm.join("gen_table_fourcc.py"))
        .arg(libdrm.join("include/drm/drm_fourcc.h"))
        .arg(sources.join(FOURCC_TABLE));
    run_command(generate)?;

    let mut scenarios = 0;
    for target in [Target::Host, Target::LoongArch] {
        let c = run_side(paths, target, work, "c", |library| {
            build_c_library(paths, target, &sources, library)
        })?;
        let rust = run_side(paths, target, work, "rust", |library| {
            build_rust_library(paths, target, library)
        })?;
        check_coverage(&c, libdrm_abi::PORTED)?;
        scenarios = compare(&c, &rust).map_err(|err| format!("{}: {err}", target.name()))?;
    }
    Ok(scenarios)
}

/// Builds one library and the scenarios on it, and returns what they print.
fn run_side(
    paths: &Paths,
    target: Target,
    work: &Path,
    side: &str,
    build_library: impl FnOnce(&Path) -> Result<(), Box<dyn Error>>,
) -> Result<String, Box<dyn Error>> {
    let directory = work.join(format!("{}-{side}", target.name()));
    fs::create_dir_all(&directory)?;
    let library = directory.join(libdrm_abi::reference_soname(paths)?);
    build_library(&library)?;
    let program = directory.join("scenarios");
    let sources = work.join("src");
    let mut compile = compiler(paths, target, &sources);
    compile
        .args(["-Wall", "-Wextra", "-Werror", "-rdynamic", "-o"])
        .arg(&program)
        .arg(sources.join("libdrm_scenarios.c"))
        .arg(sources.join("libdrm_fake_kernel.c"))
        .arg(&library);
    run_command(compile)?;
    let mut scenarios = target.run_command(&program, paths);
    scenarios
        .current_dir(&directory)
        .env("LD_LIBRARY_PATH", &directory)
        .env_remove("LIBGL_DEBUG");
    let lines: Vec<String> = capture_stdout(scenarios)?
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(b"qemu: uncaught target signal"))
        .map(|line| line.escape_ascii().to_string())
        .collect();
    let output = lines.join("\n");
    fs::write(directory.join("output"), &output)?;
    Ok(output)
}

fn compiler(paths: &Paths, target: Target, sources: &Path) -> Command {
    let libdrm = paths.repo.join(LIBDRM);
    let mut command = Command::new(target.cc(paths));
    command.args(["-O1", "-g"]).args(DEFINES);
    for include in [
        libdrm.clone(),
        libdrm.join("include/drm"),
        libdrm.join("gsgpu"),
        sources.to_path_buf(),
    ] {
        command.arg("-I").arg(include);
    }
    command
}

fn build_c_library(
    paths: &Paths,
    target: Target,
    sources: &Path,
    library: &Path,
) -> Result<(), Box<dyn Error>> {
    let libdrm = paths.repo.join(LIBDRM);
    let mut c_sources: Vec<PathBuf> = fs::read_dir(libdrm.join("gsgpu"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    c_sources.retain(|path| path.extension() == Some(OsStr::new("c")));
    c_sources.extend(CORE_SOURCES.map(|name| libdrm.join(name)));
    let mut soname = OsString::from("-Wl,-soname,");
    soname.push(library.file_name().unwrap_or_default());
    let mut compile = compiler(paths, target, sources);
    compile
        .args(["-shared", "-fPIC", "-w", "-o"])
        .arg(library)
        .arg(soname)
        .arg(format!("-D{ID_TABLE_VARIABLE}=\"{ID_TABLE}\""))
        .args(c_sources);
    run_command(compile)
}

fn build_rust_library(paths: &Paths, target: Target, library: &Path) -> Result<(), Box<dyn Error>> {
    let mut build = libdrm_abi::library_build(paths, target);
    build.env(ID_TABLE_VARIABLE, ID_TABLE).env(
        "CARGO_TARGET_DIR",
        paths.workspace.join(WORK_DIR).join("cargo"),
    );
    fs::copy(libdrm_abi::built_library(build)?, library)?;
    Ok(())
}

/// Requires a call of every ported function that does not fail.
fn check_coverage(output: &str, ported: &[&str]) -> Result<(), String> {
    let missing: Vec<&str> = ported
        .iter()
        .copied()
        .filter(|name| {
            let call = format!("{name} = ");
            !output
                .lines()
                .filter_map(|line| line.strip_prefix(&call))
                .any(|result| !result.starts_with('-'))
        })
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("no scenario calls with success: {missing:?}"))
    }
}

fn split_scenarios(output: &str) -> BTreeMap<&str, &str> {
    output
        .split("== ")
        .filter_map(|scenario| scenario.split_once('\n'))
        .collect()
}

/// Requires the same record of each scenario, but for the intended differences.
fn compare(c: &str, rust: &str) -> Result<usize, String> {
    let (c, rust) = (split_scenarios(c), split_scenarios(rust));
    if !c.keys().eq(rust.keys()) || c.is_empty() {
        return Err(format!(
            "scenarios differ: C {:?}, Rust {:?}",
            c.keys(),
            rust.keys()
        ));
    }
    for (name, c_record) in &c {
        let mut expected = String::from(*c_record);
        for difference in &INTENDED_DIFFERENCES {
            if difference.scenario == *name {
                if expected.matches(difference.c).count() != 1 {
                    return Err(format!(
                        "{name}: the C lacks its side of {}",
                        difference.parity_row
                    ));
                }
                expected = expected.replace(difference.c, difference.rust);
            }
        }
        if !expected.ends_with("\nexit 0\n") {
            return Err(format!("{name}: the C program does not finish"));
        }
        let actual = rust[name];
        if expected != actual {
            let line = expected
                .lines()
                .zip(actual.lines())
                .take_while(|(expected, actual)| expected == actual)
                .count();
            return Err(format!(
                "{name}, line {}: expected {:?}, the Rust library gives {:?}",
                line + 1,
                expected.lines().nth(line),
                actual.lines().nth(line)
            ));
        }
    }
    Ok(c.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: &str = "== authenticate_twice\n  dup(7) = 8\nexit 0\n";
    const RUST_REST: &str = "== authenticate_twice\n  dup(7) = 8\n  close(6)\nexit 0\n";

    #[test]
    fn compare_accepts_only_the_intended_differences() {
        assert_eq!(compare(REST, RUST_REST), Ok(1));
        assert!(compare(REST, REST).is_err());
        assert!(compare(RUST_REST, RUST_REST).is_err());
    }

    #[test]
    fn compare_rejects_a_changed_a_missing_and_an_extra_line() {
        let c = "== a\none\ntwo\nexit 0\n";

        assert_eq!(compare(c, c), Ok(1));
        for rust in [
            "== a\none\nthree\nexit 0\n",
            "== a\none\nexit 0\n",
            "== a\none\ntwo\nexit 0\nthree\n",
        ] {
            assert!(compare(c, rust).is_err(), "{rust}");
        }
    }

    #[test]
    fn compare_requires_the_same_scenarios() {
        let (a, b) = ("== a\nx\nexit 0\n", "== b\nx\nexit 0\n");

        assert!(compare(a, b).is_err());
        assert!(compare(&[a, b].concat(), a).is_err());
        assert!(compare("", "").is_err());
    }

    #[test]
    fn compare_rejects_a_crash_on_both_sides() {
        let crash = "== a\nx\nsignal 6\n";

        assert!(compare(crash, crash).is_err());
    }

    #[test]
    fn every_intended_difference_has_a_parity_row() {
        let rows = include_str!("../../../PARITY.tsv");

        for IntendedDifference { parity_row, .. } in INTENDED_DIFFERENCES {
            let is_row = |row: &str| {
                row.starts_with(&format!("{parity_row}\t")) && row.contains("\tintentional-diff\t")
            };
            assert!(rows.lines().any(is_row), "{parity_row}");
        }
    }

    #[test]
    fn coverage_needs_a_call_that_does_not_fail() {
        assert!(check_coverage("f = -1\nf = 0\n", &["f"]).is_ok());
        assert!(check_coverage("f = -1\n", &["f"]).is_err());
        assert!(check_coverage("ff = 0\n", &["f"]).is_err());
    }
}
