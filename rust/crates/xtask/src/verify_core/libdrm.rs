use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs::{self, File};
use std::path::{Component, Path};
use std::process::Command;

use super::git_objects::{blob_entry, object_id};
use super::{
    Outcome, Record, Verdict, git, git_output, in_work_folder, python_dict, split_git_list,
};
use crate::libdrm_difftest::LIBDRM;

pub(crate) const UPSTREAM_TREE: &str = "UPSTREAM.tree";
// The tree of the tag libdrm-2.4.134 in https://gitlab.freedesktop.org/mesa/drm (commit e984d448).
const LIBDRM_2_4_134_TREE: &str = "0baa2035715253d5dd38584266ae40b572f31fe4";
const FOLDER_MODE: &str = "40000";
const NAMES_SHOWN: usize = 3;

type TreeEntries<'a> = BTreeMap<&'a str, (&'a str, &'a str)>;
type Problems = Vec<(&'static str, Vec<String>)>;

#[derive(Debug, Default)]
struct Patch<'a> {
    new_files: BTreeMap<&'a str, Option<&'a str>>,
    patched: BTreeSet<&'a str>,
    is_unsupported: bool,
}

#[derive(Debug)]
struct RoundTrip<'a> {
    reverted: BTreeMap<&'a str, (&'static str, String)>,
    holds: bool,
}

/// Runs gate G8.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    vec![Record {
        id: "G8-libdrm-patch-tree",
        outcome: in_work_folder(repo, |work| patch_tree(repo, work)),
    }]
}

fn patch_tree(repo: &Path, work: &Path) -> Outcome {
    let listed = list_files(repo, &["--cached", "--others", "--exclude-standard"])?;
    let working_tree = problems(repo, &split_git_list(&listed)?, &work.join("tree-copy"))?;
    let listed = list_files(repo, &["--cached"])?;
    let names = split_git_list(&listed)?;
    let export = work.join("export");
    export_index(repo, &listed, work, &export)?;
    let index = problems(&export, &names, &work.join("index-copy"))?;
    Ok((
        Verdict::pass_if(working_tree.is_empty() && index.is_empty()),
        format!(
            "working tree={} index={}",
            problems_text(&working_tree),
            problems_text(&index)
        ),
    ))
}

fn problems_text(problems: &Problems) -> String {
    if problems.is_empty() {
        "libdrm-2.4.134 plus the patch".to_owned()
    } else {
        python_dict(problems)
    }
}

fn list_files(repo: &Path, selection: &[&str]) -> Result<Vec<u8>, Box<dyn Error>> {
    git(
        repo,
        &[&["ls-files", "-z"], selection, &["--", LIBDRM]].concat(),
    )
}

/// Writes the listed files of the git index below another folder.
fn export_index(
    repo: &Path,
    listed: &[u8],
    work: &Path,
    export: &Path,
) -> Result<(), Box<dyn Error>> {
    let names = work.join("names");
    fs::write(&names, listed)?;
    let prefix = format!("--prefix={}/", export.display());
    git_output(
        Command::new("git")
            .args(["checkout-index", "-z", "--stdin", &prefix])
            .current_dir(repo)
            .stdin(File::open(names)?),
    )
    .map(drop)
    .map_err(|_| format!("git cannot export {LIBDRM} from its index").into())
}

/// Lists how the libdrm tree below a folder strays from the upstream tag plus the patch.
fn problems(root: &Path, listed: &[&str], copy: &Path) -> Result<Problems, Box<dyn Error>> {
    let libdrm = root.join(LIBDRM);
    let patch_name = find_patch(&libdrm)?;
    let patch_path = libdrm.join(&patch_name);
    let upstream_text = text_mode(&String::from_utf8(fs::read(libdrm.join(UPSTREAM_TREE))?)?);
    let upstream = read_upstream(&upstream_text)?;
    let patch_text = text_mode(&String::from_utf8_lossy(&fs::read(&patch_path)?));
    let patch = read_patch(&patch_text);
    let tree = files_in_tree(root, listed)?;

    let round_trip = round_trip(&libdrm, &patch_path, &patch.patched, copy)?;
    let applies = git_applies(
        root,
        &["-R", "--check", &format!("--directory={LIBDRM}")],
        &patch_path,
    );
    let problem_if = |found: bool, name: &str| Vec::from_iter(found.then(|| name.to_owned()));
    let problems = [
        (
            "UPSTREAM.tree is not the libdrm-2.4.134 tag tree",
            problem_if(tree_id(&upstream)? != LIBDRM_2_4_134_TREE, UPSTREAM_TREE),
        ),
        (
            "differing from libdrm-2.4.134",
            differing(&libdrm, &upstream, &patch.patched, &round_trip.reverted)?,
        ),
        (
            "files outside upstream and patch",
            tree.iter()
                .filter(|&&name| {
                    !upstream.contains_key(name)
                        && !patch.new_files.contains_key(name)
                        && name != patch_name
                        && name != UPSTREAM_TREE
                })
                .map(|&name| name.to_owned())
                .collect(),
        ),
        (
            "patch new files missing",
            patch
                .new_files
                .keys()
                .filter(|&name| !tree.contains(name))
                .map(|&name| name.to_owned())
                .collect(),
        ),
        (
            "new file modes off the patch",
            wrong_modes(&libdrm, &patch.new_files, &tree)?,
        ),
        (
            "patch does not round-trip",
            problem_if(!(applies && round_trip.holds), &patch_name),
        ),
        (
            "patch has unsupported deletion or rename hunks",
            problem_if(patch.is_unsupported, &patch_name),
        ),
    ];
    Ok(problems
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(problem, mut names)| {
            names.truncate(NAMES_SHOWN);
            (problem, names)
        })
        .collect())
}

fn find_patch(libdrm: &Path) -> Result<String, Box<dyn Error>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(libdrm).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b"0001-") && bytes.ends_with(b".patch") {
            names.push(name.to_string_lossy().into_owned());
        }
    }
    let count = names.len();
    names.pop().filter(|_| count == 1).ok_or_else(|| {
        format!("expected exactly one 0001-*.patch in the libdrm tree, found {count}").into()
    })
}

/// Ends every line with LF as Python's text mode does.
fn text_mode(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn read_upstream(text: &str) -> Result<TreeEntries<'_>, Box<dyn Error>> {
    let mut files = BTreeMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(mode), Some(id), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("{UPSTREAM_TREE} has a line with fewer than three parts").into());
        };
        files.insert(name, (mode, id));
    }
    Ok(files)
}

fn read_patch(text: &str) -> Patch<'_> {
    let mut patch = Patch::default();
    let mut old_path = None;
    let mut new_mode = None;
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            new_mode = None;
        } else if line.starts_with("new file mode ") {
            new_mode = line.split_whitespace().last();
        } else if ["rename from ", "rename to ", "+++ /dev/null"]
            .iter()
            .any(|start| line.starts_with(start))
        {
            patch.is_unsupported = true;
        } else if let Some(path) = line.strip_prefix("--- ") {
            old_path = Some(path.trim());
        } else if let Some(path) = line.strip_prefix("+++ b/") {
            if old_path == Some("/dev/null") {
                patch.new_files.insert(path.trim(), new_mode);
            } else {
                patch.patched.insert(path.trim());
            }
        }
    }
    patch
}

fn files_in_tree<'a>(root: &Path, listed: &[&'a str]) -> Result<BTreeSet<&'a str>, Box<dyn Error>> {
    let mut names = BTreeSet::new();
    for path in listed {
        if fs::symlink_metadata(root.join(path)).is_ok() {
            let name = path
                .strip_prefix(LIBDRM)
                .ok_or_else(|| format!("{path} is not in {LIBDRM}"))?
                .trim_matches('/');
            names.insert(if name.is_empty() { "." } else { name });
        }
    }
    Ok(names)
}

/// Gives the ID of the git tree with these names, modes and IDs.
fn tree_id(entries: &TreeEntries<'_>) -> Result<String, Box<dyn Error>> {
    let mut folders: BTreeMap<&str, TreeEntries<'_>> = BTreeMap::new();
    let mut items = Vec::new();
    for (name, &(mode, id)) in entries {
        let (head, rest) = name.split_once('/').unwrap_or((name, ""));
        if rest.is_empty() {
            items.push((head, mode, id.to_owned()));
        } else {
            folders.entry(head).or_default().insert(rest, (mode, id));
        }
    }
    for (folder, entries) in &folders {
        items.push((folder, FOLDER_MODE, tree_id(entries)?));
    }
    items.sort_by_cached_key(|(name, mode, _)| {
        let end = if *mode == FOLDER_MODE { "/" } else { "" };
        format!("{name}{end}")
    });
    let mut body = Vec::new();
    for (name, mode, id) in items {
        body.extend(format!("{mode} {name}\0").into_bytes());
        body.extend(bytes_from_hex(&id)?);
    }
    Ok(object_id("tree", &body))
}

/// Reads hexadecimal text as Python's `bytes.fromhex` does.
fn bytes_from_hex(text: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let digit = |character: Option<char>| {
        character
            .and_then(|character| character.to_digit(16))
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| format!("{text:?} is no hexadecimal text"))
    };
    let mut characters = text.chars();
    let mut bytes = Vec::new();
    while let Some(character) = characters.next() {
        if !matches!(character, ' ' | '\t'..='\r') {
            bytes.push((digit(Some(character))? << 4) | digit(characters.next())?);
        }
    }
    Ok(bytes)
}

/// Reverts the patch on a copy of the patched files and applies it again.
fn round_trip<'a>(
    libdrm: &Path,
    patch: &Path,
    patched: &BTreeSet<&'a str>,
    copy: &Path,
) -> Result<RoundTrip<'a>, Box<dyn Error>> {
    if let Some(name) = patched.iter().find(|name| leaves_folder(name)) {
        return Err(format!("the patched file {name} is not below the libdrm folder").into());
    }
    fs::create_dir_all(copy)?;
    for name in patched {
        let file = copy.join(name);
        fs::create_dir_all(file.parent().ok_or("a patched file has no name")?)?;
        fs::copy(libdrm.join(name), file)?;
    }
    let includes: Vec<String> = patched
        .iter()
        .map(|name| format!("--include={name}"))
        .collect();
    let includes: Vec<&str> = includes.iter().map(String::as_str).collect();

    let is_reverted = git_applies(copy, &[&["-R"], &includes[..]].concat(), patch);
    let mut reverted = BTreeMap::new();
    if is_reverted {
        for &name in patched {
            reverted.insert(name, blob_entry(&copy.join(name))?);
        }
    }
    let mut holds = git_applies(copy, &includes, patch) && is_reverted;
    if holds {
        for name in patched {
            holds &= fs::read(copy.join(name))? == fs::read(libdrm.join(name))?;
        }
    }
    Ok(RoundTrip { reverted, holds })
}

fn leaves_folder(name: &str) -> bool {
    Path::new(name)
        .components()
        .any(|part| matches!(part, Component::RootDir | Component::ParentDir))
}

/// Tells whether `git apply` succeeds in a folder, without a repository above that folder.
fn git_applies(folder: &Path, options: &[&str], patch: &Path) -> bool {
    git_output(
        Command::new("git")
            .arg("apply")
            .args(options)
            .arg(patch)
            .current_dir(folder)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env("GIT_CEILING_DIRECTORIES", folder.parent().unwrap_or(folder)),
    )
    .is_ok()
}

fn differing(
    libdrm: &Path,
    upstream: &TreeEntries<'_>,
    patched: &BTreeSet<&str>,
    reverted: &BTreeMap<&str, (&'static str, String)>,
) -> Result<Vec<String>, Box<dyn Error>> {
    let mut names = Vec::new();
    for (&name, &(upstream_mode, upstream_id)) in upstream {
        let path = libdrm.join(name);
        let entry = if patched.contains(name) {
            reverted.get(name).cloned()
        } else if fs::symlink_metadata(&path).is_ok() {
            Some(blob_entry(&path)?)
        } else {
            None
        };
        if entry.is_none_or(|(mode, id)| mode != upstream_mode || id != upstream_id) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn wrong_modes(
    libdrm: &Path,
    new_files: &BTreeMap<&str, Option<&str>>,
    tree: &BTreeSet<&str>,
) -> Result<Vec<String>, Box<dyn Error>> {
    let mut names = Vec::new();
    for (&name, mode) in new_files {
        if tree.contains(name) && Some(blob_entry(&libdrm.join(name))?.0) != *mode {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY_BLOB: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

    #[test]
    fn a_folder_sorts_as_if_its_name_ended_in_a_slash() {
        let entries = ["a/b", "a.b"].map(|name| (name, ("100644", EMPTY_BLOB)));
        assert_eq!(
            tree_id(&entries.into()).unwrap(),
            "23f5a34ae47676fb4ce45ce318a2c3c0411c2376"
        );
    }

    #[test]
    fn a_patched_name_cannot_leave_its_folder() {
        for name in ["/a", "../a", "a/../b", "a/.."] {
            assert!(leaves_folder(name), "{name}");
        }
        for name in ["./a", "a/./b", "a..b/c"] {
            assert!(!leaves_folder(name), "{name}");
        }
    }
}
