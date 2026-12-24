use std::error::Error;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::{
    Paths, apply_difftest, arena_difftest, cargo, cb_surface_difftest, clear_zs_difftest,
    demo_difftest, detile_difftest, difftest, gen_isa, gen_knobs, gen_nir, libdrm_abi,
    libdrm_difftest, mipgen_difftest, parity, readback_difftest, run_command, srd_difftest,
    state_difftest, state_map_difftest, surface_difftest, texture_difftest, tile_difftest,
    uapi_layout, verify_core_difftest, winsys_difftest,
};

const PROFILE_EDITION: &str = "2024";
const MESA_RUST_VERSION: &str = "1.85";
const MIRI_TOOLCHAIN: &str = "nightly-2026-12-19";

/// Crates Mesa vendors, so a mesa-profile crate may depend on one and meson
/// builds it as a wrap (`RUST_PORT.md` 13.4 and 13.6).
const MESA_VENDED: &[&str] = &[
    "bitflags",
    "elf",
    "hashbrown",
    "indexmap",
    "libc",
    "log",
    "once_cell",
    "paste",
    "proc-macro2",
    "quote",
    "rustc-hash",
    "rustix",
    "syn",
    "thiserror",
    "zerocopy",
];

/// Runs every gate the workspace must pass before a commit.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let ws = &paths.workspace;
    run_command(cargo(ws, None, &["fmt", "--all", "--check"]))?;
    run_command(cargo(
        ws,
        None,
        &clippy_args(&["--workspace", "--all-targets"]),
    ))?;
    // The parity crate is a standalone workspace root, so --all and --workspace
    // do not reach it. Its fmt and clippy run separately on the host. Neither
    // needs the C link, which only the dev env build provides.
    run_command(cargo(
        ws,
        None,
        &["fmt", "--manifest-path", "parity/Cargo.toml", "--check"],
    ))?;
    run_command(cargo(
        ws,
        None,
        &clippy_args(&["--manifest-path", "parity/Cargo.toml", "--all-targets"]),
    ))?;
    run_command(cargo(ws, None, &["test", "--workspace", "--locked"]))?;
    run_command(miri_command(ws))?;
    // The parity crate is a standalone workspace root outside --workspace, so
    // its pure lib tests run here on the host without the C link.
    run_command(cargo(
        ws,
        None,
        &[
            "test",
            "--lib",
            "--manifest-path",
            "parity/Cargo.toml",
            "--locked",
        ],
    ))?;
    // The fuzz crate is a standalone workspace root too, so --all and --workspace
    // do not reach it. Its fmt and clippy run separately on the host, and a build
    // step keeps the targets compiling against the lg1xx-hw API. The cargo fuzz
    // loop needs cargo-fuzz installed, which the build host does not have, so this
    // build is the gate that owns the targets (RUST_PORT.md watch item).
    run_command(cargo(
        ws,
        None,
        &["fmt", "--manifest-path", "fuzz/Cargo.toml", "--check"],
    ))?;
    run_command(cargo(
        ws,
        None,
        &clippy_args(&["--manifest-path", "fuzz/Cargo.toml", "--all-targets"]),
    ))?;
    run_command(cargo(
        ws,
        None,
        &["build", "--manifest-path", "fuzz/Cargo.toml", "--locked"],
    ))?;
    let mut doc = cargo(ws, None, &["doc", "--workspace", "--no-deps", "--locked"]);
    doc.env("RUSTDOCFLAGS", "-D warnings");
    run_command(doc)?;
    let crates = profile_crates(&cargo_metadata(ws)?)?;
    let toolchain = full_version(MESA_RUST_VERSION);
    run_command(profile_cargo(ws, &toolchain, &["test"], &crates))?;
    run_command(profile_cargo(
        ws,
        &toolchain,
        &["check", "--all-targets", "--target", Paths::LOONGARCH],
        &crates,
    ))?;
    run_command(paths.cross_cargo(&clippy_args(&[
        "--workspace",
        "--exclude",
        "xtask",
        "--all-targets",
        "--target",
        Paths::LOONGARCH,
    ])))?;
    run_command(paths.cross_cargo(&[
        "test",
        "--workspace",
        "--exclude",
        "xtask",
        "--locked",
        "--target",
        Paths::LOONGARCH,
    ]))?;
    gen_isa::check(paths)?;
    gen_knobs::check(paths)?;
    gen_nir::run(paths, true)?;
    uapi_layout::run(paths)?;
    libdrm_abi::run(paths)?;
    libdrm_difftest::run(paths)?;
    verify_core_difftest::run(paths)?;
    difftest::run(paths)?;
    srd_difftest::run(paths)?;
    tile_difftest::run(paths)?;
    detile_difftest::run(paths)?;
    cb_surface_difftest::run(paths)?;
    apply_difftest::run(paths)?;
    texture_difftest::run(paths)?;
    surface_difftest::run(paths)?;
    mipgen_difftest::run(paths)?;
    clear_zs_difftest::run(paths)?;
    arena_difftest::run(paths)?;
    readback_difftest::run(paths)?;
    state_difftest::run(paths)?;
    state_map_difftest::run(paths, false)?;
    winsys_difftest::run(paths)?;
    demo_difftest::run(paths, false)?;
    parity::run(paths)
}

fn miri_command(ws: &Path) -> Command {
    let mut miri = cargo(
        ws,
        Some(MIRI_TOOLCHAIN),
        &[
            "miri",
            "test",
            "--locked",
            "--lib",
            "-p",
            "lg1xx-isa",
            "-p",
            "lg1xx-compiler-core",
            "-p",
            "lg1xx-hw",
            "-p",
            "lg1xx-winsys",
            "-p",
            "lg1xx-capi",
            "-p",
            "drm-gsgpu",
            "--",
            "--test-threads=1",
        ],
    );
    miri.env("MIRIFLAGS", "-Zmiri-strict-provenance");
    miri
}

fn clippy_args<'a>(scope: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["clippy", "--locked"];
    args.extend_from_slice(scope);
    args.extend_from_slice(&["--", "-D", "warnings"]);
    args
}

fn cargo_metadata(workspace: &Path) -> Result<Value, Box<dyn Error>> {
    let output = cargo(
        workspace,
        None,
        &["metadata", "--no-deps", "--format-version", "1", "--locked"],
    )
    .output()?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn profile_cargo(
    workspace: &Path,
    toolchain: &str,
    command: &[&str],
    crates: &[String],
) -> Command {
    let mut args = command.to_vec();
    args.extend_from_slice(&["--locked", "--target-dir", "target/msrv"]);
    for name in crates {
        args.extend_from_slice(&["--package", name]);
    }
    let mut command = cargo(workspace, Some(toolchain), &args);
    command.env("RUSTFLAGS", "-D warnings");
    command
}

/// Lists the crates in the mesa profile.
fn profile_crates(metadata: &Value) -> Result<Vec<String>, Box<dyn Error>> {
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages array")?;
    let own_version = full_version(env!("CARGO_PKG_RUST_VERSION"));
    let profile_members: Vec<String> = packages
        .iter()
        .filter(|package| {
            package["rust_version"].as_str().map(full_version) != Some(own_version.clone())
        })
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect();
    let mut profile = Vec::new();
    for package in packages {
        let name = package["name"].as_str().ok_or("package without a name")?;
        let version = full_version(
            package["rust_version"]
                .as_str()
                .ok_or_else(|| format!("{name} sets no rust-version"))?,
        );
        if version == own_version {
            continue;
        }
        if let Some(reason) = profile_rule_broken(package, &version, &profile_members)? {
            return Err(format!("{name} sets rust-version {version} and {reason}").into());
        }
        profile.push(name.to_owned());
    }
    if profile.is_empty() {
        return Err(format!("no crate sets a rust-version other than {own_version}").into());
    }
    Ok(profile)
}

/// Names the first mesa-profile rule a package breaks.
fn profile_rule_broken(
    package: &Value,
    version: &str,
    profile_members: &[String],
) -> Result<Option<String>, Box<dyn Error>> {
    let mesa_version = full_version(MESA_RUST_VERSION);
    if version != mesa_version {
        return Ok(Some(format!("the mesa profile needs {mesa_version}")));
    }
    let targets = package["targets"]
        .as_array()
        .ok_or("package without targets")?;
    let editions = targets
        .iter()
        .map(|target| &target["edition"])
        .chain([&package["edition"]]);
    for edition in editions {
        let edition = edition
            .as_str()
            .ok_or("package or target without an edition")?;
        if edition != PROFILE_EDITION {
            return Ok(Some(format!(
                "builds with edition {edition}, not {PROFILE_EDITION}"
            )));
        }
    }
    let has_outside_dependency = package["dependencies"]
        .as_array()
        .ok_or("package without dependencies")?
        .iter()
        .any(|dependency| {
            let name = dependency["name"].as_str().unwrap_or_default();
            dependency["kind"].is_null()
                && !profile_members.iter().any(|member| member.as_str() == name)
                && !MESA_VENDED.contains(&name)
        });
    if has_outside_dependency {
        return Ok(Some(String::from("has a dependency outside the profile")));
    }
    let has_build_script = targets
        .iter()
        .filter_map(|target| target["kind"].as_array())
        .flatten()
        .any(|kind| kind.as_str() == Some("custom-build"));
    if has_build_script {
        return Ok(Some(String::from("has a build script")));
    }
    let has_features = !package["features"]
        .as_object()
        .ok_or("package without features")?
        .is_empty();
    if has_features {
        return Ok(Some(String::from("has features")));
    }
    Ok(None)
}

fn full_version(version: &str) -> String {
    let mut parts: Vec<&str> = version.split('.').collect();
    parts.resize(3, "0");
    parts.join(".")
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::json;

    use super::*;

    fn package(name: &str, rust_version: Option<&str>, kinds: &[&str]) -> Value {
        json!({
            "name": name,
            "rust_version": rust_version,
            "edition": "2024",
            "targets": [{ "kind": kinds, "edition": "2024" }],
            "features": {},
            "dependencies": [{ "name": "dev-only", "kind": "dev" }],
        })
    }

    fn profile_error(packages: &[Value]) -> String {
        profile_crates(&json!({ "packages": packages }))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn profile_crates_lists_the_crates_off_the_workspace_version() {
        let metadata = json!({ "packages": [
            package("xtask", Some(env!("CARGO_PKG_RUST_VERSION")), &["bin"]),
            package("a", Some("1.85"), &["lib"]),
            package("b", Some("1.85.0"), &["lib"]),
            package("d", Some(&full_version(env!("CARGO_PKG_RUST_VERSION"))), &["lib"]),
        ]});
        let expected = vec!["a".to_owned(), "b".to_owned()];

        let actual = profile_crates(&metadata).unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn profile_crates_rejects_a_rust_version_off_the_mesa_floor() {
        let actual = profile_error(&[package("a", Some("1.88"), &["lib"])]);

        assert_eq!(
            actual,
            "a sets rust-version 1.88.0 and the mesa profile needs 1.85.0"
        );
    }

    /// Maps each Rust crate the driver `meson.build` builds to its dependencies.
    fn meson_graph(meson: &str) -> BTreeMap<String, BTreeSet<String>> {
        let targets: Vec<(&str, &str, &str)> = meson
            .split("\n\n")
            .filter_map(|block| {
                let (target, body) = block.split_once(" = static_library(")?;
                let (_, path) = body.split_once("rust/crates/")?;
                let (name, _) = path.split_once("/src/lib.rs")?;
                Some((target.lines().last()?, name, body))
            })
            .collect();
        let names: BTreeMap<&str, &str> = targets
            .iter()
            .map(|(target, name, _)| (*target, *name))
            .chain([("dep_rustix", "rustix")])
            .collect();
        targets
            .iter()
            .map(|(_, name, body)| {
                let dependencies = body
                    .lines()
                    .filter_map(|line| {
                        let line = line.trim();
                        line.strip_prefix("link_with : [")
                            .or_else(|| line.strip_prefix("dependencies : ["))?
                            .strip_suffix("],")
                    })
                    .flat_map(|list| list.split(", "))
                    .map(|item| (*names.get(item).unwrap_or(&item)).to_owned())
                    .collect();
                ((*name).to_owned(), dependencies)
            })
            .collect()
    }

    #[test]
    fn meson_builds_the_cargo_dependency_graph() {
        let paths = Paths::locate().unwrap();
        let meson = include_str!(
            "../../../../src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx/meson.build"
        );
        let actual = meson_graph(meson);
        assert!(actual.contains_key("lg1xx-capi"), "{:?}", actual.keys());

        let metadata = cargo_metadata(&paths.workspace).unwrap();
        let expected: BTreeMap<String, BTreeSet<String>> = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|package| actual.contains_key(package["name"].as_str().unwrap()))
            .map(|package| {
                let dependencies = package["dependencies"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|dependency| dependency["kind"].is_null())
                    .map(|dependency| dependency["name"].as_str().unwrap().to_owned())
                    .collect();
                (package["name"].as_str().unwrap().to_owned(), dependencies)
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn readme_names_the_miri_toolchain() {
        let readme = include_str!("../../../README.md");
        for expected in [
            format!(
                "rustup toolchain install {MIRI_TOOLCHAIN} --profile minimal --component miri,rust-src"
            ),
            format!("cargo +{MIRI_TOOLCHAIN} miri setup"),
        ] {
            assert!(
                readme.lines().any(|line| line == expected),
                "rust/README.md lacks {expected}"
            );
        }
    }

    #[test]
    fn readme_matches_the_miri_command() {
        let readme = include_str!("../../../README.md").replace("\\\n", "");
        let mut words = readme
            .lines()
            .find(|line| line.starts_with("MIRIFLAGS="))
            .expect("Miri command in rust/README.md")
            .split([' ', '\t'])
            .filter(|word| !word.is_empty());
        let flags = words
            .next()
            .and_then(|word| word.strip_prefix("MIRIFLAGS="))
            .expect("MIRIFLAGS assignment");
        let command = miri_command(Path::new("."));
        let env = ("MIRIFLAGS".as_ref(), Some(flags.as_ref()));
        assert!(command.get_envs().eq([env]));
        assert_eq!(command.get_program(), words.next().expect("cargo"));
        assert!(command.get_args().eq(words));
    }

    #[test]
    fn readme_names_the_mesa_rust_version() {
        let expected = format!(
            "rustup toolchain install {}",
            full_version(MESA_RUST_VERSION)
        );

        let actual = include_str!("../../../README.md").contains(&expected);

        assert!(actual, "rust/README.md lacks {expected}");
    }

    #[test]
    fn setup_sh_pins_the_mesa_rust_toolchain() {
        let setup = include_str!("../../../../build/recipes/dev-env/setup.sh");

        for expected in [
            format!("mesa_rust_toolchain={}", full_version(MESA_RUST_VERSION)),
            format!("mesa_rust_target={}", Paths::LOONGARCH),
        ] {
            assert!(
                setup.lines().any(|line| line == expected),
                "setup.sh lacks {expected}"
            );
        }
    }

    #[test]
    fn capi_uses_the_c_abi_in_meson() {
        let meson = include_str!(
            "../../../../src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx/meson.build"
        );
        let open = "_liblg1xx_capi = static_library(";
        let start = meson.find(open).expect("meson.build names the capi target");
        let close = meson[start..]
            .find("\n)")
            .expect("the capi target block closes");
        let capi_block = &meson[start..][..close + 2];
        assert!(
            capi_block.contains("rust_abi : 'c'"),
            "the meson capi target must use rust_abi : 'c'"
        );
    }

    #[test]
    fn profile_crates_rejects_a_build_script() {
        let actual = profile_error(&[package("a", Some("1.85"), &["lib", "custom-build"])]);

        assert_eq!(actual, "a sets rust-version 1.85.0 and has a build script");
    }

    #[test]
    fn profile_crates_rejects_an_older_edition() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["edition"] = json!("2021");

        let actual = profile_error(&[crate_a]);

        assert_eq!(
            actual,
            "a sets rust-version 1.85.0 and builds with edition 2021, not 2024"
        );
    }

    #[test]
    fn profile_crates_rejects_an_older_target_edition() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["targets"][0]["edition"] = json!("2021");

        let actual = profile_error(&[crate_a]);

        assert_eq!(
            actual,
            "a sets rust-version 1.85.0 and builds with edition 2021, not 2024"
        );
    }

    #[test]
    fn profile_crates_rejects_features() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["features"] = json!({ "extra": [] });

        let actual = profile_error(&[crate_a]);

        assert_eq!(actual, "a sets rust-version 1.85.0 and has features");
    }

    #[test]
    fn profile_crates_rejects_an_external_dependency() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["dependencies"] = json!([{ "name": "serde_json", "kind": null }]);

        let actual = profile_error(&[crate_a]);

        assert_eq!(
            actual,
            "a sets rust-version 1.85.0 and has a dependency outside the profile"
        );
    }

    #[test]
    fn profile_crates_rejects_a_dependency_on_an_out_of_tree_crate() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["dependencies"] = json!([{ "name": "drm-gsgpu", "kind": null }]);
        let out_of_tree = package(
            "drm-gsgpu",
            Some(env!("CARGO_PKG_RUST_VERSION")),
            &["cdylib"],
        );

        let actual = profile_error(&[crate_a, out_of_tree]);

        assert_eq!(
            actual,
            "a sets rust-version 1.85.0 and has a dependency outside the profile"
        );
    }

    #[test]
    fn profile_crates_allows_a_dependency_on_a_profile_crate() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["dependencies"] = json!([{ "name": "lg1xx-isa", "kind": null }]);
        let metadata = json!({ "packages": [
            package("xtask", Some(env!("CARGO_PKG_RUST_VERSION")), &["bin"]),
            crate_a,
            package("lg1xx-isa", Some("1.85"), &["lib"]),
        ]});

        let actual = profile_crates(&metadata).unwrap();

        assert_eq!(actual, vec!["a".to_owned(), "lg1xx-isa".to_owned()]);
    }

    /// A mesa-profile crate may depend on a crate Mesa vendors, so `rustix`
    /// passes the dependency rule. Negative control: dropping the
    /// `MESA_VENDED.contains` exclusion in `profile_rule_broken` fails this.
    #[test]
    fn profile_crates_allows_a_vendored_dependency() {
        let mut crate_a = package("a", Some("1.85"), &["lib"]);
        crate_a["dependencies"] = json!([{ "name": "rustix", "kind": null }]);
        let metadata = json!({ "packages": [
            package("xtask", Some(env!("CARGO_PKG_RUST_VERSION")), &["bin"]),
            crate_a,
        ]});

        let actual = profile_crates(&metadata).unwrap();

        assert_eq!(actual, vec!["a".to_owned()]);
    }

    #[test]
    fn profile_crates_rejects_a_crate_without_rust_version() {
        let actual = profile_error(&[package("c", None, &["lib"])]);

        assert_eq!(actual, "c sets no rust-version");
    }

    #[test]
    fn profile_crates_rejects_an_empty_profile() {
        let actual = profile_error(&[package(
            "xtask",
            Some(env!("CARGO_PKG_RUST_VERSION")),
            &["bin"],
        )]);

        assert!(actual.starts_with("no crate sets a rust-version other than"));
    }
}
