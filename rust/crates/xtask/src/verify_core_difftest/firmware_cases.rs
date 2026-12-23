use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::cases::Expected::{Fails, Raises};
use super::cases::{ALL_PASS, Case, Verdicts, case, step_case};
use super::fixture::{Entry, isolated_git, isolated_git_command};
use crate::verify_core::firmware::FIRMWARE;
use crate::verify_core::git_output;

const CP_FIRMWARE: &str = "firmware/lg100_cp.bin";
const LICENSE_TEXT: &str = "firmware/LOONGGPU-firmware-EULA.txt";
const EXTRA: &str = "firmware/extra";
const NO_OBJECT: &str = "1111111111111111111111111111111111111111";
const FAILS: Verdicts = &[("G1", Fails)];
const RAISES: Verdicts = &[("G1", Raises)];

/// Lists the cases for the firmware folder and its git index.
pub(super) fn all() -> Vec<Case> {
    let mut cases = changed_files();
    cases.extend(extra_files());
    cases.extend(modes());
    cases.extend(index_entries());
    cases.extend(unreadable());
    cases
}

fn changed_files() -> Vec<Case> {
    vec![
        step_case("firmware: changed in the working tree", FAILS, |root| {
            Ok(fs::write(root.join(CP_FIRMWARE), "other")?)
        }),
        step_case("firmware: changed in the index", FAILS, |root| {
            let path = root.join(CP_FIRMWARE);
            let original = fs::read(&path)?;
            fs::write(&path, "other")?;
            isolated_git(root, &["add", CP_FIRMWARE])?;
            Ok(fs::write(path, original)?)
        }),
        step_case("firmware: deleted in the working tree", FAILS, |root| {
            Ok(fs::remove_file(root.join(CP_FIRMWARE))?)
        }),
        step_case("firmware: removed from the index", FAILS, |root| {
            isolated_git(root, &["rm", "-q", "--cached", CP_FIRMWARE]).map(drop)
        }),
        case("firmware: two files changed", FAILS, |fixture| {
            for name in [CP_FIRMWARE, LICENSE_TEXT] {
                fixture.set(name, Entry::File(b"other".to_vec()))?;
            }
            Ok(())
        }),
    ]
}

fn extra_files() -> Vec<Case> {
    vec![
        step_case("firmware: extra file, untracked", FAILS, |root| {
            Ok(fs::write(root.join(EXTRA), "")?)
        }),
        case("firmware: extra file, ignored", ALL_PASS, |fixture| {
            fixture.set(".gitignore", Entry::File(b"extra\n".to_vec()))?;
            fixture.set(EXTRA, Entry::File(Vec::new()))
        }),
        case("firmware: extra file, tracked", FAILS, |fixture| {
            fixture.set(EXTRA, Entry::File(Vec::new()))
        }),
        step_case("firmware: extra file, tracked and deleted", FAILS, |root| {
            fs::write(root.join(EXTRA), "")?;
            isolated_git(root, &["add", EXTRA])?;
            Ok(fs::remove_file(root.join(EXTRA))?)
        }),
    ]
}

fn modes() -> Vec<Case> {
    vec![
        step_case("firmware: executable in the working tree", FAILS, |root| {
            let mode = fs::Permissions::from_mode(0o755);
            Ok(fs::set_permissions(root.join(CP_FIRMWARE), mode)?)
        }),
        step_case("firmware: executable in the index", FAILS, |root| {
            isolated_git(root, &["update-index", "--chmod=+x", CP_FIRMWARE]).map(drop)
        }),
        case("firmware: executable for the group", ALL_PASS, |fixture| {
            let contents = fs::read(fixture.repo.join(CP_FIRMWARE))?;
            fixture.set(CP_FIRMWARE, Entry::Program(contents, 0o654))
        }),
        case("firmware: link to a copy", FAILS, |fixture| {
            let contents = fs::read(fixture.repo.join(CP_FIRMWARE))?;
            fixture.set("copy.bin", Entry::File(contents))?;
            fixture.set(CP_FIRMWARE, Entry::Link("../copy.bin"))
        }),
    ]
}

fn index_entries() -> Vec<Case> {
    vec![
        step_case("firmware: unmerged in the index", FAILS, |root| {
            let right = isolated_git(root, &["rev-parse", &format!(":{CP_FIRMWARE}")])?;
            let wrong = isolated_git(root, &["rev-parse", &format!(":{LICENSE_TEXT}")])?;
            let entries = root.join("index-entries");
            fs::write(
                &entries,
                format!(
                    "0 {NO_OBJECT}\t{CP_FIRMWARE}\n100644 {} 1\t{CP_FIRMWARE}\n100644 {} 3\t{CP_FIRMWARE}\n",
                    right.trim_end(),
                    wrong.trim_end()
                ),
            )?;
            git_output(
                isolated_git_command(root)
                    .args(["update-index", "--index-info"])
                    .stdin(File::open(entries)?),
            )
            .map(drop)
        }),
        step_case("firmware: submodule in the index", RAISES, |root| {
            let entry = format!("160000,{NO_OBJECT},firmware/module");
            isolated_git(root, &["update-index", "--add", "--cacheinfo", &entry]).map(drop)
        }),
    ]
}

fn unreadable() -> Vec<Case> {
    vec![
        case("firmware: broken link", RAISES, |fixture| {
            fixture.set(CP_FIRMWARE, Entry::Link("nothing"))
        }),
        step_case("firmware: link target not UTF-8", RAISES, |root| {
            let path = root.join(CP_FIRMWARE);
            let name = OsStr::from_bytes(b"\xff");
            fs::rename(&path, root.join(name))?;
            Ok(symlink(Path::new("..").join(name), path)?)
        }),
        step_case("firmware: extra file, name not UTF-8", RAISES, |root| {
            let name = OsStr::from_bytes(b"\xff");
            Ok(fs::write(root.join(FIRMWARE).join(name), "")?)
        }),
        step_case("firmware: nested repository", RAISES, |root| {
            isolated_git(root, &["init", "-q", "--template=", "firmware/nested"]).map(drop)
        }),
        step_case("firmware: repository missing", RAISES, |root| {
            let repository = root.join(".git");
            fs::remove_dir_all(&repository)?;
            Ok(fs::write(repository, "gitdir: /nothing\n")?)
        }),
        step_case("firmware: folder missing", RAISES, |root| {
            Ok(fs::remove_dir_all(root.join(FIRMWARE))?)
        }),
    ]
}
