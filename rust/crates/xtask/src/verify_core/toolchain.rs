use std::fs;
use std::path::Path;
use std::process::Command;

use super::{Outcome, Record, Verdict, python_list, run_text};

pub(crate) const TBLGEN: &str = "build/env/bin/llvm-tblgen";
pub(crate) const SYSROOT: &str = "build/env/sysroot";
pub(crate) const INCLUDE_FOLDERS: [&str; 2] = ["usr/include", "usr/include/loongarch64-linux-gnu"];
pub(crate) const CROSS_GCC: &str = "build/env/bin/loongarch64-linux-gnu-gcc";
pub(crate) const SMOKE_SOURCE: &str = "#include <stdio.h>\nint main(void){return 0;}\n";
pub(crate) const FILE_TEXT_LIMIT: usize = 70;
pub(crate) const WORK_DIR: &str = "rust/target/verify-core";

/// Runs gates D1 to D3.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    [
        ("D1-tblgen-801", tblgen_version(repo)),
        ("D2-sysroot-shape", Ok(sysroot_shape(repo))),
        ("D3-cross-smoke", cross_smoke(repo)),
    ]
    .map(|(id, outcome)| Record { id, outcome })
    .into()
}

fn tblgen_version(repo: &Path) -> Outcome {
    let printed = run_text(Command::new(repo.join(TBLGEN)).arg("--version"))?.stdout;
    Ok((
        Verdict::pass_if(printed.contains("8.0.1")),
        last_line(&printed, 60),
    ))
}

fn sysroot_shape(repo: &Path) -> (Verdict, String) {
    let sysroot = repo.join(SYSROOT);
    let found: Vec<&str> = INCLUDE_FOLDERS
        .into_iter()
        .filter(|folder| sysroot.join(folder).is_dir())
        .collect();
    (
        Verdict::pass_if(!found.is_empty()),
        format!("found={}", python_list(found)),
    )
}

fn cross_smoke(repo: &Path) -> Outcome {
    let work = repo
        .join(WORK_DIR)
        .join(format!("work-{}", std::process::id()));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    let outcome = compile_smoke(repo, &work);
    fs::remove_dir_all(&work)?;
    outcome
}

fn compile_smoke(repo: &Path, work: &Path) -> Outcome {
    fs::write(work.join("smoke.c"), SMOKE_SOURCE)?;
    let compiled = run_text(
        Command::new(repo.join(CROSS_GCC))
            .args(["-O0", "-o", "smoke.elf", "smoke.c"])
            .current_dir(work),
    )?;
    if compiled.status != 0 {
        let error = last_line(&compiled.stderr, 90);
        let detail = if error.is_empty() {
            format!("rc={}", compiled.status)
        } else {
            error
        };
        return Ok((Verdict::Fail, detail));
    }
    let described = run_text(Command::new("file").arg("smoke.elf").current_dir(work))?.stdout;
    let text = described
        .split_once(':')
        .map_or(described.as_str(), |(_, text)| text);
    Ok((
        Verdict::pass_if(described.contains("LoongArch")),
        text.trim().chars().take(FILE_TEXT_LIMIT).collect(),
    ))
}

fn last_line(text: &str, limit: usize) -> String {
    text.trim()
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or_default()
        .chars()
        .take(limit)
        .collect()
}
