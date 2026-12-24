#![forbid(unsafe_code)]

mod apply_difftest;
mod arena_difftest;
mod cb_surface_difftest;
mod ci;
mod clear_zs_difftest;
mod closed_files;
mod demo_difftest;
mod detile_difftest;
mod difftest;
mod gen_isa;
mod gen_knobs;
mod gen_nir;
mod header_scan;
mod libdrm_abi;
mod libdrm_difftest;
mod mesa_flags;
mod mipgen_difftest;
mod nir_layout;
mod parity;
mod readback_difftest;
mod srd_difftest;
mod state_difftest;
mod state_map_difftest;
mod surface_difftest;
mod texture_difftest;
mod tile_difftest;
mod uapi_layout;
mod verify_core;
mod verify_core_difftest;
mod winsys_difftest;

use std::env;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const HOST_CC: &str = "cc";
const HOST_NM: &str = "nm";

#[derive(Debug)]
struct Paths {
    workspace: PathBuf,
    repo: PathBuf,
}

impl Paths {
    const DEV_ENV: &'static str = "build/env";
    const DEV_ENV_BIN: &'static str = "bin";
    const SYSROOT: &'static str = "sysroot";
    const CROSS_PREFIX: &'static str = "loongarch64-linux-gnu-";
    const CROSS_GCC: &'static str = "gcc";
    const CROSS_GXX: &'static str = "g++";
    const QEMU: &'static str = "qemu-loongarch64";
    const CROSS_NM: &'static str = "nm";
    const LOONGARCH: &'static str = "loongarch64-unknown-linux-gnu";

    fn locate() -> Result<Self, Box<dyn Error>> {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest_dir
            .ancestors()
            .nth(2)
            .ok_or("xtask is not inside rust/crates")?;
        let repo = workspace.parent().ok_or("rust/ has no parent")?;
        Ok(Self {
            workspace: workspace.to_path_buf(),
            repo: repo.to_path_buf(),
        })
    }

    /// The dev env `LoongArch` cross tool wrapper for `name`, such as `gcc` or `nm`.
    fn cross_tool(&self, name: &str) -> PathBuf {
        self.repo
            .join(Self::DEV_ENV)
            .join(Self::DEV_ENV_BIN)
            .join(format!("{}{name}", Self::CROSS_PREFIX))
    }

    fn cross_gcc(&self) -> PathBuf {
        self.cross_tool(Self::CROSS_GCC)
    }

    fn sysroot(&self) -> PathBuf {
        self.repo.join(Self::DEV_ENV).join(Self::SYSROOT)
    }

    /// Builds a command that runs a `LoongArch` binary under `QEMU` against the dev env sysroot.
    fn qemu_command(&self, bin: &Path) -> Command {
        let mut command = Command::new(Self::QEMU);
        command.arg("-L").arg(self.sysroot()).arg(bin);
        command
    }

    /// Builds a cargo command for the `LoongArch` target.
    fn cross_cargo(&self, args: &[&str]) -> Command {
        let mut command = cargo(&self.workspace, None, args);
        command
            .env(target_env(Self::LOONGARCH, "LINKER"), self.cross_gcc())
            .env(target_env(Self::LOONGARCH, "RUNNER"), Self::QEMU)
            .env("QEMU_LD_PREFIX", self.sysroot());
        command
    }

    /// Runs an xtask command built for `LoongArch` and returns its stdout.
    fn cross_xtask(&self, name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
        capture_stdout(self.cross_cargo(&[
            "run",
            "--quiet",
            "--locked",
            "--package",
            "xtask",
            "--target",
            Self::LOONGARCH,
            "--",
            name,
        ]))
    }
}

fn cargo(workspace: &Path, toolchain: Option<&str>, args: &[&str]) -> Command {
    let mut command = Command::new("cargo");
    if let Some(toolchain) = toolchain {
        command.arg(format!("+{toolchain}"));
    }
    command.current_dir(workspace).args(args);
    command
}

fn target_env(triple: &str, key: &str) -> String {
    format!(
        "CARGO_TARGET_{}_{key}",
        triple.to_uppercase().replace(['-', '.'], "_")
    )
}

/// Runs a command with inherited stdio.
fn run_command(mut command: Command) -> Result<(), Box<dyn Error>> {
    command.stdin(Stdio::inherit()).stdout(Stdio::inherit());
    capture_stdout(command).map(drop)
}

/// Runs a command with inherited stderr and returns its stdout.
fn capture_stdout(mut command: Command) -> Result<Vec<u8>, Box<dyn Error>> {
    eprintln!("== {command:?}");
    let output = command.stderr(Stdio::inherit()).output()?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!("{command:?} exited with {}", output.status).into())
    }
}

fn main() -> ExitCode {
    let result = Paths::locate().and_then(|paths| match env::args().nth(1).as_deref() {
        Some("ci") => ci::run(&paths),
        Some("encoder-difftest") => difftest::run(&paths),
        Some("srd-difftest") => srd_difftest::run(&paths),
        Some("tile-difftest") => tile_difftest::run(&paths),
        Some("detile-difftest") => detile_difftest::run(&paths),
        Some("cb-surface-difftest") => cb_surface_difftest::run(&paths),
        Some("apply-difftest") => apply_difftest::run(&paths),
        Some("texture-difftest") => texture_difftest::run(&paths),
        Some("surface-difftest") => surface_difftest::run(&paths),
        Some("mipgen-difftest") => mipgen_difftest::run(&paths),
        Some("clear-zs-difftest") => clear_zs_difftest::run(&paths),
        Some("arena-difftest") => arena_difftest::run(&paths),
        Some("readback-difftest") => readback_difftest::run(&paths),
        Some("readback-source") => readback_difftest::print_source(),
        Some("state-difftest") => state_difftest::run(&paths),
        Some("state-map-difftest") => {
            state_map_difftest::run(&paths, env::args().nth(2).as_deref() == Some("host"))
        }
        Some("winsys-difftest") => winsys_difftest::run(&paths),
        Some("demo-difftest") => {
            demo_difftest::run(&paths, env::args().nth(2).as_deref() == Some("host"))
        }
        Some("parity-corpus") => parity::run(&paths),
        Some("corpus-capture") => parity::capture(&paths),
        Some("uapi-layout") => uapi_layout::run(&paths),
        Some("uapi-facts") => uapi_layout::print_facts(),
        Some("libdrm-abi") => libdrm_abi::run(&paths),
        Some("libdrm-difftest") => libdrm_difftest::run(&paths),
        Some("libdrm-facts") => libdrm_abi::print_facts(),
        Some("verify-core") => {
            verify_core::run(&paths, &env::args().skip(2).collect::<Vec<_>>())
        }
        Some("verify-core-difftest") => verify_core_difftest::run(&paths),
        Some("gen-isa") => gen_isa::run(&paths, env::args().nth(2).as_deref() == Some("--check")),
        Some("gen-knobs") => {
            gen_knobs::run(&paths, env::args().nth(2).as_deref() == Some("--check"))
        }
        Some("gen-nir") => gen_nir::run(&paths, env::args().nth(2).as_deref() == Some("--check")),
        _ => Err(
            "usage: cargo xtask <ci | encoder-difftest | srd-difftest | tile-difftest | \
             detile-difftest | cb-surface-difftest | apply-difftest | texture-difftest | \
             surface-difftest | mipgen-difftest | clear-zs-difftest | arena-difftest | \
             readback-difftest | state-difftest | state-map-difftest [host] | \
             winsys-difftest | demo-difftest [host] | parity-corpus | corpus-capture | uapi-layout | \
             libdrm-abi | libdrm-difftest | verify-core [gate ID ...] | verify-core-difftest | \
             gen-isa [--check] | \
             gen-knobs [--check] | gen-nir [--check]> \
             (uapi-facts, libdrm-facts and readback-source are internal)"
                .into(),
        ),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xtask: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Paths, target_env};
    use crate::parity::{MESA_BUILD, MESA_SRC};
    use crate::verify_core::{dev_env, sources, toolchain};
    use crate::winsys_difftest::OVERLAY_DIR;

    const SETUP_SH: &str = include_str!("../../../../build/recipes/dev-env/setup.sh");
    const RUST_TOOLCHAIN: &str = include_str!("../../../rust-toolchain.toml");
    const WORKSPACE_TOML: &str = include_str!("../../../Cargo.toml");
    const PARITY_TOML: &str = include_str!("../../../parity/Cargo.toml");
    const FUZZ_TOML: &str = include_str!("../../../fuzz/Cargo.toml");

    #[test]
    fn dev_env_paths_match_setup_sh() {
        let expected_lines = [
            format!("env_dir=\"$repo/{}\"", Paths::DEV_ENV),
            format!("sysroot=\"$env_dir/{}\"", Paths::SYSROOT),
            format!(
                "cross_prefix=\"$env_dir/{}/{}\"",
                Paths::DEV_ENV_BIN,
                Paths::CROSS_PREFIX
            ),
            "trees=\"$repo/build/trees\"".to_string(),
            format!("mesa_overlay=\"$repo/{OVERLAY_DIR}\""),
            format!(
                "mesa_src=\"$trees/{}\"",
                MESA_SRC.strip_prefix("build/trees/").unwrap()
            ),
            format!(
                "mesa_build=\"$trees/{}\"",
                MESA_BUILD.strip_prefix("build/trees/").unwrap()
            ),
        ];

        let lines: Vec<&str> = SETUP_SH.lines().map(str::trim).collect();
        let wraps = |wanted: &str| {
            lines
                .iter()
                .filter_map(|line| line.strip_prefix("for tool in "))
                .filter_map(|tools| tools.strip_suffix("; do"))
                .any(|tools| tools.split(' ').any(|tool| tool == wanted))
        };

        for expected in &expected_lines {
            assert!(
                lines.contains(&expected.as_str()),
                "setup.sh lacks {expected}"
            );
        }
        for tool in [Paths::CROSS_GCC, Paths::CROSS_GXX, Paths::CROSS_NM] {
            assert!(wraps(tool), "setup.sh does not wrap {tool}");
        }
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("local name=\"$cross_prefix$1\"")),
            "write_wrapper does not name wrappers from cross_prefix"
        );
    }

    #[test]
    fn verify_core_paths_match_the_dev_env() {
        let env = Paths::DEV_ENV;
        let bin = format!("{env}/{}", Paths::DEV_ENV_BIN);

        assert_eq!(toolchain::TBLGEN, format!("{bin}/llvm-tblgen"));
        assert_eq!(toolchain::SYSROOT, format!("{env}/{}", Paths::SYSROOT));
        assert_eq!(
            toolchain::CROSS_GCC,
            format!("{bin}/{}{}", Paths::CROSS_PREFIX, Paths::CROSS_GCC)
        );
        assert_eq!(
            sources::MESON_OPTIONS,
            format!("{MESA_BUILD}/meson-info/intro-buildoptions.json")
        );
        assert_eq!(dev_env::SETUP_DIGEST, format!("{env}/.setup.sha256"));
    }

    #[test]
    fn loongarch_target_matches_rust_toolchain_toml() {
        let expected = format!("targets = [\"{}\"]", Paths::LOONGARCH);

        let actual = RUST_TOOLCHAIN.lines().any(|line| line.trim() == expected);

        assert!(actual, "rust-toolchain.toml lacks {expected}");
    }

    #[test]
    fn toolchain_channel_matches_workspace_rust_version() {
        let expected = env!("CARGO_PKG_RUST_VERSION");

        let channel = RUST_TOOLCHAIN
            .lines()
            .find_map(|line| line.trim().strip_prefix("channel = "))
            .map(|value| value.trim_matches('"'));
        let actual = channel
            .and_then(|version| version.rsplit_once('.'))
            .map(|(major_minor, _)| major_minor);

        assert_eq!(
            actual,
            Some(expected),
            "rust-toolchain.toml channel {channel:?}"
        );
    }

    #[test]
    fn xtask_rust_version_matches_workspace_rust_version() {
        let expected = env!("CARGO_PKG_RUST_VERSION");
        let workspace_rust_version =
            cargo_toml_field(WORKSPACE_TOML, "[workspace.package]", "rust-version");

        assert_eq!(
            workspace_rust_version.as_deref(),
            Some(expected),
            "rust/Cargo.toml [workspace.package] rust-version {workspace_rust_version:?} differs from xtask's {expected:?}"
        );
    }

    /// Reads the value of one `field` key inside the given `[section]` of a
    /// Cargo.toml, ignoring the spacing around `=`, or `None` when the section
    /// or field is absent.
    fn cargo_toml_field(toml: &str, section: &str, field: &str) -> Option<String> {
        let mut in_section = false;
        for line in toml.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_section = trimmed == section;
                continue;
            }
            if !in_section {
                continue;
            }
            if let Some((key, value)) = trimmed.split_once('=')
                && key.trim() == field
            {
                return Some(value.trim().trim_matches('"').to_string());
            }
        }
        None
    }

    #[test]
    fn parity_cargo_toml_matches_workspace_package_metadata() {
        // parity is a standalone workspace root, so it cannot inherit
        // [workspace.package] and copies the metadata instead. This pins the
        // copies to the workspace so a bump here fails until parity follows.
        for field in ["edition", "rust-version", "license", "repository"] {
            let workspace = cargo_toml_field(WORKSPACE_TOML, "[workspace.package]", field);
            let parity = cargo_toml_field(PARITY_TOML, "[package]", field);
            assert!(
                workspace.is_some(),
                "rust/Cargo.toml [workspace.package] lacks {field}, the pin cannot compare"
            );
            assert_eq!(
                parity, workspace,
                "parity/Cargo.toml {field} {parity:?} differs from the workspace {workspace:?}"
            );
        }
    }

    #[test]
    fn fuzz_cargo_toml_matches_workspace_package_metadata() {
        // fuzz is a standalone workspace root like parity, so it cannot inherit
        // [workspace.package] and copies the metadata instead. This pins the copies
        // to the workspace so a bump here fails until fuzz follows.
        for field in ["edition", "rust-version", "license", "repository"] {
            let workspace = cargo_toml_field(WORKSPACE_TOML, "[workspace.package]", field);
            let fuzz = cargo_toml_field(FUZZ_TOML, "[package]", field);
            assert!(
                workspace.is_some(),
                "rust/Cargo.toml [workspace.package] lacks {field}, the pin cannot compare"
            );
            assert_eq!(
                fuzz, workspace,
                "fuzz/Cargo.toml {field} {fuzz:?} differs from the workspace {workspace:?}"
            );
        }
    }

    #[test]
    fn target_env_follows_the_cargo_config_naming() {
        let actual = target_env("loongarch64-unknown-linux-gnu", "LINKER");

        assert_eq!(actual, "CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_LINKER");
    }
}
