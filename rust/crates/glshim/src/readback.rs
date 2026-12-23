//! Reads the frame of the current context into tight rows, whatever row layout the program has set.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

use crate::Shim;

const GL_RGBA: c_uint = 0x1908;
const GL_UNSIGNED_BYTE: c_uint = 0x1401;
const GL_VERSION: c_uint = 0x1F02;
const GL_EXTENSIONS: c_uint = 0x1F03;
const GL_PACK_ROW_LENGTH: c_uint = 0x0D02;
const GL_PACK_SKIP_ROWS: c_uint = 0x0D03;
const GL_PACK_SKIP_PIXELS: c_uint = 0x0D04;
const GL_PACK_ALIGNMENT: c_uint = 0x0D05;
const GL_PIXEL_PACK_BUFFER: c_uint = 0x88EB;
const GL_PIXEL_PACK_BUFFER_BINDING: c_uint = 0x88ED;
const PIXEL_ALIGNMENT: c_int = 4;

type ReadPixels = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_uint, c_uint, *mut c_void);
type GetInteger = unsafe extern "C" fn(c_uint, *mut c_int);
type GetString = unsafe extern "C" fn(c_uint) -> *const c_char;
type PixelStore = unsafe extern "C" fn(c_uint, c_int);
type BindBuffer = unsafe extern "C" fn(c_uint, c_uint);

pub(crate) struct Readback {
    read_pixels: ReadPixels,
    get_integer: GetInteger,
    get_string: GetString,
    pixel_store: PixelStore,
    bind_buffer: BindBuffer,
}

impl Readback {
    /// Looks up the GL functions, or returns the name of the first missing one.
    pub(crate) fn load(shim: &Shim) -> Result<Self, &'static str> {
        // SAFETY: the type is the declaration of this function in GLES2/gl2.h.
        let read_pixels = unsafe { shim.gl_entry(c"glReadPixels") }.ok_or("glReadPixels")?;
        // SAFETY: as above.
        let get_integer = unsafe { shim.gl_entry(c"glGetIntegerv") }.ok_or("glGetIntegerv")?;
        // SAFETY: as above.
        let get_string = unsafe { shim.gl_entry(c"glGetString") }.ok_or("glGetString")?;
        // SAFETY: as above.
        let pixel_store = unsafe { shim.gl_entry(c"glPixelStorei") }.ok_or("glPixelStorei")?;
        // SAFETY: as above.
        let bind_buffer = unsafe { shim.gl_entry(c"glBindBuffer") }.ok_or("glBindBuffer")?;
        Ok(Self {
            read_pixels,
            get_integer,
            get_string,
            pixel_store,
            bind_buffer,
        })
    }

    fn string(&self, name: c_uint) -> &[u8] {
        // SAFETY: both names are valid in every context the shim asks.
        let text = unsafe { (self.get_string)(name) };
        if text.is_null() {
            return b"";
        }
        // SAFETY: GL returns a static C string.
        unsafe { CStr::from_ptr(text) }.to_bytes()
    }

    /// Reads a value, or returns the fallback when no context is current.
    fn integer(&self, name: c_uint, fallback: c_int) -> c_int {
        let mut value = fallback;
        // SAFETY: each name the shim asks has one value.
        unsafe { (self.get_integer)(name, &raw mut value) };
        value
    }

    /// Tells if the context knows the row and skip parameters, and if it knows pack buffers.
    fn pack_features(&self) -> (bool, bool) {
        let version = self.string(GL_VERSION);
        // glGetIntegerv of GL ES 1.1 and 2.0 sets GL_INVALID_ENUM for a name its reference page
        // does not list, and the program would see that error.
        if !version.starts_with(b"OpenGL ES-") && !version.starts_with(b"OpenGL ES 2") {
            return (true, true);
        }
        let extensions = self.string(GL_EXTENSIONS);
        let has = |name: &[u8]| {
            extensions
                .split(|byte| *byte == b' ')
                .any(|item| item == name)
        };
        (
            has(b"GL_NV_pack_subimage"),
            has(b"GL_NV_pixel_buffer_object"),
        )
    }

    /// Reads the frame into rows without padding and leaves the pack state as it was.
    ///
    /// # Safety
    ///
    /// The target must have room for 4 bytes for each pixel, unless a side is negative.
    pub(crate) unsafe fn read(&self, width: c_int, height: c_int, target: *mut c_void) {
        let (has_layout, has_buffer) = self.pack_features();
        let mut wanted = vec![(GL_PACK_ALIGNMENT, PIXEL_ALIGNMENT)];
        if has_layout {
            wanted.extend([
                (GL_PACK_ROW_LENGTH, 0),
                (GL_PACK_SKIP_ROWS, 0),
                (GL_PACK_SKIP_PIXELS, 0),
            ]);
        }
        let mut changed = Vec::new();
        for (name, value) in wanted {
            let previous = self.integer(name, value);
            if previous != value {
                // SAFETY: the value is valid for this parameter.
                unsafe { (self.pixel_store)(name, value) };
                changed.push((name, previous));
            }
        }
        let buffer = if has_buffer {
            self.integer(GL_PIXEL_PACK_BUFFER_BINDING, 0)
                .cast_unsigned()
        } else {
            0
        };
        if buffer != 0 {
            // SAFETY: the context knows this target.
            unsafe { (self.bind_buffer)(GL_PIXEL_PACK_BUFFER, 0) };
        }
        // SAFETY: rows have no padding and no offset now, so the caller's room is enough. GL
        // refuses a negative size.
        unsafe { (self.read_pixels)(0, 0, width, height, GL_RGBA, GL_UNSIGNED_BYTE, target) };
        if buffer != 0 {
            // SAFETY: the buffer was bound here before.
            unsafe { (self.bind_buffer)(GL_PIXEL_PACK_BUFFER, buffer) };
        }
        for (name, previous) in changed {
            // SAFETY: the parameter had this value before.
            unsafe { (self.pixel_store)(name, previous) };
        }
    }
}
