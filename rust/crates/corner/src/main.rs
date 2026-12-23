//! Checks if the Y mirror is specific to the default framebuffer.
//!
//! Both arms paint the lower half red and the upper half blue, in GL coordinates, and
//! read single pixels back. Arm A draws to the default framebuffer, arm B to a
//! framebuffer object that is known to be right. When only arm A comes back swapped,
//! the mirror is specific to the default framebuffer, in its rendering or its readback,
//! and not in the readback path that both arms share.

#![forbid(unsafe_code)]

use std::env;
use std::fmt::Arguments;
use std::os::unix::ffi::OsStrExt as _;
use std::process::ExitCode;

use demo_egl::{FramebufferGl, Gl, SetupError, Surfaceless, print_line};

fn print(line: Arguments<'_>) {
    print_line(&[line.to_string().as_bytes()]);
}

fn print_header() {
    let platform = env::var_os("LAB_PLATFORM").filter(|name| !name.is_empty());
    let platform = platform
        .as_deref()
        .map_or(&b"surfaceless"[..], |name| name.as_bytes());
    let no_submit = env::var_os("LG1XX_NO_SUBMIT");
    let no_submit = no_submit
        .as_deref()
        .map_or(&b"(unset)"[..], |value| value.as_bytes());
    print_line(&[b"CORNER plat=", platform, b" LG1XX_NO_SUBMIT=", no_submit]);
}

fn probe(gl: &Gl, label: &str, y: i32) {
    let [red, green, blue, alpha] = gl.read_pixel(y);
    print(format_args!(
        "  {label} GL(0,{y})=({red},{green},{blue},{alpha})"
    ));
}

fn run_default_arm(gl: &Gl, framebuffers: &FramebufferGl) {
    print(format_args!("=== A default-FB 800x800 ==="));
    framebuffers.bind_default();
    gl.paint_halves(800, 800);
    print(format_args!(
        "  A expect: low(0)=red (200,50,50)  high(799)=blue (50,50,200)"
    ));
    for y in [0, 399, 799] {
        probe(gl, "A", y);
    }
}

fn run_framebuffer_arm(gl: &Gl, framebuffers: &FramebufferGl) {
    print(format_args!("=== B FBO 256x256 ==="));
    framebuffers.bind_new(256, 256);
    print(format_args!(
        "  B FBO status=0x{:x} complete={}",
        framebuffers.status(),
        if framebuffers.is_complete() {
            "YES"
        } else {
            "NO"
        }
    ));
    gl.paint_halves(256, 256);
    print(format_args!("  B expect: low(0)=red  high(255)=blue"));
    for y in [0, 127, 255] {
        probe(gl, "B", y);
    }
}

fn report_gl_errors(framebuffers: &FramebufferGl) -> bool {
    let mut count = 0;
    while let Some(error) = framebuffers.next_error() {
        count += 1;
        print(format_args!("CORNER LEFTOVER_ERR=0x{error:x}"));
    }
    print(format_args!("CORNER FINAL_GL_ERRORS={count}"));
    count != 0
}

fn run() -> Result<ExitCode, SetupError> {
    let egl = Surfaceless::new(800, 800)?;
    let gl = Gl::load(&egl);
    let framebuffers = FramebufferGl::load(&egl);
    let (gl, framebuffers) = (gl?, framebuffers?);
    run_default_arm(&gl, &framebuffers);
    run_framebuffer_arm(&gl, &framebuffers);
    let failed = report_gl_errors(&framebuffers);
    egl.release();
    let verdict = if failed { "RED" } else { "GREEN" };
    print(format_args!(
        "CORNER_RESULT={verdict} fails={}",
        u8::from(failed)
    ));
    print(format_args!("CORNER_DONE"));
    Ok(ExitCode::from(u8::from(failed)))
}

fn main() -> ExitCode {
    print_header();
    run().unwrap_or_else(|err| err.report("CORNER"))
}
