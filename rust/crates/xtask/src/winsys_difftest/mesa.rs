use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::{
    ARENA_SHIM, CAPI_INCLUDE_DIR, CAPI_TARGET, OVERLAY_DIR, READBACK_SHIM, SHIM, STATE_MAP_SHIM,
    STATE_SHIM, SURFACE_SHIM, TEXTURE_SHIM, Target, WINSYS_DIR, device_info,
};
use crate::parity::{DRV_DIR, MESA_BUILD, MESA_SRC};
use crate::{Paths, capture_stdout};

const HEADERS: [(&str, &str); 4] = [
    (WINSYS_DIR, device_info::WINSYS),
    (WINSYS_DIR, device_info::FIELDS),
    (WINSYS_DIR, "lg1xx_vamgr.h"),
    ("include", "drm-uapi/loonggpu_drm.h"),
];

pub(crate) fn archive(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    let build = paths.repo.join(MESA_BUILD);
    let lib = build.join(DRV_DIR).join(format!("lib{CAPI_TARGET}.a"));
    let marker = paths.repo.join(Paths::DEV_ENV).join(".setup.sha256");
    for file in [&marker, &lib] {
        if !file.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(format!("missing or empty {}. Run setup.sh", file.display()).into());
        }
    }
    let stamp = build.join(".crates");
    check_crates(&paths.repo, &stamp)
        .map_err(|e| format!("missing or stale {} ({e}). Run setup.sh", stamp.display()))?;
    Ok(lib)
}

fn crate_dirs(meson: &str) -> Result<BTreeSet<String>, &'static str> {
    let mut dirs = BTreeSet::new();
    for tail in meson.split("rust/crates/").skip(1) {
        if let Some((name, _)) = tail.split_once('/')
            && !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            dirs.insert(format!("rust/crates/{name}/"));
        }
    }
    if dirs.is_empty() {
        return Err("no driver crates in meson.build");
    }
    Ok(dirs)
}

fn check_crates(repo: &Path, stamp: &Path) -> Result<(), Box<dyn Error>> {
    let driver = |root: &str| {
        let path = repo.join(root).join(DRV_DIR).join("meson.build");
        fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let meson = driver(OVERLAY_DIR)?;
    if driver(MESA_SRC)? != meson {
        return Err(format!("stale {MESA_SRC}/{DRV_DIR}/meson.build").into());
    }
    let mut git = Command::new("git");
    git.current_dir(repo)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
        ])
        .args(crate_dirs(&meson)?);
    let files = String::from_utf8(capture_stdout(git)?)?;
    let inputs = existing_files(repo, &files)?;
    if inputs.is_empty() {
        return Err("no Mesa crate inputs".into());
    }
    let mut sha = Command::new("sha256sum");
    sha.current_dir(repo).args(inputs);
    let current = String::from_utf8(capture_stdout(sha)?)?;
    check_files(&current, &fs::read_to_string(stamp)?)
}

fn existing_files<'a>(repo: &Path, files: &'a str) -> std::io::Result<BTreeSet<&'a str>> {
    let mut remaining = BTreeSet::new();
    for file in files.split_terminator('\0') {
        if repo.join(file).try_exists()? {
            remaining.insert(file);
        }
    }
    Ok(remaining)
}

fn check_files(current: &str, stamp: &str) -> Result<(), Box<dyn Error>> {
    if stamp.is_empty() {
        return Err("empty stamp".into());
    }
    let mut expected: Vec<_> = current.lines().collect();
    let mut recorded: Vec<_> = stamp.lines().collect();
    expected.sort_unstable();
    recorded.sort_unstable();
    if expected != recorded {
        return Err("crate files or hashes differ".into());
    }
    Ok(())
}

pub(super) fn flags(paths: &Paths) -> Result<Vec<String>, Box<dyn Error>> {
    let shim = format!("{SHIM}.c");
    let arena_shim = format!("{ARENA_SHIM}.c");
    let readback_shim = format!("{READBACK_SHIM}.c");
    let state_map_shim = format!("{STATE_MAP_SHIM}.c");
    let state_shim = format!("{STATE_SHIM}.c");
    let surface_shim = format!("{SURFACE_SHIM}.c");
    let texture_shim = format!("{TEXTURE_SHIM}.c");
    for (dir, name) in HEADERS.into_iter().chain([
        (WINSYS_DIR, "meson.build"),
        (WINSYS_DIR, shim.as_str()),
        (DRV_DIR, "lg1xx_context.c"),
        (DRV_DIR, "lg1xx_arena.c"),
        (DRV_DIR, "lg1xx_arena.h"),
        (DRV_DIR, "lg1xx_context.h"),
        (DRV_DIR, "lg1xx_cpu_barrier.h"),
        (DRV_DIR, "lg1xx_public.h"),
        (DRV_DIR, "lg1xx_readback.c"),
        (DRV_DIR, "lg1xx_readback.h"),
        (DRV_DIR, "lg1xx_screen.c"),
        (DRV_DIR, "lg1xx_screen.h"),
        (DRV_DIR, "lg1xx_shader.h"),
        (DRV_DIR, "lg1xx_state.c"),
        (DRV_DIR, "lg1xx_state.h"),
        (DRV_DIR, "lg1xx_state_map.c"),
        (DRV_DIR, "lg1xx_state_map.h"),
        (DRV_DIR, "lg1xx_surface.h"),
        (DRV_DIR, "lg1xx_texture.c"),
        (DRV_DIR, "lg1xx_texture.h"),
        (DRV_DIR, arena_shim.as_str()),
        (DRV_DIR, readback_shim.as_str()),
        (DRV_DIR, state_map_shim.as_str()),
        (DRV_DIR, state_shim.as_str()),
        (DRV_DIR, surface_shim.as_str()),
        (DRV_DIR, texture_shim.as_str()),
    ]) {
        let read = |root: &str| {
            let path = paths.repo.join(root).join(dir).join(name);
            fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        if read(MESA_SRC)? != read(OVERLAY_DIR)? {
            return Err(format!("stale {MESA_SRC}/{dir}/{name}. Run setup.sh").into());
        }
    }
    let db = paths.repo.join(MESA_BUILD).join("compile_commands.json");
    fs::read(&db)
        .map_err(Into::into)
        .and_then(|bytes| extract(paths, &serde_json::from_slice::<Vec<Value>>(&bytes)?))
        .map_err(|e| format!("{}: {e}", db.display()).into())
}

pub(super) fn driver_shim_object(shim: &str) -> String {
    format!("{DRV_DIR}/liblg1xx.a.p/{shim}.c.o")
}

fn extract(paths: &Paths, entries: &[Value]) -> Result<Vec<String>, Box<dyn Error>> {
    let build = paths.repo.join(MESA_BUILD);
    let src =
        Path::new(MESA_SRC).strip_prefix(Path::new(MESA_BUILD).parent().ok_or("build path")?)?;
    let file = format!("../{}/{WINSYS_DIR}/{SHIM}.c", src.display());
    let prefix = format!("{WINSYS_DIR}/liblg1xxwinsys.a.p/");
    let output = format!("{prefix}{SHIM}.c.o");
    let mut matches = entries.iter().filter(|entry| {
        entry["output"]
            .as_str()
            .is_some_and(|path| path.starts_with(&prefix))
    });
    let entry = matches.next().ok_or_else(|| format!("missing {output}"))?;
    if entry["output"] != output || matches.next().is_some() {
        return Err(format!("expected only {output} in {prefix}").into());
    }
    if entry["file"] != file
        || entry["directory"].as_str() != Some(build.to_str().ok_or("non-UTF8 build directory")?)
    {
        return Err(format!("wrong file or directory for {output}").into());
    }
    let mut python = Command::new("python3");
    python.args([
        "-I",
        "-c",
        "import json,shlex,sys
print(json.dumps(shlex.split(sys.argv[1])))",
        entry["command"]
            .as_str()
            .ok_or_else(|| format!("missing command for {output}"))?,
    ]);
    let args: Vec<String> = serde_json::from_slice(&capture_stdout(python)?)?;
    let dep = format!("{output}.d");
    let suffix = [
        "-MD", "-MQ", &output, "-MF", &dep, "-o", &output, "-c", &file,
    ];
    let Some((cc, rest)) = args.split_first() else {
        return Err(format!("empty command for {file}").into());
    };
    if Some(cc.as_str()) != paths.cross_gcc().to_str() {
        return Err(format!("wrong compiler for {file}").into());
    }
    let flags = rest
        .strip_suffix(&suffix.map(String::from))
        .ok_or_else(|| format!("wrong command suffix for {file}"))?;
    validate(flags).map_err(|e| format!("{file}: {e}"))?;
    Ok(flags.to_vec())
}

fn validate(flags: &[String]) -> Result<(), String> {
    const FUTEX: &str = "-DHAVE_LINUX_FUTEX_H";
    let mut futex = false;
    for flag in flags {
        let supported = if let Some(dir) = flag.strip_prefix("-I") {
            !matches!(dir, "" | "-") && !dir.starts_with('=') && !dir.starts_with("$SYSROOT")
        } else if let Some(def) = flag.strip_prefix("-D") {
            if flag.split(['=', '(']).next() == Some(FUTEX) {
                if futex || flag != FUTEX {
                    return Err(format!("expected exactly one {FUTEX}"));
                }
                futex = true;
            }
            !def.is_empty() && !def.starts_with('=')
        } else if flag.starts_with("-W") {
            !flag.contains(',')
        } else {
            matches!(
                flag.as_str(),
                "-std=c11"
                    | "-pthread"
                    | "-fvisibility=hidden"
                    | "-fdiagnostics-color=always"
                    | "-O2"
                    | "-g"
                    | "-fno-math-errno"
                    | "-fno-trapping-math"
                    | "-fno-common"
                    | "-ffunction-sections"
                    | "-fdata-sections"
                    | "-fPIC"
            )
        };
        if !supported {
            return Err(format!("unsupported flag {flag:?}"));
        }
    }
    if !futex || !flags.iter().any(|flag| flag == "-std=c11") {
        return Err(format!("expected -std=c11 and {FUTEX}"));
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn includes(
    build: &Path,
    sysroot: &Path,
    target: Target,
    flags: &[String],
) -> Result<(Vec<String>, Vec<PathBuf>), String> {
    let sysroot = canonical(sysroot)?;
    let mut dirs = Vec::new();
    let mut retained = Vec::new();
    for flag in flags {
        if let Some(dir) = flag.strip_prefix("-I") {
            let path = canonical(&build.join(dir))?;
            if matches!(target, Target::Host) && path.starts_with(&sysroot) {
                continue;
            }
            dirs.push(path);
        }
        retained.push(flag.clone());
    }
    Ok((retained, dirs))
}

pub(super) fn for_target(
    paths: &Paths,
    target: Target,
    common: &[String],
) -> Result<Vec<String>, Box<dyn Error>> {
    let (flags, dirs) = includes(
        &paths.repo.join(MESA_BUILD),
        &paths.sysroot(),
        target,
        common,
    )?;
    for (dir, name) in HEADERS
        .into_iter()
        .chain([(CAPI_INCLUDE_DIR, device_info::CAPI)])
    {
        let root = if dir == CAPI_INCLUDE_DIR {
            paths.workspace.clone()
        } else {
            paths.repo.join(MESA_SRC)
        };
        let expected = canonical(&root.join(dir).join(name))?;
        if dir != WINSYS_DIR {
            for root in [OVERLAY_DIR, MESA_SRC] {
                let local = paths.repo.join(root).join(WINSYS_DIR).join(name);
                if local.try_exists()? && canonical(&local)? != expected {
                    return Err(
                        format!("{} shadows {}", local.display(), expected.display()).into(),
                    );
                }
            }
        }
        let found = dirs
            .iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .ok_or_else(|| format!("missing {name} in Mesa include paths"))?;
        if canonical(&found)? != expected {
            return Err(format!("{} shadows {}", found.display(), expected.display()).into());
        }
    }
    Ok(flags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selects_each_driver_crate_once() {
        let meson = "../rust/crates/a-b/src rust/crates/a-b/c rust/crates/C_1/d";
        assert_eq!(
            crate_dirs(meson).unwrap(),
            BTreeSet::from(["rust/crates/a-b/".to_owned(), "rust/crates/C_1/".to_owned()])
        );
        assert!(crate_dirs("rust/crates/../x rust/crates//x rust/crates/b").is_err());
    }

    #[test]
    fn skips_deleted_tracked_files() {
        let paths = Paths::locate().unwrap();
        let files = "rust/crates/xtask/Cargo.toml\0rust/crates/xtask/deleted.rs\0";
        assert_eq!(
            existing_files(&paths.repo, files).unwrap(),
            BTreeSet::from(["rust/crates/xtask/Cargo.toml"])
        );
    }

    #[test]
    fn requires_one_stamp_row_per_file() {
        let hash = "a".repeat(64);
        let a = format!("{hash}  rust/crates/a/one  file\n");
        let b = format!("\\{hash}  rust/crates/b/two\\nfile\n");
        let both = format!("{a}{b}");
        check_files(&both, &format!("{b}{a}")).unwrap();
        assert!(check_files(&both, &a).is_err());
        assert!(check_files(&a, &both).is_err());
        assert!(check_files(&both, &format!("{both}{a}")).is_err());
        assert!(check_files("", "").is_err());
        assert!(check_files(&a, &a.replace(&hash, "bad")).is_err());
    }

    fn fixture(paths: &Paths, unit: &str) -> Value {
        let file = format!("../mesa-lg1xx-src/{WINSYS_DIR}/{unit}.c");
        let output = format!("{WINSYS_DIR}/liblg1xxwinsys.a.p/{unit}.c.o");
        let command = format!(
            "'{}' -Ione '-DVERSION=\"a b\"' '-Itwo words' -std=c11 -DHAVE_LINUX_FUTEX_H \
             -MD -MQ {output} -MF {output}.d -o {output} -c {file}",
            paths.cross_gcc().to_str().unwrap().replace('\'', "'\\''")
        );
        json!({"directory": paths.repo.join(MESA_BUILD), "file": file,
               "output": output, "command": command})
    }

    #[test]
    fn setup_removes_each_object_that_includes_the_capi_header() {
        let setup = include_str!("../../../../../build/recipes/dev-env/setup.sh");
        let paths = Paths::locate().unwrap();
        let winsys_shim = fixture(&paths, SHIM);
        let objects = [
            (
                format!("{DRV_DIR}/{ARENA_SHIM}.c"),
                driver_shim_object(ARENA_SHIM),
            ),
            (
                format!("{DRV_DIR}/{READBACK_SHIM}.c"),
                driver_shim_object(READBACK_SHIM),
            ),
            (
                format!("{DRV_DIR}/{STATE_MAP_SHIM}.c"),
                driver_shim_object(STATE_MAP_SHIM),
            ),
            (
                format!("{DRV_DIR}/{STATE_SHIM}.c"),
                driver_shim_object(STATE_SHIM),
            ),
            (
                format!("{DRV_DIR}/{SURFACE_SHIM}.c"),
                driver_shim_object(SURFACE_SHIM),
            ),
            (
                format!("{DRV_DIR}/{TEXTURE_SHIM}.c"),
                driver_shim_object(TEXTURE_SHIM),
            ),
            (
                format!("{WINSYS_DIR}/{SHIM}.c"),
                winsys_shim["output"].as_str().unwrap().to_owned(),
            ),
        ];
        let mut grep = Command::new("grep");
        grep.current_dir(paths.repo.join(OVERLAY_DIR)).args([
            "-rl",
            "#include \"lg1xx_rs.h\"",
            "src",
        ]);
        let files = String::from_utf8(capture_stdout(grep).unwrap()).unwrap();
        assert_eq!(
            files.lines().collect::<BTreeSet<_>>(),
            objects.iter().map(|(source, _)| source.as_str()).collect()
        );
        for (_, object) in objects {
            let remove = format!(r#"rm -f -- "${{mesa_build:?}}/{object}""#);
            assert!(setup.lines().any(|line| line.trim() == remove), "{remove}");
        }
    }

    #[test]
    fn keeps_quoted_arguments_in_order() {
        let mut paths = Paths::locate().unwrap();
        paths.repo.push("test user's checkout");
        assert_eq!(
            extract(&paths, &[fixture(&paths, SHIM)]).unwrap(),
            [
                "-Ione",
                "-DVERSION=\"a b\"",
                "-Itwo words",
                "-std=c11",
                "-DHAVE_LINUX_FUTEX_H"
            ]
        );
    }

    #[test]
    fn requires_only_the_shim() {
        let paths = Paths::locate().unwrap();
        let shim = fixture(&paths, SHIM);
        assert!(extract(&paths, &[]).is_err());
        for unit in [SHIM, "lg1xx_winsys", "lg1xx_vamgr"] {
            assert!(extract(&paths, &[shim.clone(), fixture(&paths, unit)]).is_err());
        }
        for key in ["directory", "file", "output"] {
            let mut bad = shim.clone();
            bad[key] = json!("wrong");
            assert!(extract(&paths, &[bad]).is_err(), "{key}");
        }
    }

    #[test]
    fn rejects_command_drift() {
        let paths = Paths::locate().unwrap();
        for (from, to, reason) in [("gcc'", "clang'", "compiler"), ("-MQ", "-MT", "suffix")] {
            let mut entry = fixture(&paths, SHIM);
            entry["command"] = json!(entry["command"].as_str().unwrap().replace(from, to));
            assert!(
                extract(&paths, &[entry])
                    .unwrap_err()
                    .to_string()
                    .contains(reason)
            );
        }
    }

    #[test]
    fn requires_known_flags_and_futex() {
        let base = ["-std=c11", "-DHAVE_LINUX_FUTEX_H"].map(String::from);
        assert!(validate(&base[..1]).is_err());
        assert!(validate(&base[1..]).is_err());
        for flag in [
            "-I",
            "-I-",
            "-I=dir",
            "-I$SYSROOT/x",
            "-D",
            "-D=1",
            "-Wl,-z",
            "-O3",
            "-DHAVE_LINUX_FUTEX_H",
            "-DHAVE_LINUX_FUTEX_H=0",
        ] {
            let mut flags = base.to_vec();
            flags.push(flag.to_owned());
            assert!(validate(&flags).is_err(), "{flag}");
        }
    }

    #[test]
    fn only_host_skips_sysroot_and_aliases() {
        let paths = Paths::locate().unwrap();
        let flags = [
            "-I.".to_owned(),
            format!("-I{}", paths.workspace.display()),
            "-Irust/crates/..".to_owned(),
            "-DKEEP".to_owned(),
        ];
        let select = |target| {
            includes(&paths.repo, &paths.workspace, target, &flags)
                .unwrap()
                .0
        };
        assert_eq!(select(Target::Host), ["-I.", "-DKEEP"]);
        assert_eq!(select(Target::LoongArch), flags);
    }
}
