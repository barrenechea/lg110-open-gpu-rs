mod cases;
mod contents_cases;
mod dev_env_cases;
mod firmware_cases;
mod fixture;
mod libdrm_cases;
mod tree_cases;

use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::Paths;
use crate::verify_core::toolchain::FILE_TEXT_LIMIT;
use crate::verify_core::{self, Record, Verdict};
use cases::{Case, Change, Expected};
use fixture::{EM_LOONGARCH, Fixture, executable_header};

const WORK_DIR: &str = "target/verify-core-difftest";
const SCRIPT: &str = "truth/rules/verify-core.py";
const HELPERS: &str = "truth/rules/gate_hashes.py";
const SUMMARY_START: &str = "print('\\n' + '='*68)\n";
const PARSER_ERRORS: [&str; 3] = [
    "While reading from ",
    "Source contains parsing errors",
    "File contains no section headers",
];
const DEFAULT_VERDICTS: [(&str, Expected); 3] = [
    ("G2", Expected::Skips),
    ("G5", Expected::Skips),
    ("G8", Expected::Raises),
];
const FIXED_RECORDS: [(&str, Verdict, &str); 3] = [
    ("X1-skipped", Verdict::Skip, "a fixed skip"),
    ("X2-warned", Verdict::Warn, "a fixed warning"),
    ("X3-blocked", Verdict::Blocked, "a fixed block"),
];

/// Compares `cargo xtask verify-core` with the Python gate script.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    check_git_environment()?;
    let work = paths
        .workspace
        .join(WORK_DIR)
        .join(format!("work-{}", std::process::id()));
    let count = run_in(paths, &work)
        .map_err(|err| format!("{err}. The work dir is kept at {}", work.display()))?;
    drop(fs::remove_dir_all(&work));
    check_command_line(&verify_core::gates(&paths.repo))?;
    eprintln!("verify-core-difftest: {count} cases and the command line match");
    Ok(())
}

/// Fails when a variable could point git at another repository or configuration.
fn check_git_environment() -> Result<(), Box<dyn Error>> {
    let names =
        verify_core::git_output(Command::new("git").args(["rev-parse", "--local-env-vars"]))?;
    match std::str::from_utf8(&names)?
        .lines()
        .find(|name| std::env::var_os(name).is_some())
    {
        Some(name) => Err(format!("{name} is set, and the comparison runs git").into()),
        None => Ok(()),
    }
}

fn run_in(paths: &Paths, work: &Path) -> Result<usize, Box<dyn Error>> {
    let source = fs::read_to_string(paths.repo.join(SCRIPT))?;
    let summary = source
        .find(SUMMARY_START)
        .ok_or("the script has no summary")?;
    let (gates, summary) = source.split_at(summary);
    let original = Fixture::load(paths)?;
    let with_libdrm = original.with_libdrm()?;
    let cases = cases::all(&original);
    let root = work.join("repo");
    check_smoke_description(work)?;
    for case in &cases {
        let fixed_records = if case.has_fixed_records {
            fixed_record_calls()
        } else {
            String::new()
        };
        let base = if case.has_libdrm {
            &with_libdrm
        } else {
            &original
        };
        prepare(case, base, &root)
            .and_then(|()| {
                fs::copy(paths.repo.join(HELPERS), root.join(HELPERS))?;
                fs::write(root.join(SCRIPT), [gates, &fixed_records, summary].concat())?;
                compare(case, &root)
            })
            .map_err(|err| format!("{} {:?}: {err}", case.name, case.required))?;
    }
    Ok(cases.len())
}

/// Fails when `file` describes the ELF of the fixture in too few characters to show the cut of D3.
fn check_smoke_description(work: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(work)?;
    let elf = work.join("smoke.elf");
    fs::write(&elf, executable_header(EM_LOONGARCH))?;
    let output = Command::new("file").arg("-b").arg(&elf).output()?;
    let description = std::str::from_utf8(&output.stdout)?.trim();
    if description.chars().count() > FILE_TEXT_LIMIT {
        Ok(())
    } else {
        Err(format!("`file` says too little of a LoongArch ELF: {description:?}").into())
    }
}

/// Writes the fixture of a case, runs its step and fails when its edit changes nothing.
fn prepare(case: &Case, base: &Fixture, root: &Path) -> Result<(), Box<dyn Error>> {
    if root.exists() {
        fs::remove_dir_all(root)?;
    }
    let mut fixture = base.clone();
    if let Change::Edit(edit) = case.change {
        edit(&mut fixture)?;
        if fixture == *base {
            return Err("the edit changes nothing".into());
        }
    }
    fixture.write(root)?;
    match case.change {
        Change::Step(_)
            if case
                .expected
                .iter()
                .all(|(_, expected)| *expected == Expected::Passes) =>
        {
            Err("nothing shows that the step changes anything".into())
        }
        Change::Step(step) => step(root),
        Change::None | Change::Edit(_) => Ok(()),
    }
}

fn fixed_record_calls() -> String {
    FIXED_RECORDS
        .map(|(id, verdict, detail)| format!("rec('{id}', '{verdict}', '{detail}')\n"))
        .concat()
}

/// Runs both versions on a fixture and compares what they print and return.
fn compare(case: &Case, root: &Path) -> Result<(), Box<dyn Error>> {
    let python = Command::new("python3")
        .arg(root.join(SCRIPT))
        .args(case.required)
        .current_dir(root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()?;
    let mut records = verify_core::gates(root);
    let gate_count = records.len();
    if fs::read_dir(root.join(verify_core::WORK_DIR))?
        .next()
        .is_some()
    {
        return Err("gate D3 or G8 leaves its work folder".into());
    }
    if let Some((gate, _)) = case
        .expected
        .iter()
        .find(|(gate, _)| !records.iter().any(|record| gate_name(record.id) == *gate))
    {
        return Err(format!("the port has no gate {gate}").into());
    }
    if case.has_fixed_records {
        records.extend(FIXED_RECORDS.map(|(id, verdict, detail)| Record {
            id,
            outcome: Ok((verdict, detail.to_owned())),
        }));
    }
    let required: Vec<String> = case.required.iter().map(|&id| id.to_owned()).collect();
    let mut printed = Vec::new();
    let result = verify_core::report(&records, &required, &mut printed);

    let python_text = std::str::from_utf8(&python.stdout)?;
    let mut python_lines = python_text.split('\n').peekable();
    let printed = std::str::from_utf8(&printed)?;
    let mut rust_lines = printed.split('\n');
    for (index, record) in records.iter().enumerate().take(gate_count) {
        let next_id = records.get(index + 1).map(|record| record.id);
        let mut python_line = python_lines
            .next()
            .ok_or("Python prints too few lines")?
            .to_owned();
        while let Some(line) =
            python_lines.next_if(|line| !line.is_empty() && !is_record_of(line, next_id))
        {
            python_line = format!("{python_line}\n{line}");
        }
        let rust_line = rust_lines.next().ok_or("Rust prints too few lines")?;
        let raised = check_expected(case, record.id, &python_line)?;
        if raised != record.outcome.is_err() {
            return Err(format!(
                "only one side raises:\n  Python: {python_line}\n  Rust:   {rust_line}"
            )
            .into());
        }
        if !raised && python_line != rust_line {
            return Err(difference(&python_line, rust_line));
        }
        if raised && !rust_line.starts_with(&format!("FAIL   {:27} ", record.id)) {
            return Err(difference(&python_line, rust_line));
        }
    }
    let python_rest: Vec<&str> = python_lines.collect();
    let rust_rest: Vec<&str> = rust_lines.collect();
    if python_rest != rust_rest {
        return Err(difference(&python_rest.join("\n"), &rust_rest.join("\n")));
    }
    check_exit(&python, result)
}

/// Tells whether a line starts the record of a gate.
fn is_record_of(line: &str, id: Option<&str>) -> bool {
    id.is_some() && line.split_whitespace().nth(1) == id
}

fn difference(python: &str, rust: &str) -> Box<dyn Error> {
    format!("the output differs:\n  Python: {python}\n  Rust:   {rust}").into()
}

/// Checks the Python verdict of a gate and returns whether the gate raised.
fn check_expected(case: &Case, id: &str, line: &str) -> Result<bool, Box<dyn Error>> {
    let (verdict, rest) = line.split_once(' ').ok_or("a line has no verdict")?;
    let detail = rest
        .trim_start()
        .strip_prefix(id)
        .ok_or_else(|| format!("{line:?} is not the line of {id}"))?
        .trim_start();
    let raised = verdict == "FAIL" && is_exception(detail);
    if line.contains('\n') && !is_parser_error(detail) {
        return Err(format!("the record of {id} has more than one line: {line:?}").into());
    }
    let gate = gate_name(id);
    let expected = case
        .expected
        .iter()
        .chain(&DEFAULT_VERDICTS)
        .find(|(name, _)| *name == gate)
        .map_or(Expected::Passes, |(_, expected)| *expected);
    let actual = match verdict {
        "PASS" => Expected::Passes,
        "SKIP" => Expected::Skips,
        "WARN" => Expected::Warns,
        _ if raised => Expected::Raises,
        _ => Expected::Fails,
    };
    if actual == expected {
        Ok(raised)
    } else {
        Err(format!("the case expects that {gate} {expected:?}, Python prints {line:?}").into())
    }
}

fn gate_name(id: &str) -> &str {
    id.split('-').next().unwrap_or(id)
}

fn is_exception(detail: &str) -> bool {
    is_parser_error(detail)
        || detail
            .split_once('(')
            .is_some_and(|(name, _)| name == "error" || name.ends_with("Error"))
}

/// Tells whether a text is the `repr` of a `configparser` error, which is its bare message.
fn is_parser_error(detail: &str) -> bool {
    PARSER_ERRORS.iter().any(|start| detail.starts_with(start))
}

fn check_exit(python: &Output, rust: Result<(), Box<dyn Error>>) -> Result<(), Box<dyn Error>> {
    let python_message = std::str::from_utf8(&python.stderr)?.trim_end();
    let rust_message = rust.err().map(|err| err.to_string());
    let expected = match python.status.code() {
        Some(0) => None,
        Some(1) if python_message.is_empty() => Some("HAS-FAIL"),
        Some(1) => Some(python_message),
        _ => return Err(format!("Python ends with {}: {python_message}", python.status).into()),
    };
    if rust_message.as_deref() == expected {
        Ok(())
    } else {
        Err(format!("Python ends with {expected:?}, Rust with {rust_message:?}").into())
    }
}

/// Checks that the arguments, the output and the exit code pass through the command.
fn check_command_line(records: &[Record]) -> Result<(), Box<dyn Error>> {
    let required = ["Z8", "Z9"];
    let mut stdout = Vec::new();
    let Err(message) = verify_core::report(records, &required.map(str::to_owned), &mut stdout)
    else {
        return Err("an unknown gate counts as passing".into());
    };
    let output = Command::new(std::env::current_exe()?)
        .arg("verify-core")
        .args(required)
        .output()?;
    let stderr = std::str::from_utf8(&output.stderr)?;
    if output.status.code() == Some(1)
        && output.stdout == stdout
        && stderr == format!("xtask: {message}\n")
        && stderr.contains("['Z8', 'Z9']")
    {
        Ok(())
    } else {
        Err(format!(
            "`verify-core Z8 Z9` ends with {} and prints:\n{}{stderr}",
            output.status,
            String::from_utf8_lossy(&output.stdout)
        )
        .into())
    }
}
