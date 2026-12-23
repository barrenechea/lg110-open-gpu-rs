use std::error::Error;

use super::cases::Expected::{Fails, Passes, Raises, Warns};
use super::cases::{ALL_PASS, Case, Verdicts, case};
use super::fixture::{Entry, Fixture};
use crate::parity::MESA_BUILD;
use crate::verify_core::contents::{
    COMPILE_COMMANDS, CONFIGURED_FILES, DDX, DECOMPILED, MIN_DECOMPILED_FILES, OPT_PATCHES,
    TOOL_NAMES, TOOLS, VENDOR_KERNEL,
};

/// Lists the cases for gates G2 to G7.
pub(super) fn all() -> Vec<Case> {
    let mut cases = tools();
    cases.extend(mesa_build());
    cases.extend(compile_commands());
    cases.extend(recipes());
    cases.extend(decompiled());
    cases.extend(ddx());
    cases.extend(vendor_kernel());
    cases
}

fn tools() -> Vec<Case> {
    vec![
        case("tools: all", &[("G2", Passes)], |fixture| {
            set_empty_files(fixture, TOOLS, TOOL_NAMES)
        }),
        case("tools: two missing", &[("G2", Fails)], |fixture| {
            set_empty_files(fixture, TOOLS, TOOL_NAMES)?;
            for name in ["isa/x86bench/setup.sh", "isa/cf_gate"] {
                fixture.remove(&format!("{TOOLS}/{name}"))?;
            }
            Ok(())
        }),
    ]
}

fn mesa_build() -> Vec<Case> {
    const FAILS: Verdicts = &[("G3", Fails)];
    vec![
        case("Mesa build: no build.ninja", FAILS, |fixture| {
            fixture.remove(&format!("{MESA_BUILD}/{}", CONFIGURED_FILES[0]))
        }),
        case("Mesa build: no coredata.dat", FAILS, |fixture| {
            fixture.remove(&format!("{MESA_BUILD}/{}", CONFIGURED_FILES[1]))
        }),
        case("Mesa build: no compile commands", FAILS, |fixture| {
            fixture.remove(&format!("{MESA_BUILD}/{COMPILE_COMMANDS}"))
        }),
    ]
}

fn compile_commands() -> Vec<Case> {
    const RAISES: Verdicts = &[("G3", Raises)];
    vec![
        case(
            "compile commands: no driver file",
            &[("G3", Fails)],
            |fixture| {
                set_commands(
                    fixture,
                    r#"[{"file": "../src/gallium/winsys/lg1xx/drm/a.c"}]"#,
                )
            },
        ),
        case("compile commands: two driver files", ALL_PASS, |fixture| {
            set_commands(
                fixture,
                r#"[{"file": "drivers/lg1xx/a.c"}, {"file": "drivers/lg1xx/b.c"}]"#,
            )
        }),
        case("compile commands: not JSON", RAISES, |fixture| {
            set_commands(fixture, "[")
        }),
        case(
            "compile commands: a text for a command",
            RAISES,
            |fixture| set_commands(fixture, r#"[{"file": "drivers/lg1xx/a.c"}, "text"]"#),
        ),
        case("compile commands: a number for a file", RAISES, |fixture| {
            set_commands(fixture, r#"[{"file": "drivers/lg1xx/a.c"}, {"file": 1}]"#)
        }),
    ]
}

fn recipes() -> Vec<Case> {
    vec![
        case("recipes: no patch", &[("G4", Fails)], |fixture| {
            fixture.remove_folder(OPT_PATCHES)
        }),
        case("recipes: two patches", ALL_PASS, |fixture| {
            set_empty_files(fixture, OPT_PATCHES, ["more.patch"])
        }),
    ]
}

fn decompiled() -> Vec<Case> {
    vec![
        case("decompiled: 10000 C files", &[("G5", Fails)], |fixture| {
            set_decompiled(fixture, MIN_DECOMPILED_FILES - 1)?;
            set_empty_files(fixture, DECOMPILED, ["x.c.h"])
        }),
        case("decompiled: 10001 C files", &[("G5", Passes)], |fixture| {
            set_decompiled(fixture, MIN_DECOMPILED_FILES)
        }),
    ]
}

fn ddx() -> Vec<Case> {
    const WARNS: Verdicts = &[("G6", Warns)];
    vec![
        case("ddx: folder missing", WARNS, |fixture| {
            fixture.remove_folder(DDX)
        }),
        case("ddx: no licence file", WARNS, |fixture| {
            set_only_ddx_file(fixture, "driver.c")
        }),
        case("ddx: license.txt only", WARNS, |fixture| {
            set_only_ddx_file(fixture, "license.txt")
        }),
        case("ddx: ReadMe only", ALL_PASS, |fixture| {
            set_only_ddx_file(fixture, "ReadMe")
        }),
        case("ddx: License only", ALL_PASS, |fixture| {
            set_only_ddx_file(fixture, "License")
        }),
        case("ddx: README.md only", ALL_PASS, |fixture| {
            set_only_ddx_file(fixture, "README.md")
        }),
    ]
}

fn vendor_kernel() -> Vec<Case> {
    const FAILS: Verdicts = &[("G7", Fails)];
    vec![
        case("vendor kernel: one file short", FAILS, |fixture| {
            fixture.remove(&format!("{VENDOR_KERNEL}/1"))
        }),
        case("vendor kernel: folder missing", FAILS, |fixture| {
            fixture.remove_folder(VENDOR_KERNEL)
        }),
    ]
}

fn set_commands(fixture: &mut Fixture, commands: &str) -> Result<(), Box<dyn Error>> {
    fixture.set(
        &format!("{MESA_BUILD}/{COMPILE_COMMANDS}"),
        Entry::File(commands.into()),
    )
}

fn set_decompiled(fixture: &mut Fixture, count: usize) -> Result<(), Box<dyn Error>> {
    let names: Vec<String> = (0..count).map(|index| format!("{index}.c")).collect();
    set_empty_files(fixture, DECOMPILED, names)
}

fn set_only_ddx_file(fixture: &mut Fixture, name: &str) -> Result<(), Box<dyn Error>> {
    fixture.remove_folder(DDX)?;
    set_empty_files(fixture, DDX, [name])
}

fn set_empty_files(
    fixture: &mut Fixture,
    folder: &str,
    names: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<(), Box<dyn Error>> {
    for name in names {
        fixture.set(
            &format!("{folder}/{}", name.as_ref()),
            Entry::File(Vec::new()),
        )?;
    }
    Ok(())
}
