//! Surfaceless EGL setup, the OpenGL ES 2.0 calls, and the library loader and output helpers
//! that the demos share.
//!
//! The libraries are opened at run time, as `demos/CORNER.c` and `demos/SHOW.c` do.
//! The `eglGetProcAddress` calls keep the order of the C, since the EGL library sees them.

use std::env;
use std::ffi::{CStr, c_char, c_float, c_int, c_uint, c_void};
use std::fmt::Arguments;
use std::io::{self, Write as _};
use std::marker::PhantomData;
use std::os::unix::ffi::OsStringExt;
use std::process::ExitCode;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

const EGL_OPENGL_ES_API: c_uint = 0x30A0;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_PBUFFER_BIT: c_int = 0x0001;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_ES2_BIT: c_int = 0x0004;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_NONE: c_int = 0x3038;
const EGL_CONTEXT_CLIENT_VERSION: c_int = 0x3098;
const EGL_WIDTH: c_int = 0x3057;
const EGL_HEIGHT: c_int = 0x3056;
const EGL_PLATFORM_SURFACELESS_MESA: c_uint = 0x31DD;

const GL_COLOR_BUFFER_BIT: c_uint = 0x4000;
const GL_RGBA: c_uint = 0x1908;
const GL_UNSIGNED_BYTE: c_uint = 0x1401;
const GL_SCISSOR_TEST: c_uint = 0x0C11;
const GL_TEXTURE_2D: c_uint = 0x0DE1;
const GL_TEXTURE_MAG_FILTER: c_uint = 0x2800;
const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
const GL_NEAREST: c_int = 0x2600;
const GL_TEXTURE_WRAP_S: c_uint = 0x2802;
const GL_TEXTURE_WRAP_T: c_uint = 0x2803;
const GL_CLAMP_TO_EDGE: c_int = 0x812F;
const GL_FRAMEBUFFER: c_uint = 0x8D40;
const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8CD5;

type Handle = *mut c_void;
type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetPlatformDisplay = unsafe extern "C" fn(c_uint, *mut c_void, *const c_int) -> Handle;
type Initialize = unsafe extern "C" fn(Handle, *mut c_int, *mut c_int) -> c_uint;
type BindApi = unsafe extern "C" fn(c_uint) -> c_uint;
type ChooseConfig =
    unsafe extern "C" fn(Handle, *const c_int, *mut Handle, c_int, *mut c_int) -> c_uint;
type CreateContext = unsafe extern "C" fn(Handle, Handle, Handle, *const c_int) -> Handle;
type CreatePbufferSurface = unsafe extern "C" fn(Handle, Handle, *const c_int) -> Handle;
type MakeCurrent = unsafe extern "C" fn(Handle, Handle, Handle, Handle) -> c_uint;

type ClearColor = unsafe extern "C" fn(c_float, c_float, c_float, c_float);
type TakesEnum = unsafe extern "C" fn(c_uint);
type Finish = unsafe extern "C" fn();
type Rectangle = unsafe extern "C" fn(c_int, c_int, c_int, c_int);
type ReadPixels = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_uint, c_uint, *mut c_void);
type GetError = unsafe extern "C" fn() -> c_uint;
type Generate = unsafe extern "C" fn(c_int, *mut c_uint);
type Bind = unsafe extern "C" fn(c_uint, c_uint);
type TexImage2d =
    unsafe extern "C" fn(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
type TexParameter = unsafe extern "C" fn(c_uint, c_uint, c_int);
type FramebufferTexture2d = unsafe extern "C" fn(c_uint, c_uint, c_uint, c_uint, c_int);
type CheckFramebufferStatus = unsafe extern "C" fn(c_uint) -> c_uint;

/// Writes one line of byte strings to stdout.
pub fn print_line(parts: &[&[u8]]) {
    let mut line = parts.concat();
    line.push(b'\n');
    drop(io::stdout().write_all(&line));
}

/// Writes one line of text to stdout.
pub fn print_text(line: Arguments<'_>) {
    print_line(&[line.to_string().as_bytes()]);
}

/// Returns the platform name that the demos print.
#[must_use]
pub fn platform_name() -> Vec<u8> {
    env::var_os("LAB_PLATFORM")
        .filter(|name| !name.is_empty())
        .map_or_else(|| b"surfaceless".to_vec(), OsStringExt::into_vec)
}

/// Casts a symbol address to the function pointer type `F`.
///
/// # Safety
///
/// `F` must be an `extern "C"` function pointer type with the signature of the function
/// at `address`.
unsafe fn cast_entry<F: Copy>(address: *mut c_void) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    if address.is_null() {
        return None;
    }
    // SAFETY: the caller promises that F is the type of the function here, and the
    // sizes are equal.
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&address) })
}

#[derive(Debug)]
pub struct Library {
    handle: Handle,
}

impl Library {
    /// Opens a library for the rest of the process.
    ///
    /// # Safety
    ///
    /// The initializers of the library must be safe to run.
    #[must_use]
    pub unsafe fn open(name: &CStr) -> Option<Self> {
        // SAFETY: the name is a C string, and the caller vouches for the initializers.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
        (!handle.is_null()).then_some(Self { handle })
    }

    fn symbol(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the handle comes from dlopen and is never closed.
        unsafe { libc::dlsym(self.handle, name.as_ptr()) }
    }

    /// Looks up a function.
    ///
    /// # Safety
    ///
    /// `F` must be an `extern "C"` function pointer type with the signature of the function
    /// called `name`.
    #[must_use]
    pub unsafe fn entry<F: Copy>(&self, name: &CStr) -> Option<F> {
        // SAFETY: the caller promises that F is the type of this function.
        unsafe { cast_entry(self.symbol(name)) }
    }
}

fn last_loader_error() -> Vec<u8> {
    // SAFETY: dlerror takes no arguments.
    let message = unsafe { libc::dlerror() };
    if message.is_null() {
        return b"(null)".to_vec();
    }
    // SAFETY: a non-null dlerror result is a C string that lives until the next dl call.
    unsafe { CStr::from_ptr(message) }.to_bytes().to_vec()
}

#[derive(Debug)]
struct Libraries {
    egl: Library,
    gles: Option<Library>,
}

impl Libraries {
    fn open() -> Result<Self, SetupError> {
        // SAFETY: the EGL library of the system is made to be opened by any program.
        let egl = unsafe { Library::open(c"libEGL.so.1") };
        // SAFETY: as above, for the OpenGL ES library.
        let gles = unsafe { Library::open(c"libGLESv2.so.2") };
        let egl = egl.ok_or_else(|| SetupError::OpenEgl(last_loader_error()))?;
        Ok(Self { egl, gles })
    }

    fn symbol(&self, name: &CStr) -> *mut c_void {
        [Some(&self.egl), self.gles.as_ref()]
            .into_iter()
            .flatten()
            .map(|library| library.symbol(name))
            .find(|address| !address.is_null())
            .unwrap_or(ptr::null_mut())
    }
}

#[derive(Debug)]
pub enum SetupError {
    OpenEgl(Vec<u8>),
    Entry,
    Initialize,
    Config,
    ContextOrSurface,
    MakeCurrent,
    GlEntry,
}

impl SetupError {
    /// Prints the failure line of the demo called `tag` and returns its exit code.
    pub fn report(&self, tag: &str) -> ExitCode {
        let (text, detail): (&str, &[u8]) = match self {
            Self::OpenEgl(message) => ("EGL_DLOPEN=FAIL ", message),
            Self::Entry => ("EGL_ENTRY=FAIL", b""),
            Self::Initialize => ("EGL_INIT=FAIL", b""),
            Self::Config => ("EGL_CONFIG=FAIL", b""),
            Self::ContextOrSurface => ("EGL_CTX/SURF=FAIL", b""),
            Self::MakeCurrent => ("MAKECURRENT=FAIL", b""),
            Self::GlEntry => ("GL_ENTRY=FAIL", b""),
        };
        print_line(&[tag.as_bytes(), b" ", text.as_bytes(), detail]);
        ExitCode::from(2)
    }
}

struct EglEntries {
    initialize: Initialize,
    bind_api: Option<BindApi>,
    choose_config: ChooseConfig,
    create_context: CreateContext,
    create_pbuffer: CreatePbufferSurface,
    get_proc_address: Option<GetProcAddress>,
    platform_display: GetPlatformDisplay,
    make_current: MakeCurrent,
}

impl EglEntries {
    /// Looks up the entry points, or returns `None` when a required one is missing.
    fn load(libraries: &Libraries) -> Option<Self> {
        let get_proc_address = libraries.symbol(c"eglGetProcAddress");
        // SAFETY: the type is the signature of this function in EGL 1.5.
        let get_proc_address = unsafe { cast_entry::<GetProcAddress>(get_proc_address) };
        let mut platform_display = proc_address(get_proc_address, c"eglGetPlatformDisplayEXT");
        if platform_display.is_null() {
            platform_display = libraries.symbol(c"eglGetPlatformDisplay");
        }
        if libraries.symbol(c"eglGetDisplay").is_null() {
            return None;
        }
        Some(Self {
            // SAFETY: the type is the signature of this function in EGL 1.5.
            initialize: unsafe { cast_entry(libraries.symbol(c"eglInitialize")) }?,
            // SAFETY: as above.
            bind_api: unsafe { cast_entry(libraries.symbol(c"eglBindAPI")) },
            // SAFETY: as above.
            choose_config: unsafe { cast_entry(libraries.symbol(c"eglChooseConfig")) }?,
            // SAFETY: as above.
            create_context: unsafe { cast_entry(libraries.symbol(c"eglCreateContext")) }?,
            // SAFETY: as above.
            create_pbuffer: unsafe { cast_entry(libraries.symbol(c"eglCreatePbufferSurface")) }?,
            get_proc_address,
            // SAFETY: the EXT and the core function differ only in the type of the
            // attributes, and this crate passes a null pointer.
            platform_display: unsafe { cast_entry(platform_display) }?,
            // SAFETY: the type is the signature of this function in EGL 1.5.
            make_current: unsafe { cast_entry(libraries.symbol(c"eglMakeCurrent")) }?,
        })
    }
}

/// Claims the one context of the process, or returns false when it is taken.
fn claim_context() -> bool {
    static IS_CLAIMED: AtomicBool = AtomicBool::new(false);
    !IS_CLAIMED.swap(true, Ordering::Relaxed)
}

#[derive(Debug)]
pub struct Surfaceless {
    get_proc_address: Option<GetProcAddress>,
    make_current: MakeCurrent,
    display: Handle,
}

impl Surfaceless {
    /// Makes the one context of the process current on a pbuffer of the given size.
    ///
    /// # Errors
    ///
    /// Returns the first setup step that failed. A second call in the process fails as [`SetupError::MakeCurrent`].
    pub fn new(width: i32, height: i32) -> Result<Self, SetupError> {
        if !claim_context() {
            return Err(SetupError::MakeCurrent);
        }
        let libraries = Libraries::open()?;
        let egl = EglEntries::load(&libraries).ok_or(SetupError::Entry)?;

        // SAFETY: the default display and an empty attribute list are valid here.
        let display = unsafe {
            (egl.platform_display)(EGL_PLATFORM_SURFACELESS_MESA, ptr::null_mut(), ptr::null())
        };
        let (mut major, mut minor) = (0, 0);
        if display.is_null()
            // SAFETY: the display is not null and both outputs are live.
            || unsafe { (egl.initialize)(display, &raw mut major, &raw mut minor) } == 0
        {
            return Err(SetupError::Initialize);
        }
        if let Some(bind_api) = egl.bind_api {
            // SAFETY: the function takes an enum only.
            unsafe { bind_api(EGL_OPENGL_ES_API) };
        }
        let config_attributes = [
            EGL_SURFACE_TYPE,
            EGL_PBUFFER_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_ES2_BIT,
            EGL_RED_SIZE,
            8,
            EGL_GREEN_SIZE,
            8,
            EGL_BLUE_SIZE,
            8,
            EGL_ALPHA_SIZE,
            8,
            EGL_NONE,
        ];
        let mut config = ptr::null_mut();
        let mut count = 0;
        // SAFETY: the list ends with EGL_NONE and the output holds the one config asked for.
        let chosen = unsafe {
            (egl.choose_config)(
                display,
                config_attributes.as_ptr(),
                &raw mut config,
                1,
                &raw mut count,
            )
        };
        if chosen == 0 || count < 1 {
            return Err(SetupError::Config);
        }
        let context_attributes = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
        // SAFETY: display and config come from EGL and the list ends with EGL_NONE.
        let context = unsafe {
            (egl.create_context)(
                display,
                config,
                ptr::null_mut(),
                context_attributes.as_ptr(),
            )
        };
        let surface_attributes = [EGL_WIDTH, width, EGL_HEIGHT, height, EGL_NONE];
        // SAFETY: as above.
        let surface = unsafe { (egl.create_pbuffer)(display, config, surface_attributes.as_ptr()) };
        if context.is_null() || surface.is_null() {
            return Err(SetupError::ContextOrSurface);
        }
        // SAFETY: the three handles come from EGL and are not null.
        if unsafe { (egl.make_current)(display, surface, surface, context) } == 0 {
            return Err(SetupError::MakeCurrent);
        }
        Ok(Self {
            get_proc_address: egl.get_proc_address,
            make_current: egl.make_current,
            display,
        })
    }

    /// Looks up a GL function.
    ///
    /// # Safety
    ///
    /// `F` must be an `extern "C"` function pointer type with the signature of the function
    /// called `name`.
    unsafe fn gl_entry<F: Copy>(&self, name: &CStr) -> Result<F, SetupError> {
        // SAFETY: the caller promises that F is the type of this function.
        unsafe { cast_entry(proc_address(self.get_proc_address, name)) }.ok_or(SetupError::GlEntry)
    }

    /// Leaves the context without destroying it.
    pub fn release(self) {
        // SAFETY: null handles detach the current context of this display.
        unsafe {
            (self.make_current)(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
    }
}

fn proc_address(get_proc_address: Option<GetProcAddress>, name: &CStr) -> *mut c_void {
    get_proc_address.map_or(ptr::null_mut(), |get| {
        // SAFETY: the name is a C string.
        unsafe { get(name.as_ptr()) }
    })
}

#[derive(Debug)]
pub struct Gl<'egl> {
    context: PhantomData<&'egl Surfaceless>,
    clear_color: ClearColor,
    clear: TakesEnum,
    finish: Finish,
    viewport: Rectangle,
    read_pixels: ReadPixels,
    scissor: Rectangle,
    enable: TakesEnum,
    disable: TakesEnum,
}

impl<'egl> Gl<'egl> {
    /// Looks up the entry points.
    ///
    /// # Errors
    ///
    /// Returns [`SetupError::GlEntry`] when one is missing.
    pub fn load(egl: &'egl Surfaceless) -> Result<Self, SetupError> {
        // SAFETY: the type is the signature of this function in OpenGL ES 2.0.
        let clear_color = unsafe { egl.gl_entry(c"glClearColor") };
        // SAFETY: as above.
        let clear = unsafe { egl.gl_entry(c"glClear") };
        // SAFETY: as above.
        let finish = unsafe { egl.gl_entry(c"glFinish") };
        // SAFETY: as above.
        let viewport = unsafe { egl.gl_entry(c"glViewport") };
        // SAFETY: as above.
        let read_pixels = unsafe { egl.gl_entry(c"glReadPixels") };
        // SAFETY: as above.
        let scissor = unsafe { egl.gl_entry(c"glScissor") };
        // SAFETY: as above.
        let enable = unsafe { egl.gl_entry(c"glEnable") };
        // SAFETY: as above.
        let disable = unsafe { egl.gl_entry(c"glDisable") };
        Ok(Self {
            context: PhantomData,
            clear_color: clear_color?,
            clear: clear?,
            finish: finish?,
            viewport: viewport?,
            read_pixels: read_pixels?,
            scissor: scissor?,
            enable: enable?,
            disable: disable?,
        })
    }

    /// Paints the lower half red (200, 50, 50) and the upper half blue (50, 50, 200).
    pub fn paint_halves(&self, width: i32, height: i32) {
        let half = height / 2;
        // SAFETY: the context is current while it is borrowed, and the call takes numbers only.
        unsafe { (self.viewport)(0, 0, width, height) };
        self.fill([200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0]);
        // SAFETY: as above.
        unsafe { (self.enable)(GL_SCISSOR_TEST) };
        // SAFETY: as above.
        unsafe { (self.scissor)(0, half, width, height - half) };
        self.fill([50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0]);
        // SAFETY: as above.
        unsafe { (self.disable)(GL_SCISSOR_TEST) };
    }

    fn fill(&self, [red, green, blue]: [f32; 3]) {
        // SAFETY: the context is current while it is borrowed, and the call takes numbers only.
        unsafe { (self.clear_color)(red, green, blue, 1.0) };
        // SAFETY: as above.
        unsafe { (self.clear)(GL_COLOR_BUFFER_BIT) };
        // SAFETY: the context is current while it is borrowed.
        unsafe { (self.finish)() };
    }

    /// Reads the RGBA pixel at the start of row `y`, counted from the bottom.
    #[must_use]
    pub fn read_pixel(&self, y: i32) -> [u8; 4] {
        let mut pixel = [0; 4];
        // SAFETY: the buffer holds the pixel.
        unsafe { self.read_rgba(y, 1, 1, &raw mut pixel) };
        pixel
    }

    /// Reads the RGBA pixels of the lowest rows, bottom row first.
    #[must_use]
    pub fn read_picture(&self, width: u16, height: u16) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; usize::from(width) * usize::from(height)];
        // SAFETY: the buffer holds the pixels.
        unsafe { self.read_rgba(0, width, height, pixels.as_mut_ptr()) };
        pixels
    }

    /// Reads RGBA rows from row `y` up.
    ///
    /// # Safety
    ///
    /// `pixels` must be valid for writes of `width * height` pixels.
    unsafe fn read_rgba(&self, y: i32, width: u16, height: u16, pixels: *mut [u8; 4]) {
        // SAFETY: the context is current while it is borrowed. The caller promises that the
        // buffer holds the pixels, and RGBA rows have no padding.
        unsafe {
            (self.read_pixels)(
                0,
                y,
                width.into(),
                height.into(),
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixels.cast(),
            );
        }
    }
}

#[derive(Debug)]
pub struct FramebufferGl<'egl> {
    context: PhantomData<&'egl Surfaceless>,
    get_error: GetError,
    gen_textures: Generate,
    bind_texture: Bind,
    tex_image_2d: TexImage2d,
    tex_parameter: TexParameter,
    gen_framebuffers: Generate,
    bind_framebuffer: Bind,
    framebuffer_texture_2d: FramebufferTexture2d,
    check_framebuffer_status: CheckFramebufferStatus,
}

impl<'egl> FramebufferGl<'egl> {
    /// Looks up the entry points.
    ///
    /// # Errors
    ///
    /// Returns [`SetupError::GlEntry`] when one is missing.
    pub fn load(egl: &'egl Surfaceless) -> Result<Self, SetupError> {
        // SAFETY: the type is the signature of this function in OpenGL ES 2.0.
        let get_error = unsafe { egl.gl_entry(c"glGetError") };
        // SAFETY: as above.
        let gen_textures = unsafe { egl.gl_entry(c"glGenTextures") };
        // SAFETY: as above.
        let bind_texture = unsafe { egl.gl_entry(c"glBindTexture") };
        // SAFETY: as above.
        let tex_image_2d = unsafe { egl.gl_entry(c"glTexImage2D") };
        // SAFETY: as above.
        let tex_parameter = unsafe { egl.gl_entry(c"glTexParameteri") };
        // SAFETY: as above.
        let gen_framebuffers = unsafe { egl.gl_entry(c"glGenFramebuffers") };
        // SAFETY: as above.
        let bind_framebuffer = unsafe { egl.gl_entry(c"glBindFramebuffer") };
        // SAFETY: as above.
        let framebuffer_texture_2d = unsafe { egl.gl_entry(c"glFramebufferTexture2D") };
        // SAFETY: as above.
        let check_framebuffer_status = unsafe { egl.gl_entry(c"glCheckFramebufferStatus") };
        Ok(Self {
            context: PhantomData,
            get_error: get_error?,
            gen_textures: gen_textures?,
            bind_texture: bind_texture?,
            tex_image_2d: tex_image_2d?,
            tex_parameter: tex_parameter?,
            gen_framebuffers: gen_framebuffers?,
            bind_framebuffer: bind_framebuffer?,
            framebuffer_texture_2d: framebuffer_texture_2d?,
            check_framebuffer_status: check_framebuffer_status?,
        })
    }

    /// Binds the framebuffer of the pbuffer.
    pub fn bind_default(&self) {
        // SAFETY: the context is current while it is borrowed, and the call takes numbers only.
        unsafe { (self.bind_framebuffer)(GL_FRAMEBUFFER, 0) };
    }

    /// Binds a new framebuffer with an RGBA texture.
    pub fn bind_new(&self, width: i32, height: i32) {
        let (mut texture, mut framebuffer) = (0, 0);
        // SAFETY: the context is current while it is borrowed, and the output holds the name.
        unsafe { (self.gen_textures)(1, &raw mut texture) };
        // SAFETY: the context is current while it is borrowed, and the call takes numbers only.
        unsafe { (self.bind_texture)(GL_TEXTURE_2D, texture) };
        for (name, value) in [
            (GL_TEXTURE_MIN_FILTER, GL_NEAREST),
            (GL_TEXTURE_MAG_FILTER, GL_NEAREST),
            (GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE),
            (GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE),
        ] {
            // SAFETY: as above.
            unsafe { (self.tex_parameter)(GL_TEXTURE_2D, name, value) };
        }
        // SAFETY: the context is current while it is borrowed. A null image reads nothing.
        unsafe {
            (self.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA.cast_signed(),
                width,
                height,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                ptr::null(),
            );
        };
        // SAFETY: the context is current while it is borrowed, and the output holds the name.
        unsafe { (self.gen_framebuffers)(1, &raw mut framebuffer) };
        // SAFETY: the context is current while it is borrowed, and the call takes numbers only.
        unsafe { (self.bind_framebuffer)(GL_FRAMEBUFFER, framebuffer) };
        // SAFETY: as above.
        unsafe {
            (self.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                texture,
                0,
            );
        };
    }

    /// Asks for the status of the bound framebuffer.
    #[must_use]
    pub fn status(&self) -> u32 {
        // SAFETY: the context is current while it is borrowed, and the call takes a number only.
        unsafe { (self.check_framebuffer_status)(GL_FRAMEBUFFER) }
    }

    /// Asks if the bound framebuffer is complete.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.status() == GL_FRAMEBUFFER_COMPLETE
    }

    /// Takes the next recorded GL error.
    #[must_use]
    pub fn next_error(&self) -> Option<u32> {
        // SAFETY: the context is current while it is borrowed.
        Some(unsafe { (self.get_error)() }).filter(|error| *error != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{SetupError, Surfaceless, claim_context};

    #[test]
    fn a_process_gets_one_context() {
        let first = claim_context();
        let second = Surfaceless::new(1, 1);

        assert!(first);
        assert!(matches!(second, Err(SetupError::MakeCurrent)));
    }
}
