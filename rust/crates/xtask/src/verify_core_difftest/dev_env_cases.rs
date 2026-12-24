use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::cases::Expected::{Fails, Raises};
use super::cases::{ALL_PASS, Case, Changed, Verdicts, case, step_case};
use super::fixture::{
    ASSEMBLED, Entry, Fixture, NO_OBJECT, OUTPUT, SECOND_TARGET, commit, isolated_git, set_time,
    target,
};
use crate::parity::{DRV_DIR, MESA_BUILD, MESA_SRC};
use crate::verify_core::dev_env::{
    ASSEMBLED_MARKER, BASE_COMMIT, COMMAND_LINE, MESA_OPTIONS, OUTPUT_FOLDER, PLUMBING_PATCH,
    SETUP_DIGEST, SETUP_SCRIPT, TARGETS,
};
use crate::winsys_difftest::OVERLAY_DIR;

const G9_FAILS: Verdicts = &[("G9", Fails)];
const G9_RAISES: Verdicts = &[("G9", Raises)];
const G10_FAILS: Verdicts = &[("G10", Fails)];
const G10_RAISES: Verdicts = &[("G10", Raises)];
const BOTH_FAIL: Verdicts = &[("G9", Fails), ("G10", Fails)];
const G9_RAISES_G10_FAILS: Verdicts = &[("G9", Raises), ("G10", Fails)];
const VULKAN_OPTION: &str = "vulkan-drivers = \n";
const PROPERTIES: &str = "[properties]\n";
const SKIP_OPTION: &str = " --exclude=.complete |";
const SLIGHTLY_OLDER: Duration = ASSEMBLED.saturating_sub(Duration::from_nanos(500));
const _: () = assert!(ASSEMBLED.as_micros() == SLIGHTLY_OLDER.as_micros());

/// Lists the cases for gates G9 and G10.
pub(super) fn all() -> Vec<Case> {
    let mut cases = command_line();
    cases.extend(command_line_errors());
    cases.extend(options_file());
    cases.extend(build_output());
    cases.extend(targets());
    cases.extend(target_times());
    cases.extend(mesa_commit());
    cases.extend(overlay());
    cases.extend(copies());
    cases.extend(setup_script());
    cases.extend(plumbing());
    cases.extend(digest());
    cases.extend(digest_lines());
    cases.push(step_case("Mesa: every problem", BOTH_FAIL, every_problem));
    cases
}

fn command_line() -> Vec<Case> {
    vec![
        case("command line: option missing", G9_FAILS, |fixture| {
            fixture.replace(&built(COMMAND_LINE), VULKAN_OPTION, "")
        }),
        case("command line: one more option", G9_FAILS, |fixture| {
            fixture.replace(
                &built(COMMAND_LINE),
                VULKAN_OPTION,
                "vulkan-drivers = \nz = 1\n",
            )
        }),
        case("command line: other value", G9_FAILS, |fixture| {
            fixture.replace(&built(COMMAND_LINE), VULKAN_OPTION, "vulkan-drivers = a\n")
        }),
        case("command line: comments, no spaces", ALL_PASS, |fixture| {
            fixture.replace(
                &built(COMMAND_LINE),
                VULKAN_OPTION,
                "# a\n; b\n \t\nvulkan-drivers=\n",
            )
        }),
        case(
            "command line: text after the section",
            ALL_PASS,
            |fixture| fixture.replace(&built(COMMAND_LINE), "[options]", "[options] more "),
        ),
        case("command line: CRLF", ALL_PASS, |fixture| {
            fixture.edit_text(&built(COMMAND_LINE), |text| text.replace('\n', "\r\n"))
        }),
        case("command line: lone CR", ALL_PASS, |fixture| {
            fixture.edit_text(&built(COMMAND_LINE), |text| text.replace('\n', "\r"))
        }),
        case("command line: properties first", ALL_PASS, |fixture| {
            fixture.edit_text(&built(COMMAND_LINE), |text| {
                let (options, properties) = text.split_at(text.find(PROPERTIES).unwrap_or(0));
                format!("{properties}{options}")
            })
        }),
        case("command line: name with a colon", BOTH_FAIL, |fixture| {
            add_option(fixture, "B:c = d", "-DB:c=d")
        }),
        case("command line: marks in a value", G10_FAILS, |fixture| {
            add_option(fixture, "Up = a=b:c%d # e", "-DUp=a=b:c%d # e")
        }),
        case("command line: U+001F after a value", BOTH_FAIL, |fixture| {
            add_option(fixture, "z = a\u{1f}", "-Dz=a\u{1f}")
        }),
        case("command line: U+000C in a value", BOTH_FAIL, |fixture| {
            add_option(fixture, "z = a\u{c}b", "-Dz=a\u{c}b")
        }),
    ]
}

fn command_line_errors() -> Vec<Case> {
    vec![
        case("command line: missing", G9_RAISES, |fixture| {
            fixture.remove(&built(COMMAND_LINE))
        }),
        case("command line: no options", G9_RAISES, |fixture| {
            fixture.replace(&built(COMMAND_LINE), "[options]", "[other]")
        }),
        case(
            "command line: spaces in the section",
            G9_RAISES,
            |fixture| fixture.replace(&built(COMMAND_LINE), "[options]", "[ options ]"),
        ),
        case("command line: option twice", G9_RAISES, |fixture| {
            fixture.append(&built(COMMAND_LINE), "a = 1\na = 1\n")
        }),
        case("command line: section twice", G9_RAISES, |fixture| {
            fixture.append(&built(COMMAND_LINE), PROPERTIES)
        }),
        case("command line: no delimiter", G9_RAISES, |fixture| {
            fixture.append(&built(COMMAND_LINE), "abc\n")
        }),
        case("command line: empty name", G9_RAISES, |fixture| {
            fixture.replace(
                &built(COMMAND_LINE),
                VULKAN_OPTION,
                "vulkan-drivers = \n= a\n",
            )
        }),
        case("command line: empty section name", G9_RAISES, |fixture| {
            fixture.append(&built(COMMAND_LINE), "[]\n")
        }),
        case(
            "command line: text before a section",
            G9_RAISES,
            |fixture| fixture.replace(&built(COMMAND_LINE), "[options]", "a = 1\n[options]"),
        ),
        case("command line: not UTF-8", G9_RAISES, |fixture| {
            fixture.append(&built(COMMAND_LINE), b"# \xff\n")
        }),
    ]
}

fn options_file() -> Vec<Case> {
    vec![
        case("options file: CRLF", G10_FAILS, |fixture| {
            fixture.edit_text(MESA_OPTIONS, |text| text.replace('\n', "\r\n"))
        }),
        case("options file: blank line", BOTH_FAIL, |fixture| {
            fixture.append(MESA_OPTIONS, "\n")
        }),
        case("options file: line twice", BOTH_FAIL, |fixture| {
            fixture.append(MESA_OPTIONS, "-Dvulkan-drivers=\n")
        }),
        case("options file: missing", G9_RAISES_G10_FAILS, |fixture| {
            fixture.remove(MESA_OPTIONS)
        }),
        case("options file: not UTF-8", G9_RAISES_G10_FAILS, |fixture| {
            fixture.append(MESA_OPTIONS, b"\xff\n")
        }),
    ]
}

fn build_output() -> Vec<Case> {
    vec![
        case("build output: missing", G9_FAILS, |fixture| {
            fixture.remove(&output(OUTPUT))?;
            fixture.set(&built(OUTPUT_FOLDER), Entry::Folder)?;
            set_targets(fixture, &[target(true, &[SECOND_TARGET])])
        }),
        case("build output: other names", G9_FAILS, |fixture| {
            fixture.remove(&output(OUTPUT))?;
            set_targets(fixture, &[target(true, &[SECOND_TARGET])])?;
            fixture.set(&output("libgallium-x.so.1"), Entry::File(Vec::new()))?;
            fixture.set(&output("other.so"), Entry::File(Vec::new()))
        }),
        step_case("build output: several", G9_FAILS, several_outputs),
        case("build output: folder missing", G9_FAILS, |fixture| {
            fixture.remove_folder(&built(OUTPUT_FOLDER))
        }),
    ]
}

/// Makes several build outputs of which the folder lists neither the smallest nor the largest name first.
fn several_outputs(root: &Path) -> Changed {
    fs::remove_file(root.join(built(SECOND_TARGET)))?;
    let folder = root.join(built(OUTPUT_FOLDER));
    for name in [
        "q", "m", "a", "k", "z", "b", "y", "n", "g", "t", "c", "w", "d", "u", "e",
    ] {
        fs::write(folder.join(format!("libgallium-{name}.so")), "")?;
    }
    loop {
        let names = fs::read_dir(&folder)?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        let first = names
            .first()
            .ok_or("the folder lists only smallest and largest names first")?;
        if names.iter().min() != Some(first) && names.iter().max() != Some(first) {
            return Ok(());
        }
        fs::remove_file(folder.join(first))?;
    }
}

fn targets() -> Vec<Case> {
    vec![
        case("targets: file missing", G9_FAILS, |fixture| {
            fixture.remove(&built(SECOND_TARGET))
        }),
        case("targets: broken link", G9_FAILS, |fixture| {
            fixture.set(&built(SECOND_TARGET), Entry::Link("nothing".to_owned()))
        }),
        case("targets: five files missing", G9_FAILS, |fixture| {
            set_targets(
                fixture,
                &[
                    target(true, &["e"]),
                    target(true, &["d", "../a"]),
                    target(true, &["c"]),
                    target(true, &["b"]),
                    target(true, &["b"]),
                ],
            )
        }),
        case("targets: no default given", G9_RAISES, |fixture| {
            set_targets(fixture, &[r#"{"filename": []}"#.to_owned()])
        }),
        case("targets: default without files", G9_RAISES, |fixture| {
            set_targets(fixture, &[r#"{"build_by_default": true}"#.to_owned()])
        }),
        case("targets: other without files", ALL_PASS, |fixture| {
            set_targets(fixture, &[r#"{"build_by_default": false}"#.to_owned()])
        }),
        case("targets: not JSON", G9_RAISES, |fixture| {
            fixture.set(&built(TARGETS), Entry::File(b"[".to_vec()))
        }),
        case("targets: list missing", G9_RAISES, |fixture| {
            fixture.remove(&built(TARGETS))
        }),
    ]
}

fn target_times() -> Vec<Case> {
    vec![
        step_case("targets: older than the source", G9_FAILS, |root| {
            set_time(&root.join(built(SECOND_TARGET)), SLIGHTLY_OLDER)
        }),
        step_case("targets: link to an older file", G9_FAILS, |root| {
            let file = root.join(built(SECOND_TARGET));
            set_time(&file, SLIGHTLY_OLDER)?;
            let older = file.with_extension("older");
            fs::rename(&file, &older)?;
            Ok(symlink(older, file)?)
        }),
        step_case("Mesa: marker missing", G9_RAISES, |root| {
            Ok(fs::remove_file(root.join(MESA_SRC).join(ASSEMBLED_MARKER))?)
        }),
    ]
}

fn mesa_commit() -> Vec<Case> {
    vec![
        step_case("Mesa: other base commit", G9_FAILS, |root| {
            Ok(fs::write(in_overlay(root, BASE_COMMIT), NO_OBJECT)?)
        }),
        step_case("Mesa: base commit with another end", G9_FAILS, |root| {
            let file = in_overlay(root, BASE_COMMIT);
            let mut base = fs::read_to_string(&file)?;
            base.truncate(39);
            Ok(fs::write(file, base)?)
        }),
        step_case("Mesa: short base commit", G9_FAILS, |root| {
            Ok(fs::write(in_overlay(root, BASE_COMMIT), " abcde\u{1f}\n")?)
        }),
        step_case("Mesa: base commit missing", G9_RAISES, |root| {
            Ok(fs::remove_file(in_overlay(root, BASE_COMMIT))?)
        }),
        step_case("Mesa: base commit not UTF-8", G9_RAISES, |root| {
            Ok(fs::write(in_overlay(root, BASE_COMMIT), b"\xff")?)
        }),
        step_case("Mesa: second commit", G9_FAILS, |root| {
            commit(&root.join(MESA_SRC))
        }),
        step_case("Mesa: unknown commit", G9_RAISES, |root| {
            let head = root.join(MESA_SRC).join(".git/HEAD");
            Ok(fs::write(head, format!("{NO_OBJECT}\n"))?)
        }),
        step_case("Mesa: no repository", G9_RAISES, |root| {
            Ok(fs::remove_dir_all(root.join(MESA_SRC).join(".git"))?)
        }),
        step_case("Mesa: source missing", G9_RAISES, |root| {
            Ok(fs::remove_dir_all(root.join(MESA_SRC))?)
        }),
    ]
}

fn overlay() -> Vec<Case> {
    vec![
        step_case("overlay: unknown entries", G9_FAILS, |root| {
            fs::create_dir(in_overlay(root, "more"))?;
            for name in ["z.txt", "y.txt", "src.txt", "more/a", "more/b", "gone.txt"] {
                fs::write(in_overlay(root, name), "")?;
            }
            isolated_git(&root.join(OVERLAY_DIR), &["add", "y.txt", "gone.txt"])?;
            Ok(fs::remove_file(in_overlay(root, "gone.txt"))?)
        }),
        case("overlay: include folder", ALL_PASS, |fixture| {
            fixture.set(
                &format!("{OVERLAY_DIR}/include/x.h"),
                Entry::File(Vec::new()),
            )
        }),
        case("overlay: ignored file", ALL_PASS, |fixture| {
            let ignored = Entry::File(b"*.tmp\n".to_vec());
            fixture.set(&format!("{OVERLAY_DIR}/src/.gitignore"), ignored)?;
            fixture.set(&format!("{OVERLAY_DIR}/src/a.tmp"), Entry::File(Vec::new()))
        }),
        case(
            "Mesa: marker in a folder, ignored file",
            ALL_PASS,
            |fixture| {
                for name in ["src/.complete", "x.pyc"] {
                    fixture.set(&format!("{MESA_SRC}/{name}"), Entry::File(Vec::new()))?;
                }
                Ok(())
            },
        ),
        step_case(
            "overlay: file tracked and deleted",
            &[("C1", Fails), ("G9", Fails)],
            |root| Ok(fs::remove_file(in_overlay(root, &driver("1")))?),
        ),
    ]
}

fn copies() -> Vec<Case> {
    vec![
        step_case("copies: four changed", G9_FAILS, |root| {
            for name in ["1", "10", "11", "12"] {
                fs::write(in_mesa(root, &driver(name)), "other")?;
            }
            Ok(())
        }),
        step_case("copies: other bytes, same size", G9_FAILS, |root| {
            fs::write(in_overlay(root, &driver("1")), "one")?;
            Ok(fs::write(in_mesa(root, &driver("1")), "two")?)
        }),
        step_case("copies: unreadable, other size", G9_FAILS, |root| {
            let copy = in_mesa(root, &driver("1"));
            fs::write(&copy, "other")?;
            Ok(fs::set_permissions(
                copy,
                fs::Permissions::from_mode(0o000),
            )?)
        }),
        step_case("copies: four missing", G9_FAILS, |root| {
            fs::write(in_overlay(root, &driver("1-new")), "")?;
            for name in ["1", "10", "11"] {
                fs::remove_file(in_mesa(root, &driver(name)))?;
            }
            Ok(())
        }),
        step_case("copies: four left over", G9_FAILS, |root| {
            for name in ["src/1", "src/2", "3", "4"] {
                fs::write(in_mesa(root, name), "")?;
            }
            Ok(())
        }),
        step_case("copies: executable", G9_FAILS, |root| {
            let mode = fs::Permissions::from_mode(0o755);
            Ok(fs::set_permissions(in_mesa(root, &driver("1")), mode)?)
        }),
        step_case("copies: link to the same bytes", G9_FAILS, |root| {
            let copy = in_mesa(root, &driver("1"));
            fs::remove_file(&copy)?;
            Ok(symlink("2", copy)?)
        }),
        step_case("copies: nested repositories", G9_FAILS, |root| {
            for folder in [in_overlay(root, "src/nested"), in_mesa(root, "src/nested")] {
                fs::create_dir(&folder)?;
                isolated_git(&folder, &["init", "-q", "--template=", "."])?;
            }
            Ok(())
        }),
    ]
}

fn setup_script() -> Vec<Case> {
    vec![
        case("setup script: other skip list", BOTH_FAIL, |fixture| {
            fixture.replace(SETUP_SCRIPT, SKIP_OPTION, " |")
        }),
        case("setup script: longer skip list", BOTH_FAIL, |fixture| {
            fixture.replace(
                SETUP_SCRIPT,
                SKIP_OPTION,
                " --exclude=.complete --exclude=x |",
            )
        }),
        case("setup script: missing", G9_RAISES_G10_FAILS, |fixture| {
            fixture.remove(SETUP_SCRIPT)
        }),
        case("setup script: not UTF-8", G9_RAISES_G10_FAILS, |fixture| {
            fixture.append(SETUP_SCRIPT, b"# \xff\n")
        }),
    ]
}

fn plumbing() -> Vec<Case> {
    vec![
        step_case("plumbing: one file not patched", G9_FAILS, |root| {
            restore(root, &["a.txt"])
        }),
        step_case("plumbing: one more space", G9_FAILS, |root| {
            let file = in_mesa(root, "b.txt");
            let patched = fs::read_to_string(&file)?;
            let spaced = patched.replace("second\n", "second \n");
            if spaced == patched {
                return Err("the patch adds another line".into());
            }
            Ok(fs::write(file, spaced)?)
        }),
        step_case("plumbing: executable file", G9_FAILS, |root| {
            let mode = fs::Permissions::from_mode(0o755);
            Ok(fs::set_permissions(in_mesa(root, "a.txt"), mode)?)
        }),
        step_case("plumbing: patch missing", G9_RAISES, |root| {
            Ok(fs::remove_file(in_overlay(root, PLUMBING_PATCH))?)
        }),
        step_case("plumbing: nothing to apply", G9_FAILS, |root| {
            restore(root, &["a.txt", "b.txt"])?;
            Ok(fs::write(in_overlay(root, PLUMBING_PATCH), "")?)
        }),
    ]
}

fn digest() -> Vec<Case> {
    vec![
        case("digest: missing", G10_FAILS, |fixture| {
            fixture.remove(SETUP_DIGEST)
        }),
        case("digest: empty", G10_FAILS, |fixture| {
            fixture.set(SETUP_DIGEST, Entry::File(Vec::new()))
        }),
        case("digest: file changed", G10_FAILS, |fixture| {
            fixture.append(SETUP_SCRIPT, "# more\n")
        }),
        case("digest: file missing", G10_FAILS, |fixture| {
            fixture.append(SETUP_DIGEST, "abc  nothing\n")
        }),
        case("digest: four files changed", G10_FAILS, |fixture| {
            fixture.append(SETUP_DIGEST, "1  d\n1  c\n1  b\n1  a\n1  c\n")
        }),
        case("digest: folder", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, "abc  build\n")
        }),
        case("digest: not UTF-8", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, b"abc  \xff\n")
        }),
        case("digest: absolute name", ALL_PASS, |fixture| {
            let script = fixture.repo.join(SETUP_SCRIPT);
            let name = format!("  {}\n", script.display());
            fixture.replace(SETUP_DIGEST, &format!("  {SETUP_SCRIPT}\n"), &name)
        }),
    ]
}

fn digest_lines() -> Vec<Case> {
    vec![
        case("digest: one word", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, "abc\n")
        }),
        case("digest: one word and a space", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, "abc \n")
        }),
        case("digest: blank line", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, "\n")
        }),
        case("digest: name with U+2028", G10_RAISES, |fixture| {
            fixture.append(SETUP_DIGEST, "abc  a\u{2028}b\n")
        }),
        case("digest: CRLF", ALL_PASS, |fixture| {
            fixture.edit_text(SETUP_DIGEST, |text| text.replace('\n', "\r\n"))
        }),
        case("digest: spaces before, tab between", ALL_PASS, |fixture| {
            fixture.edit_text(SETUP_DIGEST, |text| {
                format!("  {}", text.replace("  ", "\t"))
            })
        }),
        case("digest: U+001F between", ALL_PASS, |fixture| {
            fixture.edit_text(SETUP_DIGEST, |text| text.replace("  ", "\u{1f}"))
        }),
        case("digest: space after a name", G10_FAILS, |fixture| {
            fixture.replace(SETUP_DIGEST, "setup.sh\n", "setup.sh \n")
        }),
        case("digest: star before a name", G10_FAILS, |fixture| {
            fixture.replace(
                SETUP_DIGEST,
                &format!(" {SETUP_SCRIPT}"),
                &format!("*{SETUP_SCRIPT}"),
            )
        }),
        case("digest: upper case", G10_FAILS, |fixture| {
            fixture.edit_text(SETUP_DIGEST, |text| {
                let (hash, rest) = text.split_at(64);
                hash.to_uppercase() + rest
            })
        }),
    ]
}

fn every_problem(root: &Path) -> Changed {
    let options = root.join(built(COMMAND_LINE));
    fs::write(options, "[options]\n")?;
    fs::remove_dir_all(root.join(built(OUTPUT_FOLDER)))?;
    fs::write(in_overlay(root, BASE_COMMIT), NO_OBJECT)?;
    fs::write(in_overlay(root, "more"), "")?;
    fs::write(in_mesa(root, &driver("1")), "other")?;
    fs::remove_file(in_mesa(root, &driver("2")))?;
    fs::write(in_mesa(root, "left"), "")?;
    fs::write(root.join(SETUP_SCRIPT), "")?;
    restore(root, &["a.txt"])
}

fn built(name: &str) -> String {
    format!("{MESA_BUILD}/{name}")
}

fn output(name: &str) -> String {
    format!("{MESA_BUILD}/{OUTPUT_FOLDER}/{name}")
}

fn driver(name: &str) -> String {
    format!("{DRV_DIR}/{name}")
}

fn in_overlay(root: &Path, name: &str) -> PathBuf {
    root.join(OVERLAY_DIR).join(name)
}

fn in_mesa(root: &Path, name: &str) -> PathBuf {
    root.join(MESA_SRC).join(name)
}

/// Gives files of the Mesa source the text of the base commit.
fn restore(root: &Path, names: &[&str]) -> Changed {
    let checkout = [&["checkout", "-q", "--"], names].concat();
    isolated_git(&root.join(MESA_SRC), &checkout).map(drop)
}

fn set_targets(fixture: &mut Fixture, targets: &[String]) -> Changed {
    let text = format!("[{}]", targets.join(", "));
    fixture.set(&built(TARGETS), Entry::File(text.into_bytes()))
}

/// Adds an option to the command line and a line to the options file.
fn add_option(fixture: &mut Fixture, option: &str, line: &str) -> Changed {
    fixture.replace(
        &built(COMMAND_LINE),
        VULKAN_OPTION,
        &format!("{VULKAN_OPTION}{option}\n"),
    )?;
    fixture.append(MESA_OPTIONS, format!("{line}\n"))
}
