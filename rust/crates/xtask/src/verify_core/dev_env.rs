use std::collections::BTreeSet;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use serde_json::Value;

use super::git_objects::git_mode;
use super::{
    Outcome, Record, Verdict, git, is_python_space, python_bool, python_lines, python_list,
    split_git_list, text_mode,
};
use crate::gen_isa::sha256_hex;
use crate::parity::{MESA_BUILD, MESA_SRC};
use crate::winsys_difftest::OVERLAY_DIR;

pub(crate) const SETUP_SCRIPT: &str = "build/recipes/dev-env/setup.sh";
pub(crate) const MESA_OPTIONS: &str = "build/recipes/dev-env/mesa-options.txt";
pub(crate) const SETUP_DIGEST: &str = "build/env/.setup.sha256";
pub(crate) const COMMAND_LINE: &str = "meson-private/cmd_line.txt";
pub(crate) const TARGETS: &str = "meson-info/intro-targets.json";
pub(crate) const OUTPUT_FOLDER: &str = "src/gallium/targets/dri";
pub(crate) const ASSEMBLED_MARKER: &str = ".complete";
pub(crate) const PLUMBING_PATCH: &str = "plumbing.patch";
pub(crate) const BASE_COMMIT: &str = "base-commit.txt";
pub(crate) const OVERLAY_FOLDERS: [&str; 2] = ["src", "include"];
const OVERLAY_FILES: [&str; 4] = [PLUMBING_PATCH, BASE_COMMIT, "README.md", "README.cn.md"];
const OPTIONS_SECTION: &str = "options";
const DEFAULT_SECTION: &str = "DEFAULT";
const NAMES_SHOWN: usize = 3;
const COMMIT_CHARACTERS_SHOWN: usize = 12;

#[derive(Debug)]
struct OverlayProblems {
    unknown: Vec<String>,
    stale: Vec<String>,
    missing: Vec<String>,
    left_over: Vec<String>,
}

/// Runs gates G9 and G10.
pub(crate) fn gates(repo: &Path) -> Vec<Record> {
    [
        ("G9-dev-env-mesa", mesa_trees(repo)),
        ("G10-dev-env-current", setup_inputs(repo)),
    ]
    .map(|(id, outcome)| Record { id, outcome })
    .into()
}

fn mesa_trees(repo: &Path) -> Outcome {
    let overlay = repo.join(OVERLAY_DIR);
    let source = repo.join(MESA_SRC);
    let build = repo.join(MESA_BUILD);

    let output = build_output(
        fs::read_dir(build.join(OUTPUT_FOLDER))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name()),
    )?;
    let options_match = options_match(repo, &build)?;
    let assembled = fs::metadata(source.join(ASSEMBLED_MARKER))?.modified()?;
    let targets: Value = serde_json::from_slice(&fs::read(build.join(TARGETS))?)?;
    let unbuilt = unbuilt_files(&targets, &build, assembled)?;
    let base = text_mode(&fs::read_to_string(overlay.join(BASE_COMMIT))?);
    let base = base.trim_matches(is_python_space);
    let head = String::from_utf8(git(&source, &["rev-parse", "HEAD"])?)?;
    let head = head.trim_matches(is_python_space);
    let problems = compare_overlay(&overlay, &source)?;
    let skips_marker = fs::read_to_string(repo.join(SETUP_SCRIPT))?
        .contains(&format!("git {} |", copies_listing()));
    let is_plumbed = is_patch_applied(&overlay, &source)?;

    let holds = options_match
        && output.is_some()
        && unbuilt.is_empty()
        && head == base
        && problems.unknown.is_empty()
        && problems.stale.is_empty()
        && problems.missing.is_empty()
        && problems.left_over.is_empty()
        && is_plumbed
        && skips_marker;
    Ok((
        Verdict::pass_if(holds),
        format!(
            "options as recipe={} default targets missing or older than the source={} base={} (want {}) unknown overlay entries={} overlay copies stale={} missing={} left over={} skip list as setup.sh={} plumbing applied={} build output={}",
            python_bool(options_match),
            first_names(&unbuilt),
            short_commit(head),
            short_commit(base),
            python_list(problems.unknown.iter().map(String::as_str)),
            first_names(&problems.stale),
            first_names(&problems.missing),
            first_names(&problems.left_over),
            python_bool(skips_marker),
            python_bool(is_plumbed),
            output.map_or_else(
                || "MISSING".to_owned(),
                |name| format!("{MESA_BUILD}/{OUTPUT_FOLDER}/{name}")
            ),
        ),
    ))
}

/// Gives the git arguments that list the overlay copies in the Mesa source.
fn copies_listing() -> String {
    format!("ls-files -z --others --exclude-standard --exclude={ASSEMBLED_MARKER}")
}

fn first_names(names: &[String]) -> String {
    python_list(names.iter().take(NAMES_SHOWN).map(String::as_str))
}

fn short_commit(id: &str) -> String {
    id.chars().take(COMMIT_CHARACTERS_SHOWN).collect()
}

/// Finds the first Gallium library in a list of file names.
fn build_output(
    names: impl IntoIterator<Item = OsString>,
) -> Result<Option<String>, Box<dyn Error>> {
    names
        .into_iter()
        .find(|name| {
            let name = name.as_encoded_bytes();
            name.starts_with(b"libgallium-") && name.ends_with(b".so")
        })
        .map(OsString::into_string)
        .transpose()
        .map_err(|_| "the name of the build output is not UTF-8".into())
}

fn options_match(repo: &Path, build: &Path) -> Result<bool, Box<dyn Error>> {
    let command_line = text_mode(&fs::read_to_string(build.join(COMMAND_LINE))?);
    let mut configured = configured_options(&command_line)?;
    let mut wanted = python_lines(&fs::read_to_string(repo.join(MESA_OPTIONS))?);
    configured.sort_unstable();
    wanted.sort_unstable();
    Ok(configured == wanted)
}

/// Reads the options of the file in which meson keeps its command line.
fn configured_options(text: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let mut sections = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut section = None;
    let mut options = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches(is_python_space);
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with(is_python_space) {
            return Err(format!("{COMMAND_LINE} has an indented line").into());
        }
        if let Some(name) = section_name(line) {
            if name == DEFAULT_SECTION {
                return Err(
                    format!("{COMMAND_LINE} has a section that meson does not write").into(),
                );
            }
            if !sections.insert(name) {
                return Err(format!("{COMMAND_LINE} has the section {name} twice").into());
            }
            section = Some(name);
            continue;
        }
        let section = section.ok_or_else(|| format!("{COMMAND_LINE} starts without a section"))?;
        let (name, value) = line
            .split_once(['=', ':'])
            .map(|(name, value)| (name.trim_end_matches(is_python_space), value))
            .filter(|(name, _)| !name.is_empty())
            .ok_or_else(|| format!("{COMMAND_LINE} has a line without an option"))?;
        if !names.insert((section, name)) {
            return Err(format!("{COMMAND_LINE} has the option {name} twice").into());
        }
        if section == OPTIONS_SECTION {
            let value = value.trim_start_matches(is_python_space);
            options.push(format!("-D{name}={value}"));
        }
    }
    if sections.contains(OPTIONS_SECTION) {
        Ok(options)
    } else {
        Err(format!("{COMMAND_LINE} has no options").into())
    }
}

fn section_name(line: &str) -> Option<&str> {
    line.strip_prefix('[')?
        .rsplit_once(']')
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty())
}

/// Lists the files of the default targets that are missing or older than the source.
fn unbuilt_files(
    targets: &Value,
    build: &Path,
    assembled: SystemTime,
) -> Result<Vec<String>, Box<dyn Error>> {
    let mut unbuilt = Vec::new();
    for target in targets.as_array().ok_or("the targets are no list")? {
        let is_default = target
            .get("build_by_default")
            .and_then(Value::as_bool)
            .ok_or("a target does not say if it is built by default")?;
        if !is_default {
            continue;
        }
        let files = target
            .get("filename")
            .and_then(Value::as_array)
            .ok_or("a default target has no list of files")?;
        for file in files {
            let file = file
                .as_str()
                .map(Path::new)
                .filter(|file| file.is_absolute())
                .ok_or("a file of a default target is no absolute path")?;
            let is_built = match fs::metadata(file) {
                Ok(metadata) => metadata.modified()? >= assembled,
                Err(_) => false,
            };
            if !is_built {
                unbuilt.push(relative_path(file, build).display().to_string());
            }
        }
    }
    unbuilt.sort_unstable();
    Ok(unbuilt)
}

/// Gives a path as seen from a folder, as Python's `os.path.relpath` does.
fn relative_path(path: &Path, folder: &Path) -> PathBuf {
    let path = resolved_parts(path);
    let folder = resolved_parts(folder);
    if path == folder {
        return PathBuf::from(".");
    }
    let shared = path
        .iter()
        .zip(&folder)
        .take_while(|(left, right)| left == right)
        .count();
    std::iter::repeat_n(Component::ParentDir, folder.len() - shared)
        .chain(path.into_iter().skip(shared))
        .collect()
}

fn resolved_parts(path: &Path) -> Vec<Component<'_>> {
    let mut parts = Vec::new();
    for part in path.components() {
        if part != Component::ParentDir {
            parts.push(part);
        } else if parts.len() > 1 {
            parts.pop();
        }
    }
    parts
}

/// Compares the overlay with its copies in the Mesa source.
fn compare_overlay(overlay: &Path, source: &Path) -> Result<OverlayProblems, Box<dyn Error>> {
    let listed = git(
        overlay,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let mut entries = split_git_list(&listed)?;
    entries.retain(|name| fs::symlink_metadata(overlay.join(name)).is_ok());
    let unknown: BTreeSet<&str> = entries
        .iter()
        .map(|name| first_part(name))
        .filter(|name| !OVERLAY_FOLDERS.contains(name) && !OVERLAY_FILES.contains(name))
        .collect();
    let files: BTreeSet<&str> = entries
        .into_iter()
        .filter(|name| OVERLAY_FOLDERS.contains(&first_part(name)))
        .collect();

    let listing = copies_listing();
    let listed = git(source, &listing.split(' ').collect::<Vec<_>>())?;
    let copies: BTreeSet<&str> = split_git_list(&listed)?.into_iter().collect();
    let mut stale = Vec::new();
    for &name in files.intersection(&copies) {
        if !is_same_file(&overlay.join(name), &source.join(name))? {
            stale.push(name.to_owned());
        }
    }
    Ok(OverlayProblems {
        unknown: unknown.into_iter().map(str::to_owned).collect(),
        stale,
        missing: files
            .difference(&copies)
            .map(|&name| name.to_owned())
            .collect(),
        left_over: copies
            .difference(&files)
            .map(|&name| name.to_owned())
            .collect(),
    })
}

fn first_part(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

fn is_same_file(file: &Path, copy: &Path) -> Result<bool, Box<dyn Error>> {
    let file_metadata = fs::metadata(file)?;
    let copy_metadata = fs::metadata(copy)?;
    Ok(file_metadata.is_file()
        && copy_metadata.is_file()
        && file_metadata.len() == copy_metadata.len()
        && fs::read(file)? == fs::read(copy)?
        && git_mode(file)? == git_mode(copy)?)
}

fn is_patch_applied(overlay: &Path, source: &Path) -> Result<bool, Box<dyn Error>> {
    let applied = git(
        source,
        &[
            "diff-index",
            "-p",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "HEAD",
        ],
    )?;
    let wanted = patch_id(source, &fs::read(overlay.join(PLUMBING_PATCH))?)?;
    Ok(wanted.is_some() && patch_id(source, &applied)? == wanted)
}

/// Gives the ID that `git patch-id` prints for the first patch of a text.
fn patch_id(folder: &Path, diff: &[u8]) -> Result<Option<String>, Box<dyn Error>> {
    let mut child = Command::new("git")
        .args(["patch-id", "--verbatim"])
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut input| input.write_all(diff));
    let output = child.wait_with_output()?;
    if let Err(err) = written
        && err.kind() != ErrorKind::BrokenPipe
    {
        return Err(err.into());
    }
    let printed = std::str::from_utf8(&output.stdout)?;
    Ok(printed.split_whitespace().next().map(str::to_owned))
}

fn setup_inputs(repo: &Path) -> Outcome {
    let digest = repo.join(SETUP_DIGEST);
    let recorded = if digest.exists() {
        python_lines(&fs::read_to_string(digest)?)
    } else {
        Vec::new()
    };
    let mut changed = Vec::new();
    for line in &recorded {
        let (hash, name) = line
            .trim_start_matches(is_python_space)
            .split_once(is_python_space)
            .map(|(hash, name)| (hash, name.trim_start_matches(is_python_space)))
            .filter(|(_, name)| !name.is_empty())
            .ok_or_else(|| format!("{SETUP_DIGEST} has a line without a file name"))?;
        let file = repo.join(name);
        if !file.exists() || sha256_hex(&fs::read(&file)?) != hash {
            changed.push(name);
        }
    }
    changed.sort_unstable();
    Ok((
        Verdict::pass_if(!recorded.is_empty() && changed.is_empty()),
        format!(
            "{SETUP_DIGEST} present={} files changed since the last setup.sh run={}",
            python_bool(!recorded.is_empty()),
            python_list(changed)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[test]
    fn a_build_output_that_is_not_utf8_is_an_error() {
        let name = OsString::from_vec(b"libgallium-\xff.so".to_vec());
        assert!(build_output([name]).is_err());
    }

    #[test]
    fn a_path_is_relative_to_a_folder() {
        for (path, relative) in [
            ("/a/b/c/d", "c/d"),
            ("/a/b", "."),
            ("/a/x/y", "../x/y"),
            ("/a/b/x/../c", "c"),
            ("/", "../.."),
            ("/../a", ".."),
        ] {
            assert_eq!(
                relative_path(Path::new(path), Path::new("/a/b")),
                Path::new(relative),
                "{path}"
            );
        }
    }

    #[test]
    fn options_that_only_python_reads_are_errors() {
        for text in [
            "[options]\na = 1\n  more = 1\n",
            "[DEFAULT]\na = 1\n[options]\n",
        ] {
            assert!(configured_options(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn targets_that_meson_does_not_write_are_errors() {
        for text in [
            "{}",
            r#"[{"build_by_default": 1, "filename": []}]"#,
            r#"[{"build_by_default": true, "filename": "/a"}]"#,
            r#"[{"build_by_default": true, "filename": ["a"]}]"#,
        ] {
            let targets = serde_json::from_str(text).unwrap();
            assert!(
                unbuilt_files(&targets, Path::new("/"), SystemTime::UNIX_EPOCH).is_err(),
                "{text}"
            );
        }
    }
}
