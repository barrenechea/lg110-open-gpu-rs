//! Renders off screen, reads the picture back and shows it in an X window for 20 s.
//!
//! The desktop of the test bench runs on llvmpipe, so an X client cannot reach the GPU.
//! The picture therefore comes from a surfaceless context and goes through `XPutImage`.

mod xlib;

use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use demo_egl::{Gl, SetupError, Surfaceless, platform_name, print_line, print_text};

use crate::xlib::Display;

const X11_FAILURE: u8 = 3;
const SIDE: u16 = 800;
const VISIBLE_TIME: Duration = Duration::from_secs(20);

/// Packs the RGB bytes at the start of an image buffer with 4 bytes for each pixel.
fn pack_rgb(pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut image: Vec<u8> = pixels
        .iter()
        .flat_map(|[red, green, blue, _]| [*red, *green, *blue])
        .collect();
    image.resize(pixels.len() * 4, 0);
    image
}

fn run() -> Result<ExitCode, SetupError> {
    let egl = Surfaceless::new(SIDE.into(), SIDE.into())?;
    let gl = Gl::load(&egl)?;
    gl.paint_halves(SIDE.into(), SIDE.into());
    let pixels = gl.read_picture(SIDE, SIDE);
    let mut image = pack_rgb(&pixels);
    let [r0, g0, b0, _] = pixels[0];
    let [r1, g1, b1, _] = pixels[usize::from(SIDE - 1) * usize::from(SIDE)];
    print_text(format_args!(
        "SHOW RENDERER_PROBE GL(0,0)=({r0},{g0},{b0}) GL(0,799)=({r1},{g1},{b1})"
    ));
    let Some(display) = Display::open() else {
        print_text(format_args!("SHOW XOPEN=FAIL"));
        return Ok(ExitCode::from(X11_FAILURE));
    };
    let Some(window) = display.show_image(c"LG1XX-SHOW", SIDE, &mut image) else {
        print_text(format_args!("SHOW XIMAGE=FAIL"));
        return Ok(ExitCode::from(X11_FAILURE));
    };
    print_text(format_args!("SHOW WINDOW=0x{window:x} put_done"));
    thread::sleep(VISIBLE_TIME);
    display.close(window);
    print_text(format_args!("SHOW_DONE"));
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    print_line(&[b"SHOW plat=", &platform_name()]);
    run().unwrap_or_else(|err| err.report("SHOW"))
}

#[cfg(test)]
mod tests {
    use super::pack_rgb;

    #[test]
    fn pack_rgb_keeps_the_buffer_size() {
        let actual = pack_rgb(&[[1, 2, 3, 9], [4, 5, 6, 9]]);

        assert_eq!(actual, [1, 2, 3, 4, 5, 6, 0, 0]);
    }
}
