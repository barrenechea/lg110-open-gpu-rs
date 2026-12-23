//! Puts an X11 EGL program on the LG110 with `LD_PRELOAD`, the port of `demos/GLSHIM.c`.
//!
//! The desktop of the test bench runs on llvmpipe, so an X client cannot reach the GPU. The
//! shim hooks `dlsym`, gives the program a surfaceless display and pbuffers, and copies the
//! frames back into the X window.
//!
//! The hook runs before `main` and inside other constructors, so its path allocates nothing
//! for a name it does not take over, and no function here waits for the constructor.

mod copier;
mod hook;
mod overrides;
mod readback;
mod x11;

use std::env;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_uint, c_void};
use std::fmt::Arguments;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStringExt as _;
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, Ordering};

type Handle = *mut c_void;
type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetPlatformDisplay = unsafe extern "C" fn(c_uint, *mut c_void, *const c_int) -> Handle;
type ChooseConfig =
    unsafe extern "C" fn(Handle, *const c_int, *mut Handle, c_int, *mut c_int) -> c_uint;
type CreatePbufferSurface = unsafe extern "C" fn(Handle, Handle, *const c_int) -> Handle;

static EGL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static SHIM: OnceLock<Shim> = OnceLock::new();
static NOT_LOADED: Shim = Shim {
    get_proc_address: None,
    get_platform_display: None,
    choose_config: None,
    create_pbuffer: None,
    settings: Settings::DEFAULT,
};

struct Settings {
    width: c_int,
    height: c_int,
    show: c_int,
    every: c_int,
    verify: c_int,
    verify_every: c_int,
    dump: Option<OsString>,
    dump_at: c_int,
}

impl Settings {
    const DEFAULT: Self = Self {
        width: 800,
        height: 600,
        show: 0,
        every: 2,
        verify: 0,
        verify_every: 30,
        dump: None,
        dump_at: 64,
    };

    fn from_environment() -> Self {
        let default = Self::DEFAULT;
        let verify_every = number("GLSHIM_VEVERY", default.verify_every);
        Self {
            width: number("GLSHIM_W", default.width),
            height: number("GLSHIM_H", default.height),
            show: number("GLSHIM_SHOW", default.show),
            every: number("GLSHIM_EVERY", default.every).max(1),
            verify: number("GLSHIM_VERIFY", default.verify),
            verify_every: if verify_every < 1 {
                default.verify_every
            } else {
                verify_every
            },
            dump: env::var_os("GLSHIM_DUMP"),
            dump_at: number("GLSHIM_DUMP_AT", default.dump_at),
        }
    }
}

/// Reads a number as C does, or returns the default for a variable that is not set.
fn number(name: &str, default: c_int) -> c_int {
    env::var_os(name)
        .and_then(|value| CString::new(value.into_vec()).ok())
        // SAFETY: the value is a C string.
        .map_or(default, |value| unsafe { libc::atoi(value.as_ptr()) })
}

struct Shim {
    get_proc_address: Option<GetProcAddress>,
    get_platform_display: Option<GetPlatformDisplay>,
    choose_config: Option<ChooseConfig>,
    create_pbuffer: Option<CreatePbufferSurface>,
    settings: Settings,
}

impl Shim {
    /// Looks up a GL function in the driver.
    ///
    /// # Safety
    ///
    /// `F` must be an `extern "C"` function pointer type with the signature of the function
    /// called `name`.
    unsafe fn gl_entry<F: Copy>(&self, name: &CStr) -> Option<F> {
        // SAFETY: the name is a C string.
        let address = unsafe { self.get_proc_address?(name.as_ptr()) };
        // SAFETY: the caller promises that F is the type of this function.
        unsafe { hook::cast_entry(address) }
    }
}

/// Returns the loaded shim, or an empty one before its constructor ran.
fn shim() -> &'static Shim {
    SHIM.get().unwrap_or(&NOT_LOADED)
}

/// Writes one line of byte strings to stderr.
fn log_bytes(parts: &[&[u8]]) {
    let mut line = b"[glshim] ".to_vec();
    line.extend(parts.concat());
    line.push(b'\n');
    drop(io::stderr().write_all(&line));
}

/// Writes one line of text to stderr.
fn log(text: Arguments<'_>) {
    log_bytes(&[text.to_string().as_bytes()]);
}

extern "C" fn load() {
    // SAFETY: the name is a C string, and the initializers are the ones the app would run.
    let egl = unsafe { libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    if egl.is_null() {
        // SAFETY: dlerror has no preconditions.
        let message = unsafe { libc::dlerror() };
        // SAFETY: dlopen has just failed on this thread, so dlerror returned a C string.
        let message = unsafe { CStr::from_ptr(message) };
        log_bytes(&[b"dlopen libEGL.so.1 FAIL ", message.to_bytes()]);
        return;
    }
    EGL.store(egl, Ordering::Release);
    // SAFETY: the handle is open, and the type is the declaration in EGL/egl.h.
    let get_proc_address: Option<GetProcAddress> =
        unsafe { hook::real_entry(egl, c"eglGetProcAddress") };
    // SAFETY: as above, but EGL/egl.h declares 8-byte list items. The pointer has the same ABI.
    let core: Option<GetPlatformDisplay> =
        unsafe { hook::real_entry(egl, c"eglGetPlatformDisplay") };
    // SAFETY: as above, with the declaration in EGL/eglext.h.
    let extension = unsafe { hook::real_entry(egl, c"eglGetPlatformDisplayEXT") };
    let mut shim = Shim {
        get_proc_address,
        get_platform_display: extension.or(core),
        // SAFETY: as above.
        choose_config: unsafe { hook::real_entry(egl, c"eglChooseConfig") },
        // SAFETY: as above.
        create_pbuffer: unsafe { hook::real_entry(egl, c"eglCreatePbufferSurface") },
        settings: Settings::from_environment(),
    };
    if shim.get_platform_display.is_none() {
        // SAFETY: as above.
        shim.get_platform_display = unsafe { shim.gl_entry(c"eglGetPlatformDisplayEXT") };
    }
    let settings = &shim.settings;
    log(format_args!(
        "v4 ready hook_dlsym={} plat={} pbuf={}x{} show={} every={}",
        if hook::real_dlsym().is_null() {
            "OFF"
        } else {
            "on"
        },
        if shim.get_platform_display.is_some() {
            "surfaceless"
        } else {
            "MISSING"
        },
        settings.width,
        settings.height,
        settings.show,
        settings.every,
    ));
    if shim.get_platform_display.is_none() {
        log(format_args!("FATAL no eglGetPlatformDisplay entry"));
    }
    drop(SHIM.set(shim));
}

#[used]
#[unsafe(link_section = ".init_array")]
static LOAD: extern "C" fn() = load;
