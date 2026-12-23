//! Compares the draw packet builders of `lg1xx_state.c` with the Rust ones behind the
//! driver's `state_shim_rs.c`, over the options that change a packet and both sides of
//! each length check.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::winsys_difftest::{self, CAPI_INCLUDE_DIR, OVERLAY_DIR, STATE_SHIM, Target};
use crate::{Paths, apply_difftest, capture_stdout, parity};

const SETTERS: usize = 1 + 3 * 4 * 3 * 6 + 2 * 2 + 3 + 1 + 4 + 2 + 1;
const FIELDS: usize = 1 + 4 * 3 + 2 * 8 + 3 + 1 + 1 + 2 + 3 + 4;
const OPTIONS: usize = 64 * 3 * (8 + 2);
const TEXT_OPTIONS: usize = 6;
const TEXTS: usize = TEXT_OPTIONS * 6;
const EMITTERS: usize = 4 * 4;
const ADDRESSES: usize = 16 * (2 * 2 + 1) + 4;
const CASES: usize = SETTERS + FIELDS + OPTIONS + TEXTS + EMITTERS + ADDRESSES;

fn build(
    paths: &Paths,
    target: Target,
    dir: &Path,
    definitions: &str,
    libs: &[OsString],
) -> Result<PathBuf, Box<dyn Error>> {
    let driver = paths.repo.join(OVERLAY_DIR).join(parity::DRV_DIR);
    let bin = dir.join(format!("{}-{definitions}", target.name()));
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror"]);
    for include in [&driver, dir, &paths.workspace.join(CAPI_INCLUDE_DIR)] {
        cc.arg("-I").arg(include);
    }
    cc.arg(dir.join("main.c"))
        .arg(driver.join(format!("{definitions}.c")))
        .arg(driver.join("lg1xx_state_map.c"))
        .args(libs)
        .arg("-o")
        .arg(&bin);
    capture_stdout(cc)?;
    Ok(bin)
}

fn run_program(paths: &Paths, target: Target, bin: &Path) -> Result<String, Box<dyn Error>> {
    let output = capture_stdout(target.run_command(bin, paths))?;
    Ok(String::from_utf8(output)?)
}

/// Fails unless C ran every case and each option text gave two different states.
fn check_coverage(output: &str) -> Result<(), String> {
    let cases = output
        .lines()
        .filter(|line| line.starts_with("case "))
        .count();
    if cases != CASES {
        return Err(format!("expected {CASES} cases, C ran {cases}"));
    }
    let mut answers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for line in output.lines() {
        if let Some(text) = line.strip_prefix("case text ")
            && let Some((name, words)) = text.split_once(':')
            && let Some((option, _)) = name.split_once(' ')
        {
            answers.entry(option).or_default().insert(words);
        }
    }
    if answers.len() != TEXT_OPTIONS {
        return Err(format!("expected {TEXT_OPTIONS} options, got {answers:?}"));
    }
    match answers.iter().find(|(_, states)| states.len() != 2) {
        Some((option, states)) => Err(format!("{option} gives {} states, not 2", states.len())),
        None => Ok(()),
    }
}

fn compare(expected: &str, actual: &str) -> Result<(), String> {
    let mut lines = actual.lines();
    for want in expected.lines() {
        let got = lines.next();
        if got != Some(want) {
            let name = want.split(':').next().unwrap_or(want);
            return Err(format!("{name}: C {want:?}, shim {got:?}"));
        }
    }
    match lines.next() {
        Some(extra) => Err(format!("the shim prints more than C: {extra:?}")),
        None => Ok(()),
    }
}

fn check(paths: &Paths, target: Target, dir: &Path) -> Result<(), Box<dyn Error>> {
    let libs = match target {
        Target::Host => {
            let (archive, libs) = winsys_difftest::build_capi(paths, target)?;
            let libs = libs.into_iter().map(OsString::from);
            std::iter::once(archive.into()).chain(libs).collect()
        }
        Target::LoongArch => vec![
            winsys_difftest::archive(paths)?.into(),
            "-lm".into(),
            "-lpthread".into(),
            "-ldl".into(),
        ],
    };
    let reference = build(paths, target, dir, "lg1xx_state", &[])?;
    let shim = build(paths, target, dir, STATE_SHIM, &libs)?;
    let expected = run_program(paths, target, &reference)?;
    check_coverage(&expected)?;
    compare(&expected, &run_program(paths, target, &shim)?)?;
    Ok(())
}

pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/state-difftest")
        .join(format!("work-{}", std::process::id()));
    fs::create_dir_all(dir.join("util"))?;
    fs::write(dir.join("main.c"), include_str!("state_shim.c"))?;
    fs::write(dir.join("util/u_debug.h"), apply_difftest::STUB_U_DEBUG_H)?;
    for target in [Target::Host, Target::LoongArch] {
        check(paths, target, &dir).map_err(|err| {
            format!(
                "state-difftest {} ({}): {err}",
                target.name(),
                dir.display()
            )
        })?;
        eprintln!("state-difftest: {CASES} cases match on {}", target.name());
    }
    drop(fs::remove_dir_all(dir));
    Ok(())
}
