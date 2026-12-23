//! The Xlib of the app, and the `XGetVisualInfo` that falls back to the default visual.

use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::{Handle, hook, log};

const TRUE_COLOR: c_int = 4;
const VISUAL_ID_MASK: c_long = 1;

pub(crate) static DISPLAY: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static XLIB: OnceLock<Xlib> = OnceLock::new();

type OnDisplay = unsafe extern "C" fn(Handle) -> c_int;
type ScreenVisual = unsafe extern "C" fn(Handle, c_int) -> *mut Visual;
type ScreenNumber = unsafe extern "C" fn(Handle, c_int) -> c_int;
type VisualId = unsafe extern "C" fn(*mut Visual) -> c_ulong;
type CreateGc = unsafe extern "C" fn(Handle, c_ulong, c_ulong, *mut c_void) -> Handle;
type CreateImage = unsafe extern "C" fn(
    Handle,
    *mut Visual,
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
type GetImage =
    unsafe extern "C" fn(Handle, c_ulong, c_int, c_int, c_uint, c_uint, c_ulong, c_int) -> Handle;
type GetPixel = unsafe extern "C" fn(Handle, c_int, c_int) -> c_ulong;
type DestroyImage = unsafe extern "C" fn(Handle) -> c_int;
type GetVisualInfo =
    unsafe extern "C" fn(Handle, c_long, *mut VisualInfo, *mut c_int) -> *mut VisualInfo;

#[repr(C)]
pub(crate) struct Visual {
    extension: *mut c_void,
    id: c_ulong,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    bits_per_rgb: c_int,
    map_entries: c_int,
}

#[repr(C)]
pub(crate) struct VisualInfo {
    visual: *mut Visual,
    id: c_ulong,
    screen: c_int,
    depth: c_int,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    colormap_size: c_int,
    bits_per_rgb: c_int,
}

pub(crate) struct Xlib {
    default_screen: OnDisplay,
    default_visual: ScreenVisual,
    default_depth: ScreenNumber,
    display_cells: ScreenNumber,
    display_planes: ScreenNumber,
    visual_id: VisualId,
    pub(crate) create_gc: CreateGc,
    pub(crate) create_image: CreateImage,
    pub(crate) put_image: PutImage,
    pub(crate) flush: OnDisplay,
    pub(crate) get_image: GetImage,
    pub(crate) get_pixel: GetPixel,
    pub(crate) destroy_image: DestroyImage,
}

impl Xlib {
    /// Returns the Xlib that the app has loaded.
    pub(crate) fn get() -> Option<&'static Self> {
        if let Some(xlib) = XLIB.get() {
            return Some(xlib);
        }
        let xlib = Self::find()?;
        Some(XLIB.get_or_init(|| xlib))
    }

    fn find() -> Option<Self> {
        // SAFETY: the type is the declaration of this function in X11/Xlib.h or X11/Xutil.h,
        // here and in each lookup below.
        let default_screen = unsafe { entry(c"XDefaultScreen") }?;
        Some(Self {
            default_screen,
            // SAFETY: as above.
            default_visual: unsafe { entry(c"XDefaultVisual") }?,
            // SAFETY: as above.
            default_depth: unsafe { entry(c"XDefaultDepth") }?,
            // SAFETY: as above.
            display_cells: unsafe { entry(c"XDisplayCells") }?,
            // SAFETY: as above.
            display_planes: unsafe { entry(c"XDisplayPlanes") }?,
            // SAFETY: as above.
            visual_id: unsafe { entry(c"XVisualIDFromVisual") }?,
            // SAFETY: as above.
            create_gc: unsafe { entry(c"XCreateGC") }?,
            // SAFETY: as above.
            create_image: unsafe { entry(c"XCreateImage") }?,
            // SAFETY: as above.
            put_image: unsafe { entry(c"XPutImage") }?,
            // SAFETY: as above.
            flush: unsafe { entry(c"XFlush") }?,
            // SAFETY: as above.
            get_image: unsafe { entry(c"XGetImage") }?,
            // SAFETY: as above.
            get_pixel: unsafe { entry(c"XGetPixel") }?,
            // SAFETY: as above.
            destroy_image: unsafe { entry(c"XDestroyImage") }?,
        })
    }

    /// Returns the default visual of the default screen.
    ///
    /// # Safety
    ///
    /// `display` must be an open display.
    pub(crate) unsafe fn default_visual(&self, display: Handle) -> *mut Visual {
        // SAFETY: the caller promises an open display.
        let screen = unsafe { (self.default_screen)(display) };
        // SAFETY: the screen is the default one of this display.
        unsafe { (self.default_visual)(display, screen) }
    }

    /// Returns the ID of the default visual.
    ///
    /// # Safety
    ///
    /// `display` must be an open display.
    pub(crate) unsafe fn default_visual_id(&self, display: Handle) -> c_ulong {
        // SAFETY: the caller promises an open display.
        let visual = unsafe { self.default_visual(display) };
        // SAFETY: the visual is one of this display.
        unsafe { (self.visual_id)(visual) }
    }

    /// Describes the default visual as a true color one, in memory that `XFree` frees.
    ///
    /// # Safety
    ///
    /// `display` must be an open display.
    unsafe fn describe_default_visual(&self, display: Handle) -> *mut VisualInfo {
        // SAFETY: calloc has no preconditions.
        let info: *mut VisualInfo = unsafe { libc::calloc(1, size_of::<VisualInfo>()) }.cast();
        if info.is_null() {
            return info;
        }
        // SAFETY: the caller promises an open display.
        let screen = unsafe { (self.default_screen)(display) };
        // SAFETY: the screen is the default one of this display.
        let visual = unsafe { (self.default_visual)(display, screen) };
        // SAFETY: Xlib keeps the visual alive as long as the display.
        let masks = unsafe { &*visual };
        let description = VisualInfo {
            visual,
            // SAFETY: the visual is one of this display.
            id: unsafe { (self.visual_id)(visual) },
            screen,
            // SAFETY: the screen is one of this display.
            depth: unsafe { (self.default_depth)(display, screen) },
            class: TRUE_COLOR,
            red_mask: masks.red_mask,
            green_mask: masks.green_mask,
            blue_mask: masks.blue_mask,
            // SAFETY: the screen is one of this display.
            colormap_size: unsafe { (self.display_cells)(display, screen) },
            // SAFETY: the screen is one of this display.
            bits_per_rgb: unsafe { (self.display_planes)(display, screen) },
        };
        // SAFETY: calloc returned room for one struct with the alignment of any type.
        unsafe { info.write(description) };
        info
    }
}

/// Looks up a function in the libraries the app has loaded.
///
/// # Safety
///
/// `F` must be an `extern "C"` function pointer type with the signature of the function
/// called `name`.
unsafe fn entry<F: Copy>(name: &CStr) -> Option<F> {
    // SAFETY: the caller promises that F is the type of this function.
    unsafe { hook::real_entry(libc::RTLD_DEFAULT, name) }
}

/// Logs that the app has no complete Xlib.
pub(crate) fn log_missing() {
    log(format_args!("no Xlib"));
}

#[unsafe(export_name = "XGetVisualInfo")]
unsafe extern "C" fn get_visual_info(
    display: Handle,
    mask: c_long,
    template: *mut VisualInfo,
    count: *mut c_int,
) -> *mut VisualInfo {
    // SAFETY: the type is the declaration of this function in X11/Xutil.h. RTLD_NEXT skips
    // the export of this library.
    let real: Option<GetVisualInfo> =
        unsafe { hook::real_entry(libc::RTLD_NEXT, c"XGetVisualInfo") };
    if !count.is_null() {
        // SAFETY: Xlib requires a pointer that can be written, and the app may not have set it.
        unsafe { count.write(0) };
    }
    if let Some(real) = real {
        // SAFETY: every argument goes to Xlib as the app gave it.
        let found = unsafe { real(display, mask, template, count) };
        // SAFETY: as above, and the count was set here.
        if !found.is_null() && !count.is_null() && unsafe { count.read() } > 0 {
            return found;
        }
    }
    let id = if template.is_null() || mask & VISUAL_ID_MASK == 0 {
        0
    } else {
        // SAFETY: the app sets the fields its mask names, and may leave the others unset.
        unsafe { (*template).id }
    };
    log(format_args!(
        "XGetVisualInfo(mask=0x{mask:x},tmpl_vid=0x{id:x}) 空命中 -> 兜底 X 默认 visual"
    ));
    if DISPLAY.load(Ordering::Acquire).is_null() {
        DISPLAY.store(display, Ordering::Release);
    }
    let Some(xlib) = Xlib::get() else {
        log_missing();
        return ptr::null_mut();
    };
    // SAFETY: the app passes an open display to Xlib.
    let info = unsafe { xlib.describe_default_visual(display) };
    if !count.is_null() && !info.is_null() {
        // SAFETY: as for the write above.
        unsafe { count.write(1) };
    }
    info
}
