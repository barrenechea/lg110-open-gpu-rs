//! Compares the state map of `lg1xx_state_map.c` with the Rust one behind the driver's
//! `state_map_shim_rs.c`: results, prints, option texts and the reads past a short
//! detile source.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use crate::winsys_difftest::{self, CAPI_INCLUDE_DIR, OVERLAY_DIR, STATE_MAP_SHIM, Target};
use crate::{Paths, apply_difftest, capture_stdout, parity};

const REFERENCE: &str = "lg1xx_state_map";
const OPTIONS: &str = "options";
const SIGSEGV: i32 = 11;

/// Each group with the cases C must run.
const GROUPS: [(&str, usize); 9] = [
    ("srd", 2957),
    ("tile", 2056),
    ("detile", 1726),
    ("apply", 1559),
    ("clear", 1068),
    ("parts", 1097),
    ("consts", 132),
    (OPTIONS, 522),
    ("arrays", 7),
];

/// The pairs of an option and a function that reads it.
const PROBES: usize = 64;

/// The options that do not give exactly two different results.
const OPTION_RESULTS: [(&str, usize); 5] = [
    ("SLOT86_RESET", 1),
    ("TEST_CLEAR_IA_BIT22", 1),
    ("CB_DISPLAY_LINEAR", 3),
    ("TEST_S10", 6),
    ("TEST_SLOT96_VAL", 7),
];

/// Each print run with the lines C must print to stderr.
const PRINTS: [(&str, usize); 20] = [
    ("tileperm-on", 1),
    ("tileperm-two", 1),
    ("tileperm-zero", 0),
    ("tileperm-empty", 0),
    ("tileperm-late", 0),
    ("tileperm-refused", 1),
    ("tileperm-short", 1),
    ("tileperm-unnamed", 1),
    ("tileperm-macro", 1),
    ("tileperm-xy", 1),
    ("tileperm-readback", 1),
    ("tileperm-off", 1),
    ("srd-dirty-vbo", 1),
    ("srd-dirty-texbuf", 1),
    ("srd-dirty-bit", 1),
    ("srd-dirty-late", 1),
    ("packwh-calls", 4),
    ("packwh-gates", 32),
    ("packwh-texts", 20),
    ("packwh-skips", 1),
];

/// The detile calls where C reads past the end of the source.
const GUARDS: [&str; 5] = [
    "guard-macro-swap",
    "guard-last-band",
    "guard-narrow-pitch",
    "guard-pitch-wrap",
    "guard-height-wrap",
];

struct Program<'a> {
    paths: &'a Paths,
    target: Target,
    bin: PathBuf,
}

impl Program<'_> {
    fn build<'a>(
        paths: &'a Paths,
        target: Target,
        dir: &Path,
        definitions: &str,
        libs: &[OsString],
    ) -> Result<Program<'a>, Box<dyn Error>> {
        let driver = paths.repo.join(OVERLAY_DIR).join(parity::DRV_DIR);
        let bin = dir.join(format!("{}-{definitions}", target.name()));
        let mut cc = Command::new(target.cc(paths));
        cc.args(["-std=c11", "-D_GNU_SOURCE", "-O2", "-Wall", "-Werror"]);
        for include in [&driver, dir, &paths.workspace.join(CAPI_INCLUDE_DIR)] {
            cc.arg("-I").arg(include);
        }
        cc.arg(dir.join("main.c"))
            .arg(driver.join("lg1xx_state.c"))
            .arg(driver.join(format!("{definitions}.c")))
            .args(libs)
            .arg("-lm")
            .arg("-o")
            .arg(&bin);
        capture_stdout(cc)?;
        Ok(Program { paths, target, bin })
    }

    /// Returns the exit status and the output, also of a run that fails.
    fn capture(&self, run: &str) -> Result<(ExitStatus, String), Box<dyn Error>> {
        let mut command = self.target.run_command(&self.bin, self.paths);
        let output = command.arg(run).stderr(Stdio::inherit()).output()?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        Ok((output.status, text))
    }

    fn output(&self, run: &str) -> Result<String, Box<dyn Error>> {
        let (status, output) = self.capture(run)?;
        if status.success() {
            return Ok(output);
        }
        let program = self.bin.display();
        let last = from_last_case(&output);
        Err(format!("{program} {run} exited with {status} after: {last}").into())
    }
}

fn from_last_case(output: &str) -> &str {
    let start = output.rfind("\ncase ").map_or(0, |at| at + 1);
    output[start..].trim_end()
}

fn count_lines(output: &str, prefix: &str) -> usize {
    output
        .lines()
        .filter(|line| line.starts_with(prefix))
        .count()
}

/// Fails unless each option changes the result of each function that reads it.
fn check_options(output: &str) -> Result<(), String> {
    let mut results: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut probe = "";
    for line in output.lines() {
        if let Some(case) = line.strip_prefix("case option ") {
            probe = case.rsplit_once(' ').map_or(case, |(probe, _)| probe);
        } else if let Some(result) = line.strip_prefix("result ") {
            results.entry(probe).or_default().insert(result);
        }
    }
    if results.len() != PROBES {
        return Err(format!("expected {PROBES} probes, C ran {}", results.len()));
    }
    for (probe, different) in results {
        let expected = OPTION_RESULTS
            .iter()
            .find(|(option, _)| probe.split(' ').next() == Some(*option))
            .map_or(2, |(_, count)| *count);
        if different.len() != expected {
            let count = different.len();
            return Err(format!("{probe} gives {count} results, not {expected}"));
        }
    }
    Ok(())
}

fn compare(expected: &str, actual: &str) -> Result<(), String> {
    let mut case = "";
    let mut lines = actual.lines();
    for want in expected.lines() {
        if want.starts_with("case ") {
            case = want;
        }
        let got = lines.next();
        if got != Some(want) {
            return Err(format!("{case}: C {want:?}, shim {got:?}"));
        }
    }
    match lines.next() {
        Some(extra) => Err(format!("the shim prints more than C: {extra:?}")),
        None => Ok(()),
    }
}

/// Fails unless C dies past the source and the shim refuses the call.
fn check_guard(reference: &Program, shim: &Program, run: &str) -> Result<(), Box<dyn Error>> {
    let case = format!("case {run}\n");
    let (status, output) = reference.capture(run)?;
    let has_result = count_lines(&output, "result ") != 0;
    if status.signal() != Some(SIGSEGV) || !output.starts_with(&case) || has_result {
        return Err(format!("C did not pass the source end: {status}, {output:?}").into());
    }
    let expected = format!("{case}result 0 untouched 1\n");
    let actual = shim.output(run)?;
    if actual != expected {
        return Err(format!("expected {expected:?}, shim {actual:?}").into());
    }
    Ok(())
}

fn check(paths: &Paths, target: Target, dir: &Path) -> Result<(), Box<dyn Error>> {
    let libs = winsys_difftest::capi_libs(paths, target)?;
    let reference = Program::build(paths, target, dir, REFERENCE, &[])?;
    let shim = Program::build(paths, target, dir, STATE_MAP_SHIM, &libs)?;
    for (group, cases) in GROUPS {
        let expected = reference.output(group)?;
        let count = count_lines(&expected, "case ");
        if count != cases {
            return Err(format!("{group}: expected {cases} cases, C ran {count}").into());
        }
        if group == OPTIONS {
            check_options(&expected)?;
        }
        compare(&expected, &shim.output(group)?).map_err(|err| format!("{group}: {err}"))?;
    }
    for (run, prints) in PRINTS {
        let expected = reference.output(run)?;
        let count = count_lines(&expected, "[");
        if count != prints {
            return Err(format!("{run}: expected {prints} prints, C gave {count}").into());
        }
        compare(&expected, &shim.output(run)?).map_err(|err| format!("{run}: {err}"))?;
    }
    for run in GUARDS {
        check_guard(&reference, &shim, run).map_err(|err| format!("{run}: {err}"))?;
    }
    Ok(())
}

pub(crate) fn run(paths: &Paths, host_only: bool) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/state-map-difftest")
        .join(format!("work-{}", std::process::id()));
    fs::create_dir_all(dir.join("util"))?;
    fs::write(dir.join("main.c"), include_str!("state_map_shim.c"))?;
    fs::write(dir.join("util/u_debug.h"), apply_difftest::STUB_U_DEBUG_H)?;
    let targets: &[Target] = if host_only {
        &[Target::Host]
    } else {
        &[Target::Host, Target::LoongArch]
    };
    for &target in targets {
        check(paths, target, &dir).map_err(|err| {
            format!(
                "state-map-difftest {} ({}): {err}",
                target.name(),
                dir.display()
            )
        })?;
        eprintln!(
            "state-map-difftest: {} cases and {} print runs match, and the shim refuses {} short sources, on {}",
            GROUPS.iter().map(|(_, cases)| cases).sum::<usize>(),
            PRINTS.len(),
            GUARDS.len(),
            target.name()
        );
    }
    drop(fs::remove_dir_all(dir));
    Ok(())
}
