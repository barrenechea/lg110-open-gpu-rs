//! The few Xlib calls that `show` makes, with `libX11.so.6` opened at run time.

use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;

use demo_egl::Library;

const Z_PIXMAP: c_int = 2;
const DEPTH: c_uint = 24;
const ROW_PAD_BITS: c_int = 32;
const BYTES_PER_PIXEL: usize = 4;

type Handle = *mut c_void;
type OpenDisplay = unsafe extern "C" fn(*const c_char) -> Handle;
type OnDisplay = unsafe extern "C" fn(Handle) -> c_int;
type ScreenHandle = unsafe extern "C" fn(Handle, c_int) -> Handle;
type ScreenValue = unsafe extern "C" fn(Handle, c_int) -> c_ulong;
type OnWindow = unsafe extern "C" fn(Handle, c_ulong) -> c_int;
type StoreName = unsafe extern "C" fn(Handle, c_ulong, *const c_char) -> c_int;
type CreateSimpleWindow = unsafe extern "C" fn(
    Handle,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> c_ulong;
type CreateImage = unsafe extern "C" fn(
    Handle,
    Handle,
    c_uint,
    c_int,
    c_int,
    *mut c_char,
    c_uint,
    c_uint,
    c_int,
    c_int,
) -> Handle;
type PutImage = unsafe extern "C" fn(
    Handle,
    c_ulong,
    Handle,
    Handle,
    c_int,
    c_int,
    c_int,
    c_int,
    c_uint,
    c_uint,
) -> c_int;

/// A connection to the X server that `DISPLAY` names.
#[derive(Debug)]
pub(crate) struct Display {
    handle: Handle,
    default_screen: OnDisplay,
    root_window: ScreenValue,
    black_pixel: ScreenValue,
    white_pixel: ScreenValue,
    default_visual: ScreenHandle,
    default_gc: ScreenHandle,
    create_simple_window: CreateSimpleWindow,
    store_name: StoreName,
    map_window: OnWindow,
    flush: OnDisplay,
    create_image: CreateImage,
    put_image: PutImage,
    destroy_window: OnWindow,
    close: OnDisplay,
}

impl Display {
    /// Connects to the X server, or returns `None` without a server or `libX11.so.6`.
    pub(crate) fn open() -> Option<Self> {
        // SAFETY: Xlib is made to be opened by any program.
        let x11 = unsafe { Library::open(c"libX11.so.6") }?;
        // SAFETY: the type is the declaration of this function in X11/Xlib.h.
        let open: OpenDisplay = unsafe { x11.entry(c"XOpenDisplay") }?;
        Some(Self {
            // SAFETY: the type is the declaration of this function in X11/Xlib.h.
            default_screen: unsafe { x11.entry(c"XDefaultScreen") }?,
            // SAFETY: as above.
            root_window: unsafe { x11.entry(c"XRootWindow") }?,
            // SAFETY: as above.
            black_pixel: unsafe { x11.entry(c"XBlackPixel") }?,
            // SAFETY: as above.
            white_pixel: unsafe { x11.entry(c"XWhitePixel") }?,
            // SAFETY: as above.
            default_visual: unsafe { x11.entry(c"XDefaultVisual") }?,
            // SAFETY: as above.
            default_gc: unsafe { x11.entry(c"XDefaultGC") }?,
            // SAFETY: as above.
            create_simple_window: unsafe { x11.entry(c"XCreateSimpleWindow") }?,
            // SAFETY: as above.
            store_name: unsafe { x11.entry(c"XStoreName") }?,
            // SAFETY: as above.
            map_window: unsafe { x11.entry(c"XMapWindow") }?,
            // SAFETY: as above.
            flush: unsafe { x11.entry(c"XFlush") }?,
            // SAFETY: as above.
            create_image: unsafe { x11.entry(c"XCreateImage") }?,
            // SAFETY: as above.
            put_image: unsafe { x11.entry(c"XPutImage") }?,
            // SAFETY: as above.
            destroy_window: unsafe { x11.entry(c"XDestroyWindow") }?,
            // SAFETY: as above.
            close: unsafe { x11.entry(c"XCloseDisplay") }?,
            // SAFETY: a null name selects the server that DISPLAY names.
            handle: Some(unsafe { open(ptr::null()) }).filter(|handle| !handle.is_null())?,
        })
    }

    /// Opens a window and copies the rows of a 32-bit image into it, or returns `None` when
    /// Xlib cannot make the image.
    pub(crate) fn show_image(&self, name: &CStr, width: u16, image: &mut [u8]) -> Option<c_ulong> {
        let display = self.handle;
        let rows = image.len() / (usize::from(width) * BYTES_PER_PIXEL);
        let (columns, rows) = (width.into(), c_uint::try_from(rows).unwrap_or(c_uint::MAX));
        // SAFETY: the display is open, here and in each call below.
        let screen = unsafe { (self.default_screen)(display) };
        // SAFETY: the screen is the default one of this display.
        let root = unsafe { (self.root_window)(display, screen) };
        // SAFETY: as above.
        let black = unsafe { (self.black_pixel)(display, screen) };
        // SAFETY: as above.
        let white = unsafe { (self.white_pixel)(display, screen) };
        // SAFETY: the parent is the root window of this screen.
        let window = unsafe {
            (self.create_simple_window)(display, root, 80, 80, columns, rows, 0, black, white)
        };
        // SAFETY: the name is a C string.
        unsafe { (self.store_name)(display, window, name.as_ptr()) };
        // SAFETY: the window was made above.
        unsafe { (self.map_window)(display, window) };
        // SAFETY: the display is open.
        unsafe { (self.flush)(display) };
        // SAFETY: the screen is the default one of this display.
        let visual = unsafe { (self.default_visual)(display, screen) };
        // SAFETY: as above.
        let gc = unsafe { (self.default_gc)(display, screen) };
        // SAFETY: the buffer has 4 bytes for each pixel, the most Xlib uses at this depth, and
        // 0 asks Xlib to compute the row length.
        let ximage = unsafe {
            (self.create_image)(
                display,
                visual,
                DEPTH,
                Z_PIXMAP,
                0,
                image.as_mut_ptr().cast(),
                columns,
                rows,
                ROW_PAD_BITS,
                0,
            )
        };
        if ximage.is_null() {
            return None;
        }
        // SAFETY: the image covers the whole rectangle and its data is live.
        unsafe { (self.put_image)(display, window, gc, ximage, 0, 0, 0, 0, columns, rows) };
        // SAFETY: the display is open.
        unsafe { (self.flush)(display) };
        Some(window)
    }

    /// Destroys the window and closes the connection.
    pub(crate) fn close(self, window: c_ulong) {
        // SAFETY: the display is open and the window belongs to it.
        unsafe { (self.destroy_window)(self.handle, window) };
        // SAFETY: the display is open and not used again.
        unsafe { (self.close)(self.handle) };
    }
}
