//! Compares the demos in `demos/` with their Rust ports over a stub EGL and GL that logs
//! each call to the same pipe as the program, so the order of calls and lines counts too.

use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, PipeWriter, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::thread;

use crate::winsys_difftest::Target;
use crate::{Paths, capture_stdout, cargo};

const STUB_GL: &str = include_str!("demo_stub_gl.c");
const EGL_LIBRARY: &str = "libEGL.so.1";
const GLES_LIBRARY: &str = "libGLESv2.so.2";
const LIBRARIES: [&str; 2] = [EGL_LIBRARY, GLES_LIBRARY];
const NULL_CALL_EXIT: i32 = 99;
const OTHER_FAULT_EXIT: i32 = 98;
const SIGPIPE: i32 = 13;

const DLSYM_NAMES: [&str; 8] = [
    "eglGetDisplay",
    "eglInitialize",
    "eglBindAPI",
    "eglChooseConfig",
    "eglCreateContext",
    "eglCreatePbufferSurface",
    "eglGetProcAddress",
    "eglMakeCurrent",
];

const FAILURES: [&str; 8] = [
    "eglGetPlatformDisplay",
    "eglInitialize",
    "eglBindAPI",
    "eglChooseConfig",
    "no config",
    "eglCreateContext",
    "eglCreatePbufferSurface",
    "eglMakeCurrent",
];

const LINE_SUFFIXES: [&str; 8] = [
    " EGL_DLOPEN=FAIL",
    " EGL_ENTRY=FAIL",
    " EGL_INIT=FAIL",
    " EGL_CONFIG=FAIL",
    " EGL_CTX/SURF=FAIL",
    " MAKECURRENT=FAIL",
    " GL_ENTRY=FAIL",
    "_DONE",
];

const CORE_DISPLAY: &str = "eglGetPlatformDisplay";
const EXT_DISPLAY: &str = "eglGetPlatformDisplayEXT";

#[derive(Debug)]
struct Demo {
    name: &'static str,
    source: &'static str,
    checked_entries: &'static [&'static str],
    unchecked_entries: &'static [&'static str],
    environments: &'static [&'static [Variable]],
    unwritten_pixels: &'static [&'static str],
}

type Variable = (&'static str, &'static [u8]);

const CORNER: Demo = Demo {
    name: "corner",
    source: "demos/CORNER.c",
    checked_entries: &[
        "glClearColor",
        "glClear",
        "glFinish",
        "glViewport",
        "glReadPixels",
        "glScissor",
        "glGetError",
    ],
    unchecked_entries: &[
        "glEnable",
        "glDisable",
        "glGenTextures",
        "glBindTexture",
        "glTexImage2D",
        "glTexParameteri",
        "glGenFramebuffers",
        "glBindFramebuffer",
        "glFramebufferTexture2D",
        "glCheckFramebufferStatus",
    ],
    environments: &[
        &[("STUB_FLIP", b"1")],
        &[("STUB_GL_ERRORS", b"1")],
        &[("STUB_FAIL", b"glCheckFramebufferStatus")],
        &[("LAB_PLATFORM", b""), ("LG1XX_NO_SUBMIT", b"")],
        &[
            ("LAB_PLATFORM", b"dev\xffice"),
            ("LG1XX_NO_SUBMIT", b"\xff0"),
        ],
    ],
    unwritten_pixels: &[
        "  A GL(0,0)=(0,0,0,0)\n",
        "  A GL(0,399)=(0,0,0,0)\n",
        "  A GL(0,799)=(0,0,0,0)\n",
        "  B GL(0,0)=(0,0,0,0)\n",
        "  B GL(0,127)=(0,0,0,0)\n",
        "  B GL(0,255)=(0,0,0,0)\n",
    ],
};

const DEMOS: &[Demo] = &[CORNER];

#[derive(Debug, PartialEq)]
struct Outcome {
    status: ExitStatus,
    output: Vec<u8>,
}

impl Outcome {
    fn lines(&self) -> impl Iterator<Item = &[u8]> {
        self.output.split(|byte| *byte == b'\n')
    }

    fn text(&self) -> String {
        self.output.escape_ascii().to_string().replace("\\n", "\n")
    }
}

#[derive(Debug)]
struct Programs<'a> {
    paths: &'a Paths,
    target: Target,
    reference: PathBuf,
    port: PathBuf,
}

impl Programs<'_> {
    fn start(
        &self,
        program: &Path,
        libraries: &Path,
        environment: &[(&str, &[u8])],
        output: PipeWriter,
    ) -> io::Result<Child> {
        let mut command = self.target.run_command(program, self.paths);
        for name in ["LAB_PLATFORM", "LG1XX_NO_SUBMIT"] {
            command.env_remove(name);
        }
        command
            .env("LD_LIBRARY_PATH", libraries)
            .envs(
                environment
                    .iter()
                    .map(|(name, value)| (name, OsStr::from_bytes(value))),
            )
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
    }

    fn run(
        &self,
        program: &Path,
        libraries: &Path,
        environment: &[(&str, &[u8])],
    ) -> Result<Outcome, Box<dyn Error>> {
        let (mut reader, writer) = io::pipe()?;
        let mut child = self.start(program, libraries, environment, writer)?;
        let mut output = Vec::new();
        reader.read_to_end(&mut output)?;
        Ok(Outcome {
            status: child.wait()?,
            output,
        })
    }

    fn run_without_reader(
        &self,
        program: &Path,
        libraries: &Path,
    ) -> Result<ExitStatus, Box<dyn Error>> {
        let (reader, writer) = io::pipe()?;
        drop(reader);
        Ok(self.start(program, libraries, &[], writer)?.wait()?)
    }

    fn compare(
        &self,
        libraries: &Path,
        environment: &[(&str, &[u8])],
    ) -> Result<Outcome, Box<dyn Error>> {
        let expected = self.run(&self.reference, libraries, environment)?;
        let actual = self.run(&self.port, libraries, environment)?;
        if expected == actual {
            return match expected.status.code() {
                None | Some(NULL_CALL_EXIT | OTHER_FAULT_EXIT) => {
                    Err(format!("{environment:?}: both ended with {}", expected.status).into())
                }
                Some(_) => Ok(expected),
            };
        }
        let line = expected
            .lines()
            .zip(actual.lines())
            .position(|(want, got)| want != got)
            .unwrap_or_else(|| {
                let lines = |outcome: &Outcome| outcome.lines().count();
                lines(&expected).min(lines(&actual))
            });
        let at = |outcome: &Outcome| {
            outcome
                .lines()
                .nth(line)
                .map(|text| text.escape_ascii().to_string())
        };
        Err(format!(
            "{environment:?} with {}, line {}: C {:?} ({}), Rust {:?} ({})",
            libraries.display(),
            line + 1,
            at(&expected),
            expected.status,
            at(&actual),
            actual.status,
        )
        .into())
    }

    /// Checks that C calls a missing entry point and the port reports it.
    fn check_unchecked_entry(
        &self,
        libraries: &Path,
        entry: &str,
        report: &str,
    ) -> Result<(), Box<dyn Error>> {
        let environment = [("STUB_MISSING", entry.as_bytes())];
        let expected = self.run(&self.reference, libraries, &environment)?;
        if expected.status.code() != Some(NULL_CALL_EXIT) {
            return Err(format!("C without {entry} ended with {}", expected.status).into());
        }
        let actual = self.run(&self.port, libraries, &environment)?;
        if actual.status.code() != Some(2) || !actual.text().ends_with(report) {
            return Err(format!("Rust without {entry}: {}", actual.text()).into());
        }
        Ok(())
    }

    /// Checks that the port prints zeros when `glReadPixels` writes nothing.
    fn check_unwritten_pixels(
        &self,
        libraries: &Path,
        wanted: &[&str],
    ) -> Result<(), Box<dyn Error>> {
        let actual = self.run(&self.port, libraries, &[("STUB_NO_READ", b"1")])?;
        let text = actual.text();
        if !actual.status.success() || !wanted.iter().all(|line| text.contains(line)) {
            return Err(format!("Rust without pixels ({}): {text}", actual.status).into());
        }
        Ok(())
    }
}

/// Compiles the stub to an object.
fn compile_stub(paths: &Paths, target: Target, dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let object = dir.join(target.name()).join("stub_gl.o");
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror", "-fPIC", "-c"])
        .arg(format!("-DNULL_CALL_EXIT={NULL_CALL_EXIT}"))
        .arg(format!("-DOTHER_FAULT_EXIT={OTHER_FAULT_EXIT}"))
        .arg(dir.join("stub_gl.c"))
        .arg("-o")
        .arg(&object);
    capture_stdout(cc)?;
    Ok(object)
}

/// Links a stub library, without the symbol `hidden`.
fn link_stub(
    paths: &Paths,
    target: Target,
    object: &Path,
    library: &Path,
    hidden: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let mut cc = Command::new(target.cc(paths));
    cc.arg("-shared").arg(object).arg("-o").arg(library);
    if let Some(symbol) = hidden {
        let script = library.with_extension("map");
        fs::write(&script, format!("{{ local: {symbol}; }};\n"))?;
        cc.arg(format!("-Wl,--version-script={}", script.display()));
    }
    capture_stdout(cc)?;
    Ok(())
}

/// Links a folder of stub libraries that lack `symbol`.
fn hide_symbol(
    paths: &Paths,
    target: Target,
    object: &Path,
    symbol: &str,
) -> Result<PathBuf, Box<dyn Error>> {
    let folder = object.with_file_name(format!("no-{symbol}"));
    fs::create_dir_all(&folder)?;
    let egl = folder.join(EGL_LIBRARY);
    link_stub(paths, target, object, &egl, Some(symbol))?;
    fs::copy(egl, folder.join(GLES_LIBRARY))?;
    Ok(folder)
}

/// Copies a stub folder and replaces some libraries with files that cannot be opened.
fn break_libraries(full: &Path, broken: &[&str]) -> Result<PathBuf, Box<dyn Error>> {
    let libraries = full.with_file_name(format!("broken-{}", broken.concat()));
    fs::create_dir_all(&libraries)?;
    for library in LIBRARIES {
        if broken.contains(&library) {
            fs::write(libraries.join(library), "")?;
        } else {
            fs::copy(full.join(library), libraries.join(library))?;
        }
    }
    Ok(libraries)
}

fn build_port(paths: &Paths, target: Target, name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let target_dir = paths.workspace.join("target");
    let args = ["build", "--quiet", "--locked", "--package", name];
    let (mut command, profile_dir) = match target {
        Target::Host => (cargo(&paths.workspace, None, &args), target_dir.clone()),
        Target::LoongArch => {
            let mut command = paths.cross_cargo(&args);
            command.args(["--target", Paths::LOONGARCH]);
            (command, target_dir.join(Paths::LOONGARCH))
        }
    };
    command.arg("--target-dir").arg(&target_dir);
    capture_stdout(command)?;
    Ok(profile_dir.join("debug").join(name))
}

fn build_reference(
    paths: &Paths,
    target: Target,
    dir: &Path,
    demo: &Demo,
) -> Result<PathBuf, Box<dyn Error>> {
    let program = dir.join(target.name()).join(demo.name);
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-std=gnu11", "-O2"])
        .arg(paths.repo.join(demo.source))
        .arg("-o")
        .arg(&program)
        .arg("-ldl");
    capture_stdout(cc)?;
    Ok(program)
}

#[derive(Debug)]
struct Stubs {
    full: PathBuf,
    no_core_display: PathBuf,
    broken_gles: PathBuf,
    altered: Vec<PathBuf>,
}

impl Stubs {
    fn build(paths: &Paths, target: Target, dir: &Path) -> Result<Self, Box<dyn Error>> {
        let object = compile_stub(paths, target, dir)?;
        let full = object.with_file_name("full");
        fs::create_dir_all(&full)?;
        link_stub(paths, target, &object, &full.join(EGL_LIBRARY), None)?;
        fs::copy(full.join(EGL_LIBRARY), full.join(GLES_LIBRARY))?;
        let mut altered = vec![
            break_libraries(&full, &[EGL_LIBRARY])?,
            break_libraries(&full, &LIBRARIES)?,
        ];
        for symbol in DLSYM_NAMES {
            altered.push(hide_symbol(paths, target, &object, symbol)?);
        }
        let only_in_gles = object.with_file_name("symbol-in-gles");
        fs::create_dir_all(&only_in_gles)?;
        let egl = only_in_gles.join(EGL_LIBRARY);
        link_stub(paths, target, &object, &egl, Some("eglInitialize"))?;
        fs::copy(full.join(GLES_LIBRARY), only_in_gles.join(GLES_LIBRARY))?;
        altered.push(only_in_gles);
        Ok(Self {
            no_core_display: hide_symbol(paths, target, &object, CORE_DISPLAY)?,
            broken_gles: break_libraries(&full, &[GLES_LIBRARY])?,
            full,
            altered,
        })
    }
}

/// Runs every case of one demo and returns how many there were.
fn check(programs: &Programs<'_>, stubs: &Stubs, demo: &Demo) -> Result<usize, Box<dyn Error>> {
    let plain = programs.compare(&stubs.full, &[])?;
    let compare_changed = |libraries: &Path, environment: &[(&str, &[u8])]| {
        let outcome = programs.compare(libraries, environment)?;
        if outcome == plain {
            return Err(format!(
                "{environment:?} with {} changes nothing",
                libraries.display()
            )
            .into());
        }
        Ok::<_, Box<dyn Error>>(outcome)
    };
    let mut outcomes = Vec::new();
    for libraries in &stubs.altered {
        outcomes.push(compare_changed(libraries, &[])?);
    }
    let without_ext = [("STUB_MISSING", EXT_DISPLAY.as_bytes())];
    let no_display = programs.compare(&stubs.no_core_display, &without_ext)?;
    if !no_display.text().ends_with(" EGL_ENTRY=FAIL\n") {
        return Err(format!("without {CORE_DISPLAY}: {}", no_display.text()).into());
    }
    outcomes.push(no_display);
    for libraries in [&stubs.no_core_display, &stubs.broken_gles] {
        let outcome = programs.compare(libraries, &[])?;
        if outcome != plain {
            return Err(format!("{} changes the result", libraries.display()).into());
        }
        outcomes.push(outcome);
    }
    let failures = FAILURES.map(|name| [("STUB_FAIL", name.as_bytes())]);
    let missing = demo.checked_entries.iter().chain([&EXT_DISPLAY]);
    let missing: Vec<_> = missing
        .map(|name| [("STUB_MISSING", name.as_bytes())])
        .collect();
    let environments = demo.environments.iter().copied();
    for environment in environments
        .chain(failures.iter().map(<[_; 1]>::as_slice))
        .chain(missing.iter().map(<[_; 1]>::as_slice))
    {
        outcomes.push(compare_changed(&stubs.full, environment)?);
    }
    outcomes.push(plain);

    let tag = demo.name.to_uppercase();
    for suffix in LINE_SUFFIXES {
        let line = format!("{tag}{suffix}");
        if !outcomes
            .iter()
            .any(|outcome| outcome.text().contains(&line))
        {
            return Err(format!("no case prints {line}").into());
        }
    }
    let report = format!("{tag} GL_ENTRY=FAIL\n");
    for entry in demo.unchecked_entries {
        programs.check_unchecked_entry(&stubs.full, entry, &report)?;
    }
    programs.check_unwritten_pixels(&stubs.full, demo.unwritten_pixels)?;
    let killed = programs.run_without_reader(&programs.reference, &stubs.full)?;
    let finished = programs.run_without_reader(&programs.port, &stubs.full)?;
    if killed.signal() != Some(SIGPIPE) || !finished.success() {
        return Err(format!("without a reader C ends with {killed}, Rust with {finished}").into());
    }
    Ok(outcomes.len() + demo.unchecked_entries.len() + 2)
}

fn check_target(paths: &Paths, target: Target, dir: &Path) -> Result<(), Box<dyn Error>> {
    let stubs = Stubs::build(paths, target, dir)?;
    for demo in DEMOS {
        let programs = Programs {
            paths,
            target,
            reference: build_reference(paths, target, dir, demo)?,
            port: build_port(paths, target, demo.name)?,
        };
        let cases =
            check(&programs, &stubs, demo).map_err(|err| format!("{}: {err}", demo.name))?;
        eprintln!(
            "demo-difftest: {cases} {} cases pass on {}",
            demo.name,
            target.name()
        );
    }
    Ok(())
}

pub(crate) fn run(paths: &Paths, is_host_only: bool) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/demo-difftest")
        .join(format!("work-{}", std::process::id()));
    for target in [Target::Host, Target::LoongArch] {
        fs::create_dir_all(dir.join(target.name()))?;
    }
    fs::write(dir.join("stub_gl.c"), STUB_GL)?;
    let check_on = |target: Target| {
        check_target(paths, target, &dir)
            .map_err(|err| format!("demo-difftest {} ({}): {err}", target.name(), dir.display()))
    };
    thread::scope(|scope| {
        let cross = (!is_host_only).then(|| scope.spawn(|| check_on(Target::LoongArch)));
        let host = check_on(Target::Host);
        let cross = cross.map_or(Ok(Ok(())), thread::ScopedJoinHandle::join);
        host.and(cross.map_err(|_| "the LoongArch pass panicked".to_owned())?)
    })?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
