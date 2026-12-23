//! Copies rendered frames into the X window, checks them and writes one to a file.

use std::ffi::{OsStr, c_int, c_long, c_uint, c_ulong};
use std::fs::File;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::ptr::{self, NonNull};
use std::sync::Mutex;

use crate::readback::Readback;
use crate::x11::{self, Xlib};
use crate::{Handle, Settings, Shim, log, log_bytes};

const Z_PIXMAP: c_int = 2;
const ALL_PLANES: c_ulong = c_ulong::MAX;
const DEPTH: c_uint = 24;
const ROW_PAD_BITS: c_int = 32;
const PIXEL_SIZE: usize = 4;
const VERIFY_PHASE: c_int = 6;

static COPIER: Mutex<Copier> = Mutex::new(Copier {
    buffers: None,
    gc: ptr::null_mut(),
    image: ptr::null_mut(),
    good_frames: 0,
    bad_frames: 0,
    is_dumped: false,
    is_stopped: false,
});

struct Buffers {
    frame_pixels: Vec<u8>,
    picture: NonNull<[u8]>,
}

struct Copier {
    buffers: Option<Buffers>,
    gc: Handle,
    image: Handle,
    good_frames: c_long,
    bad_frames: c_long,
    is_dumped: bool,
    is_stopped: bool,
}

// SAFETY: the GC and the image belong to a display and not to a thread, the picture is owned
// by this struct alone, and the mutex lets one thread at a time use them.
unsafe impl Send for Copier {}

impl Buffers {
    /// Allocates room for one frame, or returns `None` without the memory for it.
    fn new(width: c_int, height: c_int) -> Option<Self> {
        let pixels = |value: c_int| usize::try_from(value).unwrap_or(0);
        let size = pixels(width) * pixels(height) * PIXEL_SIZE;
        let zeros = || {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(size).ok()?;
            bytes.resize(size, 0);
            Some(bytes)
        };
        Some(Self {
            frame_pixels: zeros()?,
            picture: NonNull::from(zeros()?.leak()),
        })
    }

    /// Turns the bottom-up RGBA frame into the top-down BGRX picture of X.
    fn convert(&mut self, width: c_int) {
        // SAFETY: the memory is leaked, and Xlib reads it only inside its calls.
        let picture = unsafe { self.picture.as_mut() };
        let row = usize::try_from(width).unwrap_or(0) * PIXEL_SIZE;
        if row == 0 {
            return;
        }
        let rows = self.frame_pixels.chunks_exact(row).rev();
        for (source, target) in rows.zip(picture.chunks_exact_mut(row)) {
            let pixels = source.as_chunks::<PIXEL_SIZE>().0;
            for ([red, green, blue, _], pixel) in pixels.iter().zip(target.as_chunks_mut().0) {
                *pixel = [*blue, *green, *red, 0xFF];
            }
        }
    }

    /// Writes the picture as a binary PPM file and logs it, unless the file cannot be opened.
    fn dump(&self, path: &OsStr, settings: &Settings, frame: c_int) -> bool {
        let Ok(mut file) = File::create(path) else {
            return false;
        };
        let mut content = format!("P6\n{} {}\n255\n", settings.width, settings.height).into_bytes();
        // SAFETY: the memory is leaked, and nothing writes to it here.
        let picture = unsafe { self.picture.as_ref() };
        for [blue, green, red, _] in picture.as_chunks::<PIXEL_SIZE>().0 {
            content.extend([*red, *green, *blue]);
        }
        drop(file.write_all(&content));
        log_bytes(&[
            b"SENT-DUMP ",
            path.as_bytes(),
            format!(" (frame={frame})").as_bytes(),
        ]);
        true
    }
}

impl Copier {
    /// Compares what the window holds with the picture that was sent.
    ///
    /// # Safety
    ///
    /// The display must be open, and the window and the image must belong to it.
    unsafe fn verify(
        &mut self,
        xlib: &Xlib,
        display: Handle,
        window: c_ulong,
        settings: &Settings,
        frame: c_int,
    ) {
        let (width, height) = (settings.width, settings.height);
        let (columns, rows) = (width.cast_unsigned(), height.cast_unsigned());
        // SAFETY: the caller promises an open display and its window.
        let shown =
            unsafe { (xlib.get_image)(display, window, 0, 0, columns, rows, ALL_PLANES, Z_PIXMAP) };
        if shown.is_null() {
            log(format_args!("XVERIFY XGetImage FAIL"));
            return;
        }
        let mut differences: c_long = 0;
        let mut first = None;
        for y in 0..height {
            for x in 0..width {
                // SAFETY: the image has this size.
                let sent = unsafe { (xlib.get_pixel)(self.image, x, y) };
                // SAFETY: as above.
                let got = unsafe { (xlib.get_pixel)(shown, x, y) };
                if sent != got {
                    differences += 1;
                    first.get_or_insert((x, y, sent, got));
                }
            }
        }
        if differences == 0 {
            self.good_frames += 1;
        } else {
            self.bad_frames += 1;
        }
        let hint = if first.is_some() {
            " firstdiff->sent/got in dmg line"
        } else {
            ""
        };
        let (good, bad) = (self.good_frames, self.bad_frames);
        log(format_args!(
            "XVERIFY frame={frame} diffs={differences}{hint} ok={good} bad={bad}"
        ));
        if let Some((x, y, sent, got)) = first {
            log(format_args!(
                "  first@({x},{y}) sent=0x{sent:x} got=0x{got:x}"
            ));
        }
        // SAFETY: the image comes from XGetImage and is not used again.
        unsafe { (xlib.destroy_image)(shown) };
    }

    /// Copies the frame of the current context into the window.
    ///
    /// # Safety
    ///
    /// The display must be open, and the window must belong to it.
    unsafe fn copy(&mut self, shim: &Shim, display: Handle, window: c_ulong, frame: c_int) {
        let settings = &shim.settings;
        let (width, height) = (settings.width, settings.height);
        let (columns, rows) = (width.cast_unsigned(), height.cast_unsigned());
        let readback = match Readback::load(shim) {
            Ok(readback) => readback,
            Err(name) => {
                log(format_args!("no {name}"));
                self.is_stopped = true;
                return;
            }
        };
        if self.buffers.is_none() {
            self.buffers = Buffers::new(width, height);
        }
        let Some(buffers) = &mut self.buffers else {
            log(format_args!("no memory for {width}x{height}"));
            self.is_stopped = true;
            return;
        };
        let target = buffers.frame_pixels.as_mut_ptr().cast();
        // SAFETY: the buffer has 4 bytes for each pixel.
        unsafe { readback.read(width, height, target) };
        buffers.convert(width);
        let Some(xlib) = Xlib::get() else {
            x11::log_missing();
            self.is_stopped = true;
            return;
        };
        if self.gc.is_null() {
            // SAFETY: the caller promises the display and the window. No value is set.
            self.gc = unsafe { (xlib.create_gc)(display, window, 0, ptr::null_mut()) };
        }
        if self.image.is_null() {
            // SAFETY: the caller promises an open display.
            let visual = unsafe { xlib.default_visual(display) };
            // SAFETY: the picture is leaked and has the row length given here.
            self.image = unsafe {
                (xlib.create_image)(
                    display,
                    visual,
                    DEPTH,
                    Z_PIXMAP,
                    0,
                    buffers.picture.as_ptr().cast(),
                    columns,
                    rows,
                    ROW_PAD_BITS,
                    width.wrapping_mul(4),
                )
            };
        }
        if self.gc.is_null() || self.image.is_null() {
            return;
        }
        // SAFETY: the image covers the whole rectangle, and its data is live.
        unsafe {
            (xlib.put_image)(
                display, window, self.gc, self.image, 0, 0, 0, 0, columns, rows,
            )
        };
        // SAFETY: the caller promises an open display.
        unsafe { (xlib.flush)(display) };
        if settings.verify != 0 && frame % settings.verify_every == VERIFY_PHASE {
            // SAFETY: as for the put.
            unsafe { self.verify(xlib, display, window, settings, frame) };
        }
        if let (Some(path), Some(buffers)) = (&settings.dump, &self.buffers)
            && !self.is_dumped
            && frame >= settings.dump_at
        {
            self.is_dumped = buffers.dump(path, settings, frame);
        }
    }
}

/// Copies the frame of the current context into the window, unless a copy is running.
///
/// # Safety
///
/// The display must be open, and the window must belong to it.
pub(crate) unsafe fn show_frame(shim: &Shim, display: Handle, window: c_ulong, frame: c_int) {
    let Ok(mut copier) = COPIER.try_lock() else {
        return;
    };
    if !copier.is_stopped {
        // SAFETY: the caller promises the display and the window.
        unsafe { copier.copy(shim, display, window, frame) };
    }
}
