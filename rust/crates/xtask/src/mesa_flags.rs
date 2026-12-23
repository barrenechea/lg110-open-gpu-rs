use std::error::Error;
use std::fs;
use std::process::Command;

use serde_json::Value;

use crate::parity::{DRV_DIR, MESA_BUILD};
use crate::{Paths, capture_stdout};

pub(crate) const DRIVER_C: &str = "lg1xx_compiler.c";
pub(crate) const DRIVER_CXX: &str = "lg1xx_aco_lg1xx_aco_ir.cpp";

/// Returns the path of a C unit's object in the driver build, relative to the Mesa build tree.
pub(crate) fn driver_object(unit: &str) -> String {
    source_object(&format!("{unit}.c"))
}

fn source_object(source: &str) -> String {
    format!("{DRV_DIR}/liblg1xx.a.p/{source}.o")
}

pub(crate) fn split_command(entry: &Value) -> Result<Vec<String>, Box<dyn Error>> {
    let mut python = Command::new("python3");
    python.args([
        "-I",
        "-c",
        "import json,shlex,sys
print(json.dumps(shlex.split(sys.argv[1])))",
        entry["command"]
            .as_str()
            .ok_or_else(|| format!("missing command for {}", entry["output"]))?,
    ]);
    Ok(serde_json::from_slice(&capture_stdout(python)?)?)
}

/// Reads the compile commands of the Mesa build.
pub(crate) fn compile_commands(paths: &Paths) -> Result<Vec<Value>, Box<dyn Error>> {
    let db = paths.repo.join(MESA_BUILD).join("compile_commands.json");
    let bytes = fs::read(&db).map_err(|e| format!("{}: {e}. Run setup.sh", db.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", db.display()).into())
}

/// Returns the flags Mesa compiles a driver source with, relative to the Mesa build tree.
pub(crate) fn driver_command(paths: &Paths, source: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let output = source_object(source);
    let entries = compile_commands(paths)?;
    let entry = entries
        .iter()
        .find(|entry| entry["output"] == output)
        .ok_or_else(|| format!("no command for {output} in {MESA_BUILD}. Run setup.sh"))?;
    let args = split_command(entry)?;
    let flags: Vec<String> = args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "-MD")
        .cloned()
        .collect();
    if flags.len() + 1 == args.len() {
        return Err(format!("no -MD in the command for {output}").into());
    }
    Ok(flags)
}

/// Returns the language standard, defines and include paths of a driver source.
pub(crate) fn driver_flags(paths: &Paths, source: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let mut flags = driver_command(paths, source)?;
    flags.retain(|flag| {
        ["-std=", "-D", "-I"]
            .iter()
            .any(|kind| flag.starts_with(kind))
    });
    Ok(flags)
}
