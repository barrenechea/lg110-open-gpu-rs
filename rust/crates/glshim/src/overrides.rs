//! The EGL functions that take the place of the ones in `libEGL.so.1`.

use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use crate::copier;
use crate::hook;
use crate::x11::{self, DISPLAY, Xlib};
use crate::{EGL, Handle, log, shim};

const EGL_NONE: c_int = 0x3038;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_PBUFFER_BIT: c_int = 0x0001;
const EGL_WINDOW_BIT: c_int = 0x0004;
const EGL_WIDTH: c_int = 0x3057;
const EGL_HEIGHT: c_int = 0x3056;
const ANSWERED_ATTRIBUTE: c_int = 0x3030;
const EGL_PLATFORM_X11: c_uint = 0x31D5;
const EGL_PLATFORM_SURFACELESS_MESA: c_uint = 0x31DD;
const FRAMES_FOR_EACH_LOG: c_int = 300;

static FRAMES: AtomicI32 = AtomicI32::new(0);
static WINDOW: AtomicU64 = AtomicU64::new(0);

type Finish = unsafe extern "C" fn();
type GetConfigAttribute = unsafe extern "C" fn(Handle, Handle, c_int, *mut c_int) -> c_uint;

#[expect(
    clippy::as_conversions,
    reason = "a function item has no other conversion to an address"
)]
fn address_of(name: &CStr) -> *mut c_void {
    match name.to_bytes() {
        b"eglGetDisplay" => get_display as *mut c_void,
        b"eglGetPlatformDisplay" | b"eglGetPlatformDisplayEXT" => {
            get_platform_display as *mut c_void
        }
        b"eglGetProcAddress" => get_proc_address as *mut c_void,
        b"eglChooseConfig" => choose_config as *mut c_void,
        b"eglCreateWindowSurface" => create_window_surface as *mut c_void,
        b"eglCreatePlatformWindowSurface" | b"eglCreatePlatformWindowSurfaceEXT" => {
            create_platform_window_surface as *mut c_void
        }
        b"eglSwapBuffers" => swap_buffers as *mut c_void,
        b"eglGetConfigAttrib" => get_config_attribute as *mut c_void,
        _ => ptr::null_mut(),
    }
}

/// Returns our function for a name and logs which hook gave it, or returns null.
///
/// # Safety
///
/// `name` must be null or a C string.
pub(crate) unsafe fn find(name: *const c_char, hook: &str) -> *mut c_void {
    if name.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller promises a C string.
    let name = unsafe { CStr::from_ptr(name) };
    let ours = address_of(name);
    if !ours.is_null() {
        log(format_args!(
            "{hook} hook: {}->ours",
            name.to_string_lossy()
        ));
    }
    ours
}

#[unsafe(export_name = "gshim_eglGetProcAddress")]
unsafe extern "C" fn get_proc_address(name: *const c_char) -> *mut c_void {
    // SAFETY: the app passes null or a C string to eglGetProcAddress.
    let ours = unsafe { find(name, "gpa") };
    if !ours.is_null() {
        return ours;
    }
    let Some(real) = shim().get_proc_address else {
        return ptr::null_mut();
    };
    // SAFETY: the name goes to the driver as the app gave it.
    unsafe { real(name) }
}

/// Formats a pointer as `%p` of glibc does.
fn pointer_text(pointer: *mut c_void) -> String {
    if pointer.is_null() {
        "(nil)".to_owned()
    } else {
        format!("{pointer:p}")
    }
}

fn open_surfaceless(native: *mut c_void, attributes: *const c_int) -> Handle {
    let Some(real) = shim().get_platform_display else {
        return ptr::null_mut();
    };
    // SAFETY: the surfaceless platform does not read the native pointer. The list is null or the
    // one of the app, and one with the other item size is passed on as in demos/GLSHIM.c.
    unsafe { real(EGL_PLATFORM_SURFACELESS_MESA, native, attributes) }
}

#[unsafe(export_name = "gshim_eglGetDisplay")]
extern "C" fn get_display(native: *mut c_void) -> Handle {
    if !native.is_null() {
        DISPLAY.store(native, Ordering::Release);
        log(format_args!("eglGetDisplay(Xdpy={native:p})->SURFACELESS"));
    }
    open_surfaceless(ptr::null_mut(), ptr::null())
}

#[unsafe(export_name = "gshim_eglGetPlatformDisplay")]
extern "C" fn get_platform_display(
    platform: c_uint,
    native: *mut c_void,
    attributes: *const c_int,
) -> Handle {
    if platform == EGL_PLATFORM_SURFACELESS_MESA {
        return open_surfaceless(native, attributes);
    }
    if platform == EGL_PLATFORM_X11 && !native.is_null() {
        DISPLAY.store(native, Ordering::Release);
    }
    let native = pointer_text(native);
    log(format_args!(
        "eglGetPlatformDisplay(0x{platform:x},{native})->SURFACELESS"
    ));
    open_surfaceless(ptr::null_mut(), ptr::null())
}

/// Copies an attribute list and asks for pbuffer configs in place of window configs.
///
/// # Safety
///
/// `attributes` must point to pairs that end with `EGL_NONE`.
unsafe fn ask_for_pbuffer(attributes: *const c_int) -> Vec<c_int> {
    let mut list = Vec::new();
    let mut has_surface_type = false;
    let mut next = attributes;
    loop {
        // SAFETY: the caller promises pairs up to EGL_NONE, and that was not read yet.
        let key = unsafe { next.read() };
        if key == EGL_NONE {
            break;
        }
        // SAFETY: a value follows each key.
        let value = unsafe { next.add(1) };
        // SAFETY: another key or EGL_NONE follows each value.
        next = unsafe { value.add(1) };
        // SAFETY: the value is inside the list.
        let value = unsafe { value.read() };
        if key == EGL_SURFACE_TYPE {
            has_surface_type = true;
            log(format_args!("chooseConfig WINDOW->PBUFFER"));
            list.extend([key, (value & !EGL_WINDOW_BIT) | EGL_PBUFFER_BIT]);
        } else {
            list.extend([key, value]);
        }
    }
    if !has_surface_type {
        list.extend([EGL_SURFACE_TYPE, EGL_PBUFFER_BIT]);
        log(format_args!("chooseConfig 追加 SURFACE_TYPE=PBUFFER"));
    }
    list.push(EGL_NONE);
    list
}

#[unsafe(export_name = "gshim_eglChooseConfig")]
unsafe extern "C" fn choose_config(
    display: Handle,
    attributes: *const c_int,
    configs: *mut Handle,
    size: c_int,
    count: *mut c_int,
) -> c_uint {
    let Some(real) = shim().choose_config else {
        return 0;
    };
    if attributes.is_null() {
        // SAFETY: every argument goes to the driver as the app gave it.
        return unsafe { real(display, attributes, configs, size, count) };
    }
    // SAFETY: EGL requires this form of the list of the app.
    let list = unsafe { ask_for_pbuffer(attributes) };
    // SAFETY: the list ends with EGL_NONE, and the rest is as the app gave it.
    unsafe { real(display, list.as_ptr(), configs, size, count) }
}

fn create_pbuffer(display: Handle, config: Handle) -> Handle {
    let shim = shim();
    let Some(real) = shim.create_pbuffer else {
        return ptr::null_mut();
    };
    let (width, height) = (shim.settings.width, shim.settings.height);
    let window = WINDOW.load(Ordering::Acquire);
    log(format_args!(
        "createWindowSurface(x11win=0x{window:x})->pbuffer {width}x{height}"
    ));
    let list = [EGL_WIDTH, width, EGL_HEIGHT, height, EGL_NONE];
    // SAFETY: the handles are the ones of the app, and the list ends with EGL_NONE.
    unsafe { real(display, config, list.as_ptr()) }
}

#[unsafe(export_name = "gshim_eglCreateWindowSurface")]
extern "C" fn create_window_surface(
    display: Handle,
    config: Handle,
    window: c_ulong,
    _attributes: *const c_int,
) -> Handle {
    WINDOW.store(window, Ordering::Release);
    create_pbuffer(display, config)
}

#[unsafe(export_name = "gshim_eglCreatePlatformWindowSurface")]
unsafe extern "C" fn create_platform_window_surface(
    display: Handle,
    config: Handle,
    window: *const u32,
    _attributes: *const c_int,
) -> Handle {
    // SAFETY: the app passes null or a pointer to its window. An XCB window has 32 bits. An Xlib
    // one has 64, and X uses the low 32, which come first on both targets.
    if let Some(window) = unsafe { window.as_ref() } {
        WINDOW.store((*window).into(), Ordering::Release);
    }
    create_pbuffer(display, config)
}

#[unsafe(export_name = "gshim_eglGetConfigAttrib")]
unsafe extern "C" fn get_config_attribute(
    display: Handle,
    config: Handle,
    attribute: c_int,
    value: *mut c_int,
) -> c_uint {
    let x_display = DISPLAY.load(Ordering::Acquire);
    // EGL_NATIVE_VISUAL_ID is 0x302E in EGL/egl.h. demos/GLSHIM.c:203 takes 0x3030 for it, which
    // is no EGL attribute, so a real query still goes to the driver.
    if attribute == ANSWERED_ATTRIBUTE && !x_display.is_null() && !value.is_null() {
        if let Some(xlib) = Xlib::get() {
            // SAFETY: the app gave this display to EGL or Xlib and keeps it open.
            let id = low_word(unsafe { xlib.default_visual_id(x_display) });
            // SAFETY: the pointer is not null, and EGL requires it to be writable.
            unsafe { value.write(id) };
            log(format_args!(
                "getConfigAttrib NATIVE_VISUAL_ID -> X 默认 visual 0x{id:x}"
            ));
            return 1;
        }
        x11::log_missing();
    }
    // SAFETY: the type is the declaration of this function in EGL/egl.h.
    let real: Option<GetConfigAttribute> =
        unsafe { hook::real_entry(EGL.load(Ordering::Acquire), c"eglGetConfigAttrib") };
    let Some(real) = real else {
        return 0;
    };
    // SAFETY: every argument goes to the driver as the app gave it.
    unsafe { real(display, config, attribute, value) }
}

/// Keeps the low 32 bits of an X identifier, which has no more.
fn low_word(id: c_ulong) -> c_int {
    let [first, second, third, fourth, ..] = id.to_le_bytes();
    c_int::from_le_bytes([first, second, third, fourth])
}

#[unsafe(export_name = "gshim_eglSwapBuffers")]
extern "C" fn swap_buffers(_display: Handle, _surface: Handle) -> c_uint {
    let shim = shim();
    let frame = FRAMES.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    // SAFETY: the type is the declaration of this function in GLES2/gl2.h.
    if let Some(finish) = unsafe { shim.gl_entry::<Finish>(c"glFinish") } {
        // SAFETY: glFinish takes no pointer. demos/GLSHIM.c calls it without a context too.
        unsafe { finish() };
    }
    let display = DISPLAY.load(Ordering::Acquire);
    let window = WINDOW.load(Ordering::Acquire);
    if shim.settings.show != 0
        && !display.is_null()
        && window != 0
        && frame % shim.settings.every == 0
    {
        // SAFETY: the app gave this display to EGL or Xlib, and this window to EGL.
        unsafe { copier::show_frame(shim, display, window, frame) };
    }
    if frame % FRAMES_FOR_EACH_LOG == 0 {
        log(format_args!("frames={frame}"));
    }
    1
}
