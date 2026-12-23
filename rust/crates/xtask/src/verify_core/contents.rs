use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{Outcome, Record, Verdict, python_bool, python_list, walk_files};
use crate::parity::MESA_BUILD;

pub(crate) const TOOLS: &str = "build/tools";
pub(crate) const TOOL_NAMES: [&str; 8] = [
    "isa/x86bench/setup.sh",
    "isa/cf_gate",
    "isa/fuzz_diff",
    "isa/m2i",
    "isa/n1_glsl",
    "isa/lg1xx_encoder.c",
    "drm/install-so.sh",
    "drm/tile_model.py",
];
pub(crate) const CONFIGURED_FILES: [&str; 2] = ["build.ninja", "meson-private/coredata.dat"];
pub(crate) const COMPILE_COMMANDS: &str = "compile_commands.json";
pub(crate) const OPT_PATCHES: &str = "build/recipes/build-recipes/opt/patches";
pub(crate) const DECOMPILED: &str = "truth/knowledge/decompiled/new";
pub(crate) const MIN_DECOMPILED_FILES: usize = 10_001;
pub(crate) const DDX: &str = "bridge/ddx/vendor-src";
const NOTICE_NAMES: [&str; 4] = ["copying", "license", "readme.md", "readme"];
pub(crate) const VENDOR_KERNEL: &str = "vendor/kernel-gpl/loonggpu-1.0.2";
pub(crate) const MIN_VENDOR_KERNEL_FILES: usize = 200;

/// Runs gates G2 to G7.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    [
        ("G2-dev-toolchain", Ok(dev_tools(repo))),
        ("G3-cross-buildtree", mesa_build(&repo.join(MESA_BUILD))),
        ("G4-build-recipes", Ok(build_recipes(repo))),
        ("G5-decompiled-corpus", Ok(decompiled_corpus(repo))),
        ("G6-ddx-attribution", Ok(ddx_attribution(repo))),
        ("G7-vendor-kernel-gpl", Ok(vendor_kernel(repo))),
    ]
    .map(|(id, outcome)| Record { id, outcome })
    .into()
}

fn dev_tools(repo: &Path) -> (Verdict, String) {
    let folder = repo.join(TOOLS);
    if !folder.is_dir() {
        return (
            Verdict::Skip,
            format!("{TOOLS} not in the public export, provide it to run this gate"),
        );
    }
    let missing: Vec<&str> = TOOL_NAMES
        .into_iter()
        .filter(|name| !folder.join(name).exists())
        .collect();
    let present = format!(
        "{}/{} present",
        TOOL_NAMES.len() - missing.len(),
        TOOL_NAMES.len()
    );
    if missing.is_empty() {
        (Verdict::Pass, present)
    } else {
        (
            Verdict::Fail,
            format!("{present} missing={}", python_list(missing)),
        )
    }
}

fn mesa_build(folder: &Path) -> Outcome {
    let configured = CONFIGURED_FILES
        .iter()
        .all(|file| folder.join(file).exists());
    let commands = folder.join(COMPILE_COMMANDS);
    let mut units = 0;
    if commands.exists() {
        let commands: Value = serde_json::from_slice(&fs::read(commands)?)?;
        for command in commands
            .as_array()
            .ok_or("the compile commands are no list")?
        {
            let command = command
                .as_object()
                .ok_or("a compile command is no object")?;
            if let Some(file) = command.get("file") {
                let file = file.as_str().ok_or("a compiled file is no text")?;
                units += usize::from(file.contains("drivers/lg1xx"));
            }
        }
    }
    Ok((
        Verdict::pass_if(configured && units > 0),
        format!(
            "configured={} lg1xx compile units={units}",
            python_bool(configured)
        ),
    ))
}

fn build_recipes(repo: &Path) -> (Verdict, String) {
    let patches = walk_files(&repo.join(OPT_PATCHES)).len();
    (
        Verdict::pass_if(patches > 0),
        format!("OPT patches={patches}"),
    )
}

fn decompiled_corpus(repo: &Path) -> (Verdict, String) {
    let folder = repo.join(DECOMPILED);
    if !folder.is_dir() {
        return (
            Verdict::Skip,
            format!(
                "{DECOMPILED} is derived from closed binaries and not in the public export, provide it to run this gate"
            ),
        );
    }
    let files = walk_files(&folder)
        .iter()
        .filter(|file| file.as_os_str().as_encoded_bytes().ends_with(b".c"))
        .count();
    (
        Verdict::pass_if(files >= MIN_DECOMPILED_FILES),
        format!("decompiled .c = {files}"),
    )
}

fn ddx_attribution(repo: &Path) -> (Verdict, String) {
    let folder = repo.join(DDX);
    let has_notice = walk_files(&folder)
        .iter()
        .filter_map(|file| file.file_name())
        .any(|name| {
            NOTICE_NAMES
                .iter()
                .any(|notice| name.eq_ignore_ascii_case(notice))
        });
    (
        if has_notice {
            Verdict::Pass
        } else {
            Verdict::Warn
        },
        format!(
            "xf86-video-loongson (public MIT) present={} licence/notice files={}",
            python_bool(folder.is_dir()),
            python_bool(has_notice)
        ),
    )
}

fn vendor_kernel(repo: &Path) -> (Verdict, String) {
    let files = walk_files(&repo.join(VENDOR_KERNEL)).len();
    (
        Verdict::pass_if(files >= MIN_VENDOR_KERNEL_FILES),
        format!("GPL kernel sources: {files} files (readable and portable)"),
    )
}
