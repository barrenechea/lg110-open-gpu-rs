pub(crate) mod isa;

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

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
    isa::gates(repo)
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
    let missing: Vec<String> = missing.iter().map(|id| format!("'{id}'")).collect();
    Err(format!("required gates not passing: [{}]", missing.join(", ")).into())
}

fn ids_with(records: &[Record], verdict: Verdict) -> Vec<&'static str> {
    records
        .iter()
        .filter(|record| record.verdict() == verdict)
        .map(|record| record.id)
        .collect()
}
