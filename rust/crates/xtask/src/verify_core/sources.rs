use std::error::Error;
use std::fs::{self, File};
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use super::{Outcome, Record, Verdict, python_bool, python_list, run_text};

pub(crate) const DRIVER: &str = "src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx";
pub(crate) const WINSYS: &str = "src/userspace/mesa-lg1xx/src/gallium/winsys/lg1xx/drm";
pub(crate) const VULKAN: &str = "src/userspace/mesa-lg1xx/src/vulkan/lg1xxv";
pub(crate) const INTEGRATION_PATCH: &str =
    "src/userspace/mesa-integration-patch/MESA-SRC-DIRTY-FULL-20260913.patch";
pub(crate) const KERNEL: &str = "src/kernel/tree-stride2";
pub(crate) const KERNEL_MAIN: &str = "gsgpu_drv.c";
pub(crate) const MESON_OPTIONS: &str =
    "build/trees/mesa-lg1xx-build/meson-info/intro-buildoptions.json";
pub(crate) const MIN_DRIVER_FILES: usize = 35;
pub(crate) const MIN_WINSYS_FILES: usize = 5;
pub(crate) const MIN_VULKAN_FILES: usize = 40;
pub(crate) const MIN_KERNEL_FILES: usize = 100;
const INTEGRATION_PATCH_SHA256: &str =
    "4b0dd794c6ae786762cf68f2a4154295da03d7d8ba876069f5c4c6f6427c923e";

/// Runs gates C1 to C3 in the order of the script.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    [
        ("C1-src-lg1xx", mesa_sources(repo)),
        ("C3-vulkan-not-built", vulkan_not_built(repo)),
        ("C2-kernel-src", Ok(kernel_sources(repo))),
    ]
    .map(|(id, outcome)| Record { id, outcome })
    .into()
}

fn mesa_sources(repo: &Path) -> Outcome {
    let driver = count_files(&repo.join(DRIVER));
    let winsys = count_files(&repo.join(WINSYS));
    let vulkan = count_files(&repo.join(VULKAN));
    let patch = repo.join(INTEGRATION_PATCH);
    let patch_matches = patch.exists() && file_sha256(&patch)? == INTEGRATION_PATCH_SHA256;
    Ok((
        Verdict::pass_if(
            driver >= MIN_DRIVER_FILES
                && winsys >= MIN_WINSYS_FILES
                && patch_matches
                && vulkan >= MIN_VULKAN_FILES,
        ),
        format!(
            "gallium={driver} winsys={winsys} integration-patch-sha={} lg1xxv(Vulkan sources)={vulkan}",
            python_bool(patch_matches)
        ),
    ))
}

fn file_sha256(path: &Path) -> Result<String, Box<dyn Error>> {
    let mut hashed = run_text(Command::new("sha256sum").stdin(File::open(path)?))?;
    if hashed.status != 0 {
        return Err(format!("sha256sum: {}", hashed.stderr.trim()).into());
    }
    hashed.stdout.truncate(64);
    Ok(hashed.stdout)
}

fn vulkan_not_built(repo: &Path) -> Outcome {
    let options: Value = serde_json::from_slice(&fs::read(repo.join(MESON_OPTIONS))?)?;
    let mut drivers = None;
    for option in options.as_array().ok_or("the options are no list")? {
        if option.get("name").ok_or("an option has no name")? == "vulkan-drivers" {
            drivers = Some(option.get("value").ok_or("vulkan-drivers has no value")?);
            break;
        }
    }
    let text = match drivers {
        None => "NOT-FOUND".to_owned(),
        Some(Value::String(driver)) => driver.clone(),
        Some(Value::Array(drivers)) => python_list(
            drivers
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .ok_or("a Vulkan driver is no text")?,
        ),
        Some(_) => return Err("vulkan-drivers is neither a list nor a text".into()),
    };
    Ok((
        Verdict::pass_if(drivers.and_then(Value::as_array).is_some_and(Vec::is_empty)),
        format!("vulkan-drivers={text} (lg1xxv sources present but not built)"),
    ))
}

fn kernel_sources(repo: &Path) -> (Verdict, String) {
    let folder = repo.join(KERNEL);
    let files = count_files(&folder);
    let has_main = folder.join(KERNEL_MAIN).exists();
    (
        Verdict::pass_if(files >= MIN_KERNEL_FILES && has_main),
        format!(
            "tree-stride2 files={files} {KERNEL_MAIN}={}",
            python_bool(has_main)
        ),
    )
}

/// Counts the files below a folder as a walk with Python's `os.walk` does.
fn count_files(folder: &Path) -> usize {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => count_files(&path),
                Ok(kind) if kind.is_symlink() => usize::from(!path.is_dir()),
                _ => 1,
            }
        })
        .sum()
}
