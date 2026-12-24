use std::error::Error;

use super::cases::Expected::{Fails, Passes, Raises};
use super::cases::{ALL_PASS, Case, Verdicts, case};
use super::fixture::{Entry, Fixture, Tree, fake_gcc, shell_script};
use super::gate_name;
use crate::parity::MESA_BUILD;
use crate::verify_core::contents::{CONFIGURED_FILES, VENDOR_KERNEL};
use crate::verify_core::firmware::FIRMWARE;
use crate::verify_core::sources::{
    DRIVER, INTEGRATION_PATCH, KERNEL, KERNEL_MAIN, MESON_OPTIONS, VULKAN, WINSYS,
};
use crate::verify_core::toolchain::{CROSS_GCC, INCLUDE_FOLDERS, SYSROOT, TBLGEN};
use crate::verify_core::{Verdict, dev_env, git};

const EM_X86_64: u16 = 62;

/// Lists the cases for the source, tool and Mesa build files.
pub(super) fn all(original: &Fixture) -> Vec<Case> {
    let mut cases = vec![real_tree(original)];
    cases.extend(file_counts());
    cases.extend(source_files());
    cases.extend(vulkan_values());
    cases.extend(meson_options());
    cases.extend(tblgen());
    cases.extend(sysroot());
    cases.extend(cross_gcc());
    cases
}

fn real_tree(original: &Fixture) -> Case {
    let include = format!("{SYSROOT}/{}", INCLUDE_FOLDERS[0]);
    let build_file = format!("{MESA_BUILD}/{}", CONFIGURED_FILES[0]);
    let mut expected: Vec<_> = [
        ("C3", MESON_OPTIONS, Raises),
        ("D1", TBLGEN, Raises),
        ("D2", &include, Fails),
        ("D3", CROSS_GCC, Raises),
        ("G3", &build_file, Fails),
        ("G7", VENDOR_KERNEL, Fails),
    ]
    .into_iter()
    .filter(|(_, file, _)| !original.repo.join(file).exists())
    .map(|(gate, _, expected)| (gate, expected))
    .collect();
    let firmware = original.repo.join(FIRMWARE);
    if git(&firmware, &["ls-files"]).is_err() {
        expected.push(("G1", Raises));
    }
    for record in dev_env::gates(&original.repo) {
        let verdict = match record.outcome {
            Ok((Verdict::Pass, _)) => Passes,
            Ok(_) => Fails,
            Err(_) => Raises,
        };
        expected.push((gate_name(record.id), verdict));
    }
    Case {
        expected,
        ..case("real tree", ALL_PASS, |fixture| {
            fixture.tree = Tree::Real;
            Ok(())
        })
    }
}

fn file_counts() -> Vec<Case> {
    const C1: Verdicts = &[("C1", Fails)];
    const C2: Verdicts = &[("C2", Fails)];
    vec![
        case("driver: one file short", C1, |fixture| {
            fixture.remove(&format!("{DRIVER}/1"))
        }),
        case("winsys: one file short", C1, |fixture| {
            fixture.remove(&format!("{WINSYS}/1"))
        }),
        case("Vulkan: one file short", C1, |fixture| {
            fixture.remove(&format!("{VULKAN}/1"))
        }),
        case("kernel: one file short", C2, |fixture| {
            fixture.remove(&format!("{KERNEL}/1"))
        }),
        case("driver: folder missing", C1, |fixture| {
            fixture.remove_folder(DRIVER)
        }),
        case("winsys: folder missing", C1, |fixture| {
            fixture.remove_folder(WINSYS)
        }),
        case("Vulkan: folder missing", C1, |fixture| {
            fixture.remove_folder(VULKAN)
        }),
        case("kernel: folder missing", C2, |fixture| {
            fixture.remove_folder(KERNEL)
        }),
        case(
            "driver: link to a folder for a file",
            &[("C1", Fails), ("G9", Fails)],
            |fixture| fixture.set(&format!("{DRIVER}/1"), Entry::Link("inner".to_owned())),
        ),
        case(
            "driver: broken link for a file",
            &[("G9", Raises)],
            |fixture| fixture.set(&format!("{DRIVER}/1"), Entry::Link("nothing".to_owned())),
        ),
        case("driver: link to a file for a file", ALL_PASS, |fixture| {
            fixture.set(&format!("{DRIVER}/1"), Entry::Link("2".to_owned()))
        }),
        case(
            "driver: the folder is a link",
            &[("G9", Fails)],
            |fixture| {
                fixture.entries(|entries| {
                    let moved: Vec<_> = entries
                        .extract_if(.., |name, _| name.starts_with(&format!("{DRIVER}/")))
                        .collect();
                    for (name, entry) in moved {
                        entries.insert(name.replacen(DRIVER, &format!("{DRIVER}-moved"), 1), entry);
                    }
                    entries.insert(DRIVER.to_owned(), Entry::Link("lg1xx-moved".to_owned()));
                })
            },
        ),
    ]
}

fn source_files() -> Vec<Case> {
    const C1: Verdicts = &[("C1", Fails)];
    vec![
        case("patch: missing", C1, |fixture| {
            fixture.remove(INTEGRATION_PATCH)
        }),
        case("patch: changed", C1, |fixture| {
            fixture.set(INTEGRATION_PATCH, Entry::File(b"other".to_vec()))
        }),
        case("patch: a folder", &[("C1", Raises)], |fixture| {
            fixture.set(INTEGRATION_PATCH, Entry::Folder)
        }),
        case("kernel: main file renamed", &[("C2", Fails)], |fixture| {
            fixture.remove(&format!("{KERNEL}/{KERNEL_MAIN}"))?;
            fixture.set(&format!("{KERNEL}/other.c"), Entry::File(Vec::new()))
        }),
    ]
}

fn vulkan_values() -> Vec<Case> {
    const C3: Verdicts = &[("C3", Fails)];
    vec![
        case("Vulkan drivers: one", C3, |fixture| {
            set_options(
                fixture,
                r#"[{"name": "vulkan-drivers", "value": ["intel"]}]"#,
            )
        }),
        case("Vulkan drivers: two", C3, |fixture| {
            set_options(
                fixture,
                r#"[{"name": "vulkan-drivers", "value": ["intel", "amd"]}]"#,
            )
        }),
        case("Vulkan drivers: a text", C3, |fixture| {
            set_options(fixture, r#"[{"name": "vulkan-drivers", "value": "intel"}]"#)
        }),
        case("Vulkan drivers: an empty text", C3, |fixture| {
            set_options(fixture, r#"[{"name": "vulkan-drivers", "value": ""}]"#)
        }),
        case("Vulkan drivers: a text like an empty list", C3, |fixture| {
            set_options(fixture, r#"[{"name": "vulkan-drivers", "value": "[]"}]"#)
        }),
        case("Vulkan drivers: no such option", C3, |fixture| {
            set_options(fixture, r#"[{"name": "a", "value": []}]"#)
        }),
        case("Vulkan drivers: twice", ALL_PASS, |fixture| {
            set_options(
                fixture,
                r#"[{"name": "vulkan-drivers", "value": []}, {"name": "vulkan-drivers", "value": ["intel"]}]"#,
            )
        }),
    ]
}

fn meson_options() -> Vec<Case> {
    const RAISES: Verdicts = &[("C3", Raises)];
    vec![
        case("options: no name before the drivers", RAISES, |fixture| {
            set_options(
                fixture,
                r#"[{"value": 1}, {"name": "vulkan-drivers", "value": []}]"#,
            )
        }),
        case("options: no name after the drivers", ALL_PASS, |fixture| {
            set_options(
                fixture,
                r#"[{"name": "vulkan-drivers", "value": []}, {"value": 1}]"#,
            )
        }),
        case("options: drivers without a value", RAISES, |fixture| {
            set_options(fixture, r#"[{"name": "vulkan-drivers"}]"#)
        }),
        case("options: not JSON", RAISES, |fixture| {
            set_options(fixture, "[")
        }),
        case("options: not UTF-8", RAISES, |fixture| {
            set_options(
                fixture,
                b"[{\"name\": \"\xff\"}, {\"name\": \"vulkan-drivers\", \"value\": []}]",
            )
        }),
        case("options: missing", RAISES, |fixture| {
            fixture.remove(MESON_OPTIONS)
        }),
    ]
}

fn tblgen() -> Vec<Case> {
    const FAILS: Verdicts = &[("D1", Fails)];
    const RAISES: Verdicts = &[("D1", Raises)];
    vec![
        case("tblgen: exits with 1", ALL_PASS, |fixture| {
            set_script(fixture, TBLGEN, "echo 8.0.1\nexit 1\n")
        }),
        case("tblgen: version on stderr", FAILS, |fixture| {
            set_script(fixture, TBLGEN, "echo text\necho 8.0.1 >&2\n")
        }),
        case("tblgen: other version", FAILS, |fixture| {
            set_script(fixture, TBLGEN, "echo version 8.0.0\n")
        }),
        case("tblgen: no output", FAILS, |fixture| {
            set_script(fixture, TBLGEN, "")
        }),
        case("tblgen: blank lines at the end", ALL_PASS, |fixture| {
            set_script(fixture, TBLGEN, "printf '8.0.1\\nlast \\n \\n\\n'\n")
        }),
        case("tblgen: lone CR", ALL_PASS, |fixture| {
            set_script(fixture, TBLGEN, "printf '8.0.1\\rlast\\n'\n")
        }),
        case("tblgen: last line of 61 characters", ALL_PASS, |fixture| {
            let line = format!("{}é{}x", "a".repeat(9), "b".repeat(50));
            set_script(fixture, TBLGEN, &format!("echo 8.0.1\necho {line}\n"))
        }),
        case("tblgen: missing", RAISES, |fixture| fixture.remove(TBLGEN)),
        case("tblgen: not executable", RAISES, |fixture| {
            fixture.set(TBLGEN, Entry::File(b"#!/bin/sh\necho 8.0.1\n".to_vec()))
        }),
        case("tblgen: stdout not UTF-8", RAISES, |fixture| {
            set_script(fixture, TBLGEN, "printf '8.0.1\\377'\n")
        }),
        case("tblgen: stderr not UTF-8", RAISES, |fixture| {
            set_script(fixture, TBLGEN, "echo 8.0.1\nprintf '\\377' >&2\n")
        }),
    ]
}

fn sysroot() -> Vec<Case> {
    vec![
        case("sysroot: first folder only", ALL_PASS, |fixture| {
            fixture.remove(&format!("{SYSROOT}/{}", INCLUDE_FOLDERS[1]))
        }),
        case("sysroot: no folder", &[("D2", Fails)], |fixture| {
            fixture.remove_folder(SYSROOT)
        }),
        case(
            "sysroot: a file for the folder",
            &[("D2", Fails)],
            |fixture| {
                fixture.remove_folder(SYSROOT)?;
                fixture.set(
                    &format!("{SYSROOT}/{}", INCLUDE_FOLDERS[0]),
                    Entry::File(Vec::new()),
                )
            },
        ),
    ]
}

fn cross_gcc() -> Vec<Case> {
    const FAILS: Verdicts = &[("D3", Fails)];
    const RAISES: Verdicts = &[("D3", Raises)];
    vec![
        case("gcc: writes an x86-64 ELF", FAILS, |fixture| {
            fixture.set(CROSS_GCC, fake_gcc(EM_X86_64)?)
        }),
        case("gcc: two lines on stderr", FAILS, |fixture| {
            set_script(
                fixture,
                CROSS_GCC,
                "echo out\nprintf 'first\\nlast\\n' >&2\nexit 1\n",
            )
        }),
        case("gcc: line of 91 characters on stderr", FAILS, |fixture| {
            let line = "a".repeat(90) + "b";
            set_script(fixture, CROSS_GCC, &format!("echo {line} >&2\nexit 1\n"))
        }),
        case("gcc: exits with 1 and an empty line", FAILS, |fixture| {
            set_script(fixture, CROSS_GCC, "echo >&2\nexit 1\n")
        }),
        case("gcc: killed by a signal", FAILS, |fixture| {
            set_script(fixture, CROSS_GCC, "kill -9 $$\n")
        }),
        case("gcc: missing", RAISES, |fixture| fixture.remove(CROSS_GCC)),
        case("gcc: stderr not UTF-8", RAISES, |fixture| {
            set_script(fixture, CROSS_GCC, "printf '\\377' >&2\nexit 1\n")
        }),
    ]
}

fn set_options(fixture: &mut Fixture, options: impl AsRef<[u8]>) -> Result<(), Box<dyn Error>> {
    fixture.set(MESON_OPTIONS, Entry::File(options.as_ref().to_vec()))
}

fn set_script(fixture: &mut Fixture, name: &str, code: &str) -> Result<(), Box<dyn Error>> {
    fixture.set(name, shell_script(code))
}
