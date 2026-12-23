//! Compares the demos in `demos/` with their Rust ports over stub EGL, GL and X11 libraries
//! that log each call to the same pipe as the program, so the order of calls and lines counts too.

use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, PipeWriter, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::thread;

mod glshim;

use crate::winsys_difftest::Target;
use crate::{Paths, capture_stdout, cargo};

const STUB_SOURCES: [(&str, &str); 3] = [
    ("stub_gl.c", include_str!("demo_stub_gl.c")),
    ("stub_x11.c", include_str!("demo_stub_x11.c")),
    ("stub_sleep.c", include_str!("demo_stub_sleep.c")),
];
const EGL_LIBRARY: &str = "libEGL.so.1";
const GLES_LIBRARY: &str = "libGLESv2.so.2";
const X11_LIBRARY: &str = "libX11.so.6";
const LIBRARIES: [&str; 3] = [EGL_LIBRARY, GLES_LIBRARY, X11_LIBRARY];
const NULL_CALL_EXIT: i32 = 99;
const OTHER_FAULT_EXIT: i32 = 98;
const SIGPIPE: i32 = 13;
const READ_VARIABLES: [&str; 10] = [
    "LAB_PLATFORM",
    "LG1XX_NO_SUBMIT",
    "GLSHIM_W",
    "GLSHIM_H",
    "GLSHIM_SHOW",
    "GLSHIM_EVERY",
    "GLSHIM_VERIFY",
    "GLSHIM_VEVERY",
    "GLSHIM_DUMP",
    "GLSHIM_DUMP_AT",
];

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
    port_only: &'static [(&'static str, i32, &'static [&'static str])],
    uses_x11: bool,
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
    port_only: &[(
        "STUB_NO_READ",
        0,
        &[
            "  A GL(0,0)=(0,0,0,0)\n",
            "  A GL(0,399)=(0,0,0,0)\n",
            "  A GL(0,799)=(0,0,0,0)\n",
            "  B GL(0,0)=(0,0,0,0)\n",
            "  B GL(0,127)=(0,0,0,0)\n",
            "  B GL(0,255)=(0,0,0,0)\n",
        ],
    )],
    uses_x11: false,
};

const SHOW: Demo = Demo {
    name: "show",
    source: "demos/SHOW.c",
    checked_entries: &[
        "glClearColor",
        "glClear",
        "glFinish",
        "glViewport",
        "glReadPixels",
        "glScissor",
    ],
    unchecked_entries: &["glEnable", "glDisable"],
    environments: &[
        &[("STUB_FLIP", b"1")],
        &[("STUB_NO_DISPLAY", b"1")],
        &[("LAB_PLATFORM", b"dev\xffice")],
    ],
    port_only: &[
        (
            "STUB_NO_READ",
            0,
            &["SHOW RENDERER_PROBE GL(0,0)=(0,0,0) GL(0,799)=(0,0,0)\n"],
        ),
        ("STUB_WHOLE_IMAGE", 0, &["\ntail 0\n", "\nsleep 20.0\n"]),
        ("STUB_NO_IMAGE", 3, &["\nSHOW XIMAGE=FAIL\n"]),
    ],
    uses_x11: true,
};

const DEMOS: &[Demo] = &[CORNER, SHOW];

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

#[derive(Debug, Clone, Copy)]
enum Profile {
    Debug,
    Release,
}

#[derive(Debug)]
struct Launch {
    program: PathBuf,
    preload: PathBuf,
}

#[derive(Debug)]
struct Programs<'a> {
    paths: &'a Paths,
    target: Target,
    stubs: &'a Stubs,
    reference: Launch,
    port: Launch,
}

impl Programs<'_> {
    fn start(
        &self,
        launch: &Launch,
        libraries: &Path,
        environment: &[(&str, &[u8])],
        output: PipeWriter,
    ) -> io::Result<Child> {
        let mut command = self.target.run_command(&launch.program, self.paths);
        for name in READ_VARIABLES {
            command.env_remove(name);
        }
        let preload = launch.preload.display();
        match self.target {
            Target::Host => command.env("LD_PRELOAD", preload.to_string()),
            Target::LoongArch => command.env("QEMU_SET_ENV", format!("LD_PRELOAD={preload}")),
        };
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
        launch: &Launch,
        libraries: &Path,
        environment: &[(&str, &[u8])],
    ) -> Result<Outcome, Box<dyn Error>> {
        let (mut reader, writer) = io::pipe()?;
        let mut child = self.start(launch, libraries, environment, writer)?;
        let mut output = Vec::new();
        reader.read_to_end(&mut output)?;
        Ok(Outcome {
            status: child.wait()?,
            output,
        })
    }

    fn run_without_reader(
        &self,
        launch: &Launch,
        libraries: &Path,
    ) -> Result<ExitStatus, Box<dyn Error>> {
        let (reader, writer) = io::pipe()?;
        drop(reader);
        Ok(self.start(launch, libraries, &[], writer)?.wait()?)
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

    /// Checks a run of the port that C cannot be compared with.
    fn check_port(
        &self,
        libraries: &Path,
        environment: &[(&str, &[u8])],
        exit_code: i32,
        wanted: &[&str],
    ) -> Result<(), Box<dyn Error>> {
        let actual = self.run(&self.port, libraries, environment)?;
        let text = actual.text();
        if actual.status.code() != Some(exit_code) || !wanted.iter().all(|line| text.contains(line))
        {
            return Err(format!(
                "Rust alone with {environment:?} ({}): {text}",
                actual.status
            )
            .into());
        }
        Ok(())
    }
}

/// Compiles a stub to an object.
fn compile_stub(
    paths: &Paths,
    target: Target,
    dir: &Path,
    name: &str,
) -> Result<PathBuf, Box<dyn Error>> {
    let object = dir.join(target.name()).join(name).with_extension("o");
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror", "-fPIC", "-c"])
        .arg(format!("-DNULL_CALL_EXIT={NULL_CALL_EXIT}"))
        .arg(format!("-DOTHER_FAULT_EXIT={OTHER_FAULT_EXIT}"))
        .arg("-idirafter")
        .arg(paths.sysroot().join("usr/include"))
        .arg(dir.join(name))
        .arg("-o")
        .arg(&object);
    capture_stdout(cc)?;
    Ok(object)
}

/// Links a stub library, without the `hidden` symbols.
fn link_stub(
    paths: &Paths,
    target: Target,
    object: &Path,
    library: &Path,
    hidden: &[&str],
) -> Result<(), Box<dyn Error>> {
    let mut cc = Command::new(target.cc(paths));
    cc.arg("-shared").arg(object).arg("-o").arg(library);
    if !hidden.is_empty() {
        let script = library.with_extension("map");
        fs::write(&script, format!("{{ local: {}; }};\n", hidden.join("; ")))?;
        cc.arg(format!("-Wl,--version-script={}", script.display()));
    }
    capture_stdout(cc)?;
    Ok(())
}

/// Copies the stub libraries to a new folder.
fn copy_libraries(full: &Path, name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let folder = full.with_file_name(name);
    fs::create_dir_all(&folder)?;
    for library in LIBRARIES {
        fs::copy(full.join(library), folder.join(library))?;
    }
    Ok(folder)
}

/// Copies the stub libraries and links the EGL and GL ones again without `symbols`.
fn hide_symbols(
    paths: &Paths,
    target: Target,
    object: &Path,
    full: &Path,
    symbols: &[&str],
) -> Result<PathBuf, Box<dyn Error>> {
    let folder = copy_libraries(full, &format!("no-{}", symbols.join("-")))?;
    let egl = folder.join(EGL_LIBRARY);
    link_stub(paths, target, object, &egl, symbols)?;
    fs::copy(egl, folder.join(GLES_LIBRARY))?;
    Ok(folder)
}

/// Copies the stub libraries and replaces some with files that cannot be opened.
fn break_libraries(full: &Path, broken: &[&str]) -> Result<PathBuf, Box<dyn Error>> {
    let folder = copy_libraries(full, &format!("broken-{}", broken.concat()))?;
    for library in broken {
        fs::write(folder.join(library), "")?;
    }
    Ok(folder)
}

/// Builds a crate and returns the folder of its output.
fn build_port(
    paths: &Paths,
    target: Target,
    name: &str,
    profile: Profile,
) -> Result<PathBuf, Box<dyn Error>> {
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
    let folder = match profile {
        Profile::Debug => "debug",
        Profile::Release => {
            command.arg("--release");
            "release"
        }
    };
    capture_stdout(command)?;
    Ok(profile_dir.join(folder))
}

fn build_reference(
    paths: &Paths,
    target: Target,
    dir: &Path,
    stubs: &Stubs,
    demo: &Demo,
) -> Result<PathBuf, Box<dyn Error>> {
    let program = dir.join(target.name()).join(demo.name);
    let source = paths.repo.join(demo.source);
    let x11 = demo.uses_x11.then_some(stubs.full.as_path());
    build_program(paths, target, &source, &program, x11)?;
    Ok(program)
}

/// Compiles a C program, with the stub Xlib in the folder `x11` when it uses one.
fn build_program(
    paths: &Paths,
    target: Target,
    source: &Path,
    program: &Path,
    x11: Option<&Path>,
) -> Result<(), Box<dyn Error>> {
    let mut cc = Command::new(target.cc(paths));
    cc.args(["-std=gnu11", "-O2"])
        .arg(source)
        .arg("-o")
        .arg(program)
        .arg("-ldl");
    if let Some(folder) = x11 {
        cc.arg("-idirafter")
            .arg(paths.sysroot().join("usr/include"))
            .arg("-L")
            .arg(folder)
            .arg(format!("-l:{X11_LIBRARY}"));
    }
    capture_stdout(cc)?;
    Ok(())
}

#[derive(Debug)]
struct Stubs {
    gl_object: PathBuf,
    x11_object: PathBuf,
    full: PathBuf,
    no_core_display: PathBuf,
    broken_gles: PathBuf,
    no_x11: PathBuf,
    sleep: PathBuf,
    altered: Vec<PathBuf>,
}

impl Stubs {
    fn build(paths: &Paths, target: Target, dir: &Path) -> Result<Self, Box<dyn Error>> {
        let [gl, x11, sleep] = STUB_SOURCES.map(|(name, _)| compile_stub(paths, target, dir, name));
        let (object, x11, sleep) = (gl?, x11?, sleep?);
        let full = object.with_file_name("full");
        fs::create_dir_all(&full)?;
        link_stub(paths, target, &x11, &full.join(X11_LIBRARY), &[])?;
        let sleep_library = sleep.with_extension("so");
        link_stub(paths, target, &sleep, &sleep_library, &[])?;
        link_stub(paths, target, &object, &full.join(EGL_LIBRARY), &[])?;
        fs::copy(full.join(EGL_LIBRARY), full.join(GLES_LIBRARY))?;
        let mut altered = vec![
            break_libraries(&full, &[EGL_LIBRARY])?,
            break_libraries(&full, &[EGL_LIBRARY, GLES_LIBRARY])?,
        ];
        for symbol in DLSYM_NAMES {
            altered.push(hide_symbols(paths, target, &object, &full, &[symbol])?);
        }
        let only_in_gles = copy_libraries(&full, "symbol-in-gles")?;
        let egl = only_in_gles.join(EGL_LIBRARY);
        link_stub(paths, target, &object, &egl, &["eglInitialize"])?;
        altered.push(only_in_gles);
        Ok(Self {
            no_core_display: hide_symbols(paths, target, &object, &full, &[CORE_DISPLAY])?,
            broken_gles: break_libraries(&full, &[GLES_LIBRARY])?,
            no_x11: break_libraries(&full, &[X11_LIBRARY])?,
            sleep: sleep_library,
            gl_object: object,
            x11_object: x11,
            full,
            altered,
        })
    }
}

/// Runs every case of one demo and returns how many there were.
fn check(programs: &Programs<'_>, demo: &Demo) -> Result<usize, Box<dyn Error>> {
    let stubs = programs.stubs;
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
    for (switch, exit_code, wanted) in demo.port_only {
        programs.check_port(&stubs.full, &[(switch, b"1")], *exit_code, wanted)?;
    }
    if demo.uses_x11 {
        let wanted = format!("{tag} XOPEN=FAIL\n");
        programs.check_port(&stubs.no_x11, &[], 3, &[&wanted])?;
    }
    let killed = programs.run_without_reader(&programs.reference, &stubs.full)?;
    let finished = programs.run_without_reader(&programs.port, &stubs.full)?;
    if killed.signal() != Some(SIGPIPE) || !finished.success() {
        return Err(format!("without a reader C ends with {killed}, Rust with {finished}").into());
    }
    let port_only = demo.port_only.len() + usize::from(demo.uses_x11);
    Ok(outcomes.len() + demo.unchecked_entries.len() + port_only + 1)
}

fn check_target(paths: &Paths, target: Target, dir: &Path) -> Result<(), Box<dyn Error>> {
    let stubs = Stubs::build(paths, target, dir)?;
    let report = |name: &str, cases: Result<usize, Box<dyn Error>>| {
        let cases = cases.map_err(|err| format!("{name}: {err}"))?;
        eprintln!(
            "demo-difftest: {cases} {name} cases pass on {}",
            target.name()
        );
        Ok::<_, Box<dyn Error>>(())
    };
    for demo in DEMOS {
        let launch = |program: PathBuf| Launch {
            program,
            preload: stubs.sleep.clone(),
        };
        let programs = Programs {
            paths,
            target,
            stubs: &stubs,
            reference: launch(build_reference(paths, target, dir, &stubs, demo)?),
            port: launch(build_port(paths, target, demo.name, Profile::Debug)?.join(demo.name)),
        };
        report(demo.name, check(&programs, demo))?;
    }
    report(glshim::NAME, glshim::check(paths, target, dir, &stubs))
}

pub(crate) fn run(paths: &Paths, is_host_only: bool) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/demo-difftest")
        .join(format!("work-{}", std::process::id()));
    for target in [Target::Host, Target::LoongArch] {
        fs::create_dir_all(dir.join(target.name()))?;
    }
    for (name, source) in STUB_SOURCES {
        fs::write(dir.join(name), source)?;
    }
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
