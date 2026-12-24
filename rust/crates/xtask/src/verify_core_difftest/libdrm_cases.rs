use std::error::Error;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::cases::Expected::{Fails, Passes, Raises};
use super::cases::{ALL_PASS, Case, Change, Verdicts, changed_case};
use super::fixture::{Entry, Fixture, NO_OBJECT, isolated_git, set_index_entries};
use crate::libdrm_difftest::LIBDRM;
use crate::verify_core::libdrm::UPSTREAM_TREE;

const PATCH: &str = "0001-add-gsgpu-API-for-libdrm-2.4.134.patch";
const SECTION_START: &str = "diff --git ";
const DATA_BUILD: &str = "data/meson.build";
const ROOT_BUILD: &str = "meson.build";
const OPTIONS: &str = "meson_options.txt";
const PATCHED_FILES: [&str; 4] = [DATA_BUILD, ROOT_BUILD, OPTIONS, "tests/meson.build"];
const NEW_FILE: &str = "gsgpu/gsgpu-symbols.txt";
const README: &str = "README.rst";
const ANDROID: &str = "Android.bp";
const LINK: &str = "tests/amdgpu/.editorconfig";
const PROGRAM: &str = "intel/tests/test-batch.sh";
const FAILS: Verdicts = &[("G8", Fails)];
const RAISES: Verdicts = &[("G8", Raises)];

type Changed = Result<(), Box<dyn Error>>;

/// Lists the cases for gate G8.
pub(super) fn all() -> Vec<Case> {
    let mut cases = vec![libdrm_case("the real folder", ALL_PASS, Change::None)];
    cases.extend(upstream_files());
    cases.extend(patched_files());
    cases.extend(extra_files());
    cases.extend(new_files());
    cases.extend(patch_files());
    cases.extend(upstream_lines());
    cases.extend(upstream_ids());
    cases.extend(patch_headers());
    cases.extend(patch_text());
    cases.extend(index_entries());
    cases
}

/// Makes a case with the real libdrm folder, in which G8 passes unless the case says otherwise.
pub(super) fn libdrm_case(name: &'static str, expected: Verdicts, change: Change) -> Case {
    let mut case = changed_case(name, expected, change);
    case.expected.push(("G8", Passes));
    case.has_libdrm = true;
    case
}

fn edited(name: &'static str, expected: Verdicts, edit: fn(&mut Fixture) -> Changed) -> Case {
    libdrm_case(name, expected, Change::Edit(edit))
}

fn stepped(name: &'static str, expected: Verdicts, step: fn(&Path) -> Changed) -> Case {
    libdrm_case(name, expected, Change::Step(step))
}

fn below(name: &str) -> String {
    format!("{LIBDRM}/{name}")
}

fn set(fixture: &mut Fixture, name: &str, entry: Entry) -> Changed {
    fixture.set(&below(name), entry)
}

fn bytes<'a>(fixture: &'a mut Fixture, name: &str) -> Result<&'a mut Vec<u8>, Box<dyn Error>> {
    fixture.entry_bytes(&below(name))
}

fn read_text(fixture: &mut Fixture, name: &str) -> Result<String, Box<dyn Error>> {
    Ok(String::from_utf8(bytes(fixture, name)?.clone())?)
}

fn write_text(fixture: &mut Fixture, name: &str, text: String) -> Changed {
    *bytes(fixture, name)? = text.into_bytes();
    Ok(())
}

/// Replaces the only place of a text.
fn replace(fixture: &mut Fixture, name: &str, from: &str, to: &str) -> Changed {
    let text = read_text(fixture, name)?;
    if text.matches(from).count() != 1 {
        return Err(format!("{name} does not have {from:?} once").into());
    }
    write_text(fixture, name, text.replacen(from, to, 1))
}

fn append(fixture: &mut Fixture, name: &str, more: &str) -> Changed {
    bytes(fixture, name)?.extend_from_slice(more.as_bytes());
    Ok(())
}

fn upstream_line(fixture: &mut Fixture, name: &str) -> Result<String, Box<dyn Error>> {
    let end = format!(" {name}");
    read_text(fixture, UPSTREAM_TREE)?
        .lines()
        .find(|line| line.ends_with(&end))
        .map(str::to_owned)
        .ok_or_else(|| format!("{UPSTREAM_TREE} has no {name}").into())
}

/// Edits the ID of an upstream file in the list of the tag.
fn edit_id(fixture: &mut Fixture, name: &str, edit: impl FnOnce(&str) -> String) -> Changed {
    let line = upstream_line(fixture, name)?;
    let id = line.split(' ').nth(1).ok_or("a line has no ID")?;
    let changed = line.replacen(id, &edit(id), 1);
    replace(fixture, UPSTREAM_TREE, &line, &changed)
}

fn swap_upstream_lines(fixture: &mut Fixture, first: &str, second: &str) -> Changed {
    let first = upstream_line(fixture, first)?;
    let second = upstream_line(fixture, second)?;
    replace(fixture, UPSTREAM_TREE, &first, "swapped")?;
    replace(fixture, UPSTREAM_TREE, &second, &first)?;
    replace(fixture, UPSTREAM_TREE, "swapped", &second)
}

fn add_to_message(fixture: &mut Fixture, more: &[u8]) -> Changed {
    let start = read_text(fixture, PATCH)?
        .find(SECTION_START)
        .ok_or("the patch changes no file")?;
    bytes(fixture, PATCH)?.splice(start..start, more.iter().copied());
    Ok(())
}

/// Gives the part of the patch for a file, from its header to its last hunk line.
fn patch_section(fixture: &mut Fixture, name: &str) -> Result<String, Box<dyn Error>> {
    let patch = read_text(fixture, PATCH)?;
    let start = patch
        .find(&format!("{SECTION_START}a/{name} "))
        .ok_or_else(|| format!("the patch has no {name}"))?;
    let section = &patch[start..];
    let end = section[1..]
        .find(&format!("\n{SECTION_START}"))
        .map_or(section.len(), |end| end + 2);
    Ok(section[..end].to_owned())
}

/// Takes the lines that the patch adds out of a patched file.
fn restore_upstream(fixture: &mut Fixture, name: &str) -> Changed {
    let mut added = String::new();
    for line in patch_section(fixture, name)?.lines().skip(4).chain([""]) {
        if let Some(line) = line.strip_prefix('+') {
            added += line;
            added.push('\n');
        } else if !added.is_empty() {
            replace(fixture, name, &added, "")?;
            added.clear();
        }
    }
    Ok(())
}

fn upstream_files() -> Vec<Case> {
    vec![
        stepped("libdrm: changed in the working tree", FAILS, |root| {
            Ok(fs::write(root.join(below(README)), "other")?)
        }),
        stepped("libdrm: changed in the index", FAILS, |root| {
            let path = root.join(below(README));
            let original = fs::read(&path)?;
            fs::write(&path, "other")?;
            isolated_git(root, &["add", &below(README)])?;
            Ok(fs::write(path, original)?)
        }),
        edited("libdrm: four files changed", FAILS, |fixture| {
            for name in [README, "RELEASING", ANDROID, "xf86drm.c"] {
                append(fixture, name, "more\n")?;
            }
            Ok(())
        }),
        edited(
            "libdrm: two files changed, lines swapped",
            FAILS,
            |fixture| {
                append(fixture, README, "more\n")?;
                append(fixture, ANDROID, "more\n")?;
                swap_upstream_lines(fixture, README, ANDROID)
            },
        ),
        edited("libdrm: target of six links deleted", FAILS, |fixture| {
            fixture.remove(&below(PROGRAM))
        }),
        edited("libdrm: executable bit off", FAILS, |fixture| {
            let contents = read_text(fixture, PROGRAM)?;
            set(fixture, PROGRAM, Entry::File(contents.into_bytes()))
        }),
        edited("libdrm: link with another target", FAILS, |fixture| {
            set(fixture, LINK, Entry::Link("../../README.rst".to_owned()))
        }),
        edited("libdrm: file with the text of a link", FAILS, |fixture| {
            let target = fs::read_link(fixture.repo.join(below(LINK)))?;
            let text = target.to_str().ok_or("a link target is not UTF-8")?;
            set(fixture, LINK, Entry::File(text.into()))
        }),
    ]
}

fn patched_files() -> Vec<Case> {
    vec![
        edited(
            "libdrm: patched file changed at its start",
            FAILS,
            |fixture| {
                bytes(fixture, DATA_BUILD)?.splice(..0, *b"# more\n");
                Ok(())
            },
        ),
        edited("libdrm: patched file changed in a hunk", FAILS, |fixture| {
            replace(fixture, DATA_BUILD, "'gsgpu.ids'", "'other.ids'")
        }),
        edited("libdrm: patched file without its hunk", FAILS, |fixture| {
            restore_upstream(fixture, DATA_BUILD)
        }),
        edited("libdrm: hunk that fits at two places", FAILS, |fixture| {
            let text = read_text(fixture, OPTIONS)?;
            let mut lines: Vec<&str> = text.lines().collect();
            let copy: Vec<&str> = [&lines[32..35], &lines[40..43]].concat();
            if copy[4] != "  'nouveau'," {
                return Err(format!("{OPTIONS} has other lines").into());
            }
            lines.splice(32..32, copy);
            write_text(fixture, OPTIONS, lines.join("\n") + "\n")
        }),
        edited("libdrm: patched file executable", FAILS, |fixture| {
            let contents = read_text(fixture, ROOT_BUILD)?;
            set(fixture, ROOT_BUILD, Entry::Program(contents.into(), 0o755))
        }),
        edited("libdrm: patched file missing", RAISES, |fixture| {
            fixture.remove(&below(ROOT_BUILD))
        }),
        edited("libdrm: hunk that only reverts", FAILS, |fixture| {
            for name in PATCHED_FILES {
                restore_upstream(fixture, name)?;
                let section = patch_section(fixture, name)?;
                replace(fixture, PATCH, &section, "")?;
            }
            let text = read_text(fixture, ANDROID)?;
            let lines: Vec<&str> = text.lines().skip(4).take(3).collect();
            let section = format!(
                "{SECTION_START}a/{ANDROID} b/{ANDROID}\n--- a/{ANDROID}\n+++ b/{ANDROID}\n@@ -1,3 +5,3 @@\n {}\n-{}\n+{}\n {}\n",
                lines[0], lines[1], lines[1], lines[2]
            );
            add_to_message(fixture, section.as_bytes())
        }),
    ]
}

fn extra_files() -> Vec<Case> {
    vec![
        stepped("libdrm: extra files, one a broken link", FAILS, |root| {
            fs::write(root.join(below("a-extra")), "")?;
            isolated_git(root, &["add", &below("a-extra")])?;
            Ok(symlink("nothing", root.join(below("z-extra")))?)
        }),
        edited("libdrm: extra file, ignored", ALL_PASS, |fixture| {
            set(fixture, "extra.o", Entry::File(Vec::new()))
        }),
        stepped("libdrm: the folder is a link", FAILS, |root| {
            let folder = root.join(LIBDRM);
            fs::rename(&folder, folder.with_file_name("moved"))?;
            Ok(symlink("moved", folder)?)
        }),
        stepped("libdrm: extra repository", FAILS, |root| {
            start_nested_repository(root, "nested")
        }),
    ]
}

fn start_nested_repository(root: &Path, name: &str) -> Changed {
    isolated_git(root, &["init", "-q", "--template=", &below(name)]).map(drop)
}

fn new_files() -> Vec<Case> {
    vec![
        stepped("libdrm: new file deleted", FAILS, |root| {
            Ok(fs::remove_file(root.join(below(NEW_FILE)))?)
        }),
        edited("libdrm: new file changed", FAILS, |fixture| {
            append(fixture, NEW_FILE, "more\n")
        }),
        edited(
            "libdrm: new file executable",
            FAILS,
            make_new_file_executable,
        ),
        stepped("libdrm: repository for a new file", RAISES, |root| {
            fs::remove_file(root.join(below(NEW_FILE)))?;
            start_nested_repository(root, NEW_FILE)
        }),
        edited("libdrm: all seven problems", FAILS, |fixture| {
            edit_id(fixture, README, |_| NO_OBJECT.to_owned())?;
            set(fixture, "extra", Entry::File(Vec::new()))?;
            fixture.remove(&below("gsgpu/meson.build"))?;
            make_new_file_executable(fixture)?;
            add_to_message(fixture, b"rename from x\n")
        }),
    ]
}

fn make_new_file_executable(fixture: &mut Fixture) -> Changed {
    let contents = read_text(fixture, NEW_FILE)?;
    set(fixture, NEW_FILE, Entry::Program(contents.into(), 0o755))
}

fn patch_files() -> Vec<Case> {
    vec![
        edited("libdrm: two patches", RAISES, |fixture| {
            set(fixture, "0001-other.patch", Entry::File(Vec::new()))
        }),
        edited("libdrm: no patch", RAISES, |fixture| {
            fixture.remove(&below(PATCH))
        }),
        edited(
            "libdrm: folder with the name of a patch",
            RAISES,
            |fixture| set(fixture, "0001-other.patch", Entry::Folder),
        ),
    ]
}

fn upstream_lines() -> Vec<Case> {
    vec![
        edited("libdrm: upstream line removed", FAILS, |fixture| {
            let line = upstream_line(fixture, README)?;
            replace(fixture, UPSTREAM_TREE, &format!("{line}\n"), "")
        }),
        edited("libdrm: upstream lines swapped", ALL_PASS, |fixture| {
            swap_upstream_lines(fixture, README, ANDROID)
        }),
        edited("libdrm: upstream name that ends in /", FAILS, |fixture| {
            let line = upstream_line(fixture, README)?;
            replace(fixture, UPSTREAM_TREE, &line, &format!("{line}/"))
        }),
        edited(
            "libdrm: upstream name twice, right last",
            ALL_PASS,
            |fixture| {
                let line = upstream_line(fixture, README)?;
                edit_id(fixture, README, |_| NO_OBJECT.to_owned())?;
                append(fixture, UPSTREAM_TREE, &format!("{line}\n"))
            },
        ),
        edited(
            "libdrm: upstream name twice, wrong last",
            FAILS,
            |fixture| {
                append(
                    fixture,
                    UPSTREAM_TREE,
                    &format!("100644 {NO_OBJECT} {README}\n"),
                )
            },
        ),
        edited("libdrm: upstream name with two spaces", FAILS, |fixture| {
            append(
                fixture,
                UPSTREAM_TREE,
                &format!("100644 {NO_OBJECT} a  b\n"),
            )
        }),
        edited("libdrm: upstream line with two parts", RAISES, |fixture| {
            append(fixture, UPSTREAM_TREE, &format!("100644 {NO_OBJECT}\n"))
        }),
        edited("libdrm: upstream list not UTF-8", RAISES, |fixture| {
            append(fixture, UPSTREAM_TREE, &format!("100644 {NO_OBJECT} "))?;
            bytes(fixture, UPSTREAM_TREE)?.extend_from_slice(b"\xff\n");
            Ok(())
        }),
        edited("libdrm: upstream list missing", RAISES, |fixture| {
            fixture.remove(&below(UPSTREAM_TREE))
        }),
        edited(
            "libdrm: upstream list, CRLF line ends",
            ALL_PASS,
            |fixture| {
                let text = read_text(fixture, UPSTREAM_TREE)?;
                write_text(fixture, UPSTREAM_TREE, text.replace('\n', "\r\n"))
            },
        ),
        edited("libdrm: upstream list, CR line ends", ALL_PASS, |fixture| {
            let text = read_text(fixture, UPSTREAM_TREE)?;
            write_text(fixture, UPSTREAM_TREE, text.replace('\n', "\r"))
        }),
    ]
}

fn upstream_ids() -> Vec<Case> {
    vec![
        edited("libdrm: ID changed", FAILS, |fixture| {
            edit_id(fixture, README, |_| NO_OBJECT.to_owned())
        }),
        edited("libdrm: ID in upper case", FAILS, |fixture| {
            edit_id(fixture, README, str::to_uppercase)
        }),
        edited("libdrm: ID after a tab", FAILS, |fixture| {
            edit_id(fixture, README, |id| format!("\t{id}"))
        }),
        edited(
            "libdrm: ID with U+000B between two bytes",
            FAILS,
            |fixture| {
                edit_id(fixture, README, |id| {
                    format!("{}\u{b}{}", &id[..2], &id[2..])
                })
            },
        ),
        edited("libdrm: ID with a tab inside a byte", RAISES, |fixture| {
            edit_id(fixture, README, |id| format!("{}\t{}", &id[..1], &id[1..]))
        }),
        edited("libdrm: ID of 39 digits", RAISES, |fixture| {
            edit_id(fixture, README, |id| id[1..].to_owned())
        }),
        edited("libdrm: ID with a sign", RAISES, |fixture| {
            edit_id(fixture, README, |id| format!("+a{}", &id[2..]))
        }),
        edited("libdrm: ID that is not hexadecimal", RAISES, |fixture| {
            edit_id(fixture, README, |id| format!("zz{}", &id[2..]))
        }),
        edited("libdrm: ID empty", FAILS, |fixture| {
            edit_id(fixture, README, |_| String::new())
        }),
    ]
}

fn patch_headers() -> Vec<Case> {
    vec![
        edited("libdrm: patch with rename from", FAILS, |fixture| {
            add_to_message(fixture, b"rename from x\n")
        }),
        edited("libdrm: patch with rename to", FAILS, |fixture| {
            add_to_message(fixture, b"rename to x\n")
        }),
        edited("libdrm: patch with a deletion", FAILS, |fixture| {
            add_to_message(fixture, b"+++ /dev/null\n")
        }),
        stepped("libdrm: patch with an absolute path", RAISES, |root| {
            let file = root.join(below(PATCH));
            let patch = fs::read_to_string(&file)?;
            let header = format!("+++ b/{}\n", root.join(below(README)).display());
            Ok(fs::write(file, header + &patch)?)
        }),
        edited(
            "libdrm: patch with a mode before a header",
            FAILS,
            |fixture| {
                set(fixture, "extra", Entry::File(Vec::new()))?;
                add_to_message(
                fixture,
                b"new file mode 100644\ndiff --git a/extra b/extra\n--- /dev/null\n+++ b/extra\n",
            )
            },
        ),
        edited(
            "libdrm: patch with tabs after its paths",
            FAILS,
            |fixture| add_to_message(fixture, b"--- /dev/null\t\n+++ b/ghost\t\n"),
        ),
        edited(
            "libdrm: patch with a tab after a patched path",
            ALL_PASS,
            |fixture| add_to_message(fixture, b"--- a/meson.build\n+++ b/meson.build\t\n"),
        ),
        edited("libdrm: patch with ./ in a path", ALL_PASS, |fixture| {
            add_to_message(fixture, b"--- a/./meson.build\n+++ b/./meson.build\n")
        }),
    ]
}

fn patch_text() -> Vec<Case> {
    vec![
        edited("libdrm: patch with a lone CR", FAILS, |fixture| {
            add_to_message(fixture, b"text\rrename from x\n")
        }),
        edited("libdrm: patch message not UTF-8", ALL_PASS, |fixture| {
            add_to_message(fixture, b"\xff\n")
        }),
        edited("libdrm: patch warning not UTF-8", ALL_PASS, |fixture| {
            for name in [PATCH, DATA_BUILD] {
                let line = "    'gsgpu.ids',";
                let end = read_text(fixture, name)?
                    .find(line)
                    .ok_or_else(|| format!("{name} has no {line:?}"))?
                    + line.len();
                bytes(fixture, name)?.splice(end..end, *b" # \xff ");
            }
            Ok(())
        }),
    ]
}

fn index_entries() -> Vec<Case> {
    vec![
        stepped("libdrm: folder not in the index", RAISES, |root| {
            isolated_git(root, &["rm", "-r", "-q", "--cached", LIBDRM]).map(drop)
        }),
        stepped("libdrm: file unmerged in the index", RAISES, |root| {
            let path = below(README);
            let id = isolated_git(root, &["rev-parse", &format!(":{path}")])?;
            let id = id.trim_end();
            set_index_entries(
                root,
                &format!("0 {NO_OBJECT}\t{path}\n100644 {id} 1\t{path}\n"),
            )
        }),
    ]
}
