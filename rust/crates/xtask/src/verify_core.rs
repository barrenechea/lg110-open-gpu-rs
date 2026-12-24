pub(crate) mod contents;
pub(crate) mod dev_env;
pub(crate) mod firmware;
mod git_objects;
pub(crate) mod isa;
pub(crate) mod libdrm;
pub(crate) mod sources;
pub(crate) mod toolchain;

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::Utf8Error;

use crate::Paths;

pub(crate) const WORK_DIR: &str = "rust/target/verify-core";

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

/// Runs the gates on a repository.
pub(crate) fn gates(repo: &Path) -> Vec<Record> {
    let mut records = isa::gates(repo);
    records.extend(sources::gates(repo));
    records.extend(toolchain::gates(repo));
    records.extend(firmware::gates(repo));
    records.extend(contents::gates(repo));
    records.extend(libdrm::gates(repo));
    records.extend(dev_env::gates(repo));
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

pub(crate) fn git(folder: &Path, arguments: &[&str]) -> Result<Vec<u8>, Box<dyn Error>> {
    git_output(Command::new("git").args(arguments).current_dir(folder))
}

/// Runs a git command and gives what it prints, or the first line of its error.
pub(crate) fn git_output(command: &mut Command) -> Result<Vec<u8>, Box<dyn Error>> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let message = String::from_utf8_lossy(&output.stderr);
    let line = message.lines().next().unwrap_or_default();
    Err(format!("{command:?}: {line}").into())
}

/// Runs a check in an empty work folder and removes the folder.
fn in_work_folder(repo: &Path, check: impl FnOnce(&Path) -> Outcome) -> Outcome {
    let work = repo
        .join(WORK_DIR)
        .join(format!("work-{}", std::process::id()));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    let outcome = check(&work);
    fs::remove_dir_all(&work)?;
    outcome
}

/// Splits a list that git prints with `-z`.
fn split_git_list(list: &[u8]) -> Result<Vec<&str>, Utf8Error> {
    let list = std::str::from_utf8(list)?;
    Ok(list.split('\0').filter(|text| !text.is_empty()).collect())
}

/// Ends every line with LF as Python's text mode does.
fn text_mode(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Splits a text file as Python's `splitlines` does.
fn python_lines(text: &str) -> Vec<String> {
    let text = text_mode(text);
    let mut lines: Vec<String> = text
        .split(|character| {
            matches!(
                character,
                '\n' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
            )
        })
        .map(str::to_owned)
        .collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// Tells whether Python's `strip` and `split` take a character as whitespace.
fn is_python_space(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\u{1c}'..='\u{1f}')
}

/// Lists the files below a folder as a walk with Python's `os.walk` does.
pub(crate) fn walk_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files.extend(walk_files(&path)),
            Ok(kind) if kind.is_symlink() && path.is_dir() => {}
            _ => files.push(path),
        }
    }
    files
}

const fn python_bool(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}

fn python_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| format!("'{item}'")).collect();
    format!("[{}]", items.join(", "))
}

fn python_dict(entries: &[(&str, Vec<String>)]) -> String {
    let entries: Vec<String> = entries
        .iter()
        .map(|(key, items)| {
            let items = python_list(items.iter().map(String::as_str));
            format!("'{key}': {items}")
        })
        .collect();
    format!("{{{}}}", entries.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_as_in_python() {
        assert_eq!(
            python_lines(
                "a\nb\r\nc\rd\u{b}e\u{c}f\u{1c}g\u{1d}h\u{1e}i\u{85}j\u{2028}k\u{2029}l\u{1f}m\n\n"
            ),
            [
                "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l\u{1f}m", ""
            ]
        );
        assert_eq!(python_lines(""), Vec::<String>::new());
    }
}
