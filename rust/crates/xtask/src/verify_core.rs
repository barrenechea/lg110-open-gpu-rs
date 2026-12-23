pub(crate) mod isa;
pub(crate) mod sources;
pub(crate) mod toolchain;

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use crate::Paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Pass,
    Fail,
    Blocked,
    Skip,
    Warn,
}

impl Verdict {
    const fn pass_if(condition: bool) -> Self {
        if condition { Self::Pass } else { Self::Fail }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.pad(match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Blocked => "BLOCKED",
            Self::Skip => "SKIP",
            Self::Warn => "WARN",
        })
    }
}

pub(crate) type Outcome = Result<(Verdict, String), Box<dyn Error>>;

#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) id: &'static str,
    pub(crate) outcome: Outcome,
}

impl Record {
    fn verdict(&self) -> Verdict {
        self.outcome
            .as_ref()
            .map_or(Verdict::Fail, |(verdict, _)| *verdict)
    }
}

/// Prints the gates and fails as the Python script does.
pub(crate) fn run(paths: &Paths, required: &[String]) -> Result<(), Box<dyn Error>> {
    report(&gates(&paths.repo), required, &mut io::stdout().lock())
}

/// Runs the ported gates on a repository.
pub(crate) fn gates(repo: &Path) -> Vec<Record> {
    let mut records = isa::gates(repo);
    records.extend(sources::gates(repo));
    records.extend(toolchain::gates(repo));
    records
}

/// Writes the records and their summary, and fails unless the required gates pass.
pub(crate) fn report(
    records: &[Record],
    required: &[String],
    out: &mut impl Write,
) -> Result<(), Box<dyn Error>> {
    for record in records {
        let detail = match &record.outcome {
            Ok((_, detail)) => detail,
            Err(err) => &err.to_string(),
        };
        writeln!(out, "{:6} {:27} {detail}", record.verdict(), record.id)?;
    }
    writeln!(out, "\n{}", "=".repeat(68))?;
    for verdict in [
        Verdict::Fail,
        Verdict::Blocked,
        Verdict::Skip,
        Verdict::Warn,
    ] {
        let ids = ids_with(records, verdict);
        if !ids.is_empty() {
            writeln!(out, "{verdict}: {} → {}", ids.len(), ids.join(", "))?;
        }
    }
    let passed = ids_with(records, Verdict::Pass);
    writeln!(out, "PASS: {}", passed.len())?;
    let failed = !ids_with(records, Verdict::Fail).is_empty();
    let result = if failed { "HAS-FAIL" } else { "ALL-GREEN" };
    writeln!(out, "RESULT: {result}")?;

    if required.is_empty() {
        return if failed { Err(result.into()) } else { Ok(()) };
    }
    let passed: BTreeSet<&str> = passed
        .iter()
        .filter_map(|id| id.split('-').next())
        .collect();
    let missing: BTreeSet<&str> = required
        .iter()
        .map(String::as_str)
        .filter(|id| !passed.contains(id))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!("required gates not passing: {}", python_list(missing)).into())
}

fn ids_with(records: &[Record], verdict: Verdict) -> Vec<&'static str> {
    records
        .iter()
        .filter(|record| record.verdict() == verdict)
        .map(|record| record.id)
        .collect()
}

#[derive(Debug)]
struct Finished {
    status: i32,
    stdout: String,
    stderr: String,
}

/// Runs a program to its end and gives its status as Python's `subprocess.run` does, and its text.
fn run_text(command: &mut Command) -> Result<Finished, Box<dyn Error>> {
    let output = command.output()?;
    let status = output
        .status
        .code()
        .or_else(|| output.status.signal().map(|signal| -signal))
        .ok_or("the program has no exit status")?;
    Ok(Finished {
        status,
        stdout: String::from_utf8(output.stdout)?,
        stderr: String::from_utf8(output.stderr)?,
    })
}

const fn python_bool(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}

fn python_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| format!("'{item}'")).collect();
    format!("[{}]", items.join(", "))
}
