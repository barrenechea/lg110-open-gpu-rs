use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{Outcome, Record, Verdict, git, python_list, split_git_list};
use crate::gen_isa::sha256_hex;

pub(crate) const FIRMWARE: &str = "firmware";
// The data files of Loongson's firmware-loongson-graphics 1.0.2-lnd25.1 loong64 package, whose
// sha256 is a04f0166df9d9849917b0281b88b90439cf64d7c2e2a5949b45ac46106253453.
pub(crate) const PACKAGE: [(&str, &str); 4] = [
    (
        "lg100_cp.bin",
        "026f8de8bf47e8d539b0e2b30b01186961c6d4cc24a49e264f240f61a003031a",
    ),
    (
        "lg200_cp.bin",
        "cd48796484ae3ff2f31c858eb16191b2df414b21e2898cb0a2dab3b504a00ad5",
    ),
    (
        "LOONGGPU-firmware-EULA.txt",
        "67c75fec135d107170b6f0b798d908a9c356c803f77f9e79465df50d9b4eb26a",
    ),
    (
        "changelog.Debian.gz",
        "b7cbcff1f4e2fd6e142f4fda25439c832dec5cc7ffdfc106be49b6798ec56857",
    ),
];

#[derive(Debug)]
struct FileState {
    mode: String,
    sha256: String,
}

type FileStates = BTreeMap<String, Option<FileState>>;

/// Runs gate G1.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    vec![Record {
        id: "G1-cp-firmware",
        outcome: cp_firmware(&repo.join(FIRMWARE)),
    }]
}

fn cp_firmware(folder: &Path) -> Outcome {
    let working_tree = working_tree_states(folder)?;
    let index = index_states(folder)?;
    let off_tree = off_package(&working_tree);
    let off_index = off_package(&index);
    Ok((
        Verdict::pass_if(off_tree.is_empty() && off_index.is_empty()),
        format!(
            "firmware/ holds the data files of firmware-loongson-graphics byte for byte, off in the working tree={} in the index={}",
            python_list(off_tree),
            python_list(off_index)
        ),
    ))
}

fn working_tree_states(folder: &Path) -> Result<FileStates, Box<dyn Error>> {
    let listed = git(
        folder,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ],
    )?;
    let mut states = FileStates::new();
    for name in split_git_list(&listed)? {
        let state = file_state(&folder.join(name))?;
        states.insert(name.to_owned(), state);
    }
    Ok(states)
}

/// Reads the git mode and the sha256 of a file, or nothing when the file is gone.
fn file_state(path: &Path) -> Result<Option<FileState>, Box<dyn Error>> {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return Ok(None);
    };
    let mode = if metadata.is_symlink() {
        if fs::read_link(path)?.to_str().is_none() {
            return Err("a link target is not UTF-8".into());
        }
        "120000"
    } else if metadata.permissions().mode() & 0o100 != 0 {
        "100755"
    } else {
        "100644"
    };
    Ok(Some(FileState {
        mode: mode.to_owned(),
        sha256: sha256_hex(&fs::read(path)?),
    }))
}

fn index_states(folder: &Path) -> Result<FileStates, Box<dyn Error>> {
    let listed = git(folder, &["ls-files", "-z", "--stage", "--", "."])?;
    let mut states = FileStates::new();
    for entry in split_git_list(&listed)? {
        let (info, name) = entry.split_once('\t').ok_or("an index entry has no name")?;
        let mut words = info.split_whitespace();
        let mode = words.next().ok_or("an index entry has no mode")?;
        let blob = words.next().ok_or("an index entry has no blob")?;
        let state = FileState {
            mode: mode.to_owned(),
            sha256: sha256_hex(&git(folder, &["cat-file", "blob", blob])?),
        };
        states.insert(name.to_owned(), Some(state));
    }
    Ok(states)
}

/// Lists the names that are missing, changed or not in the package.
fn off_package(states: &FileStates) -> BTreeSet<&str> {
    states
        .keys()
        .map(String::as_str)
        .chain(PACKAGE.map(|(name, _)| name))
        .filter(|name| {
            let pinned = PACKAGE.iter().find(|(file, _)| file == name);
            let state = states.get(*name).and_then(Option::as_ref);
            !pinned.zip(state).is_some_and(|((_, sha256), state)| {
                state.mode == "100644" && state.sha256 == *sha256
            })
        })
        .collect()
}
