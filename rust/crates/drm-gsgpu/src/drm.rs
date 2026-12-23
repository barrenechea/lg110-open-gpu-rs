use std::ffi::{CString, OsString, c_char, c_int, c_uint, c_ulong};
use std::fs;
use std::io::{self, Write as _};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

const DRM_IOCTL_BASE: u32 = 0x64;
const DRM_IOCTL_VERSION: c_ulong = libc::_IOWR::<Version>(DRM_IOCTL_BASE, 0x00);
const DRM_IOCTL_GET_CLIENT: c_ulong = libc::_IOWR::<Client>(DRM_IOCTL_BASE, 0x05);

#[repr(C)]
#[derive(Debug)]
struct Version {
    major: c_int,
    minor: c_int,
    patchlevel: c_int,
    name_len: usize,
    name: *mut c_char,
    date_len: usize,
    date: *mut c_char,
    desc_len: usize,
    desc: *mut c_char,
}

#[repr(C)]
#[derive(Debug, Default)]
struct Client {
    idx: c_int,
    auth: c_int,
    pid: c_ulong,
    uid: c_ulong,
    magic: c_ulong,
    iocs: c_ulong,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes a message to stderr and ignores a failed write, as the C does.
pub(crate) fn message(text: impl AsRef<[u8]>) {
    drop(io::stderr().write_all(text.as_ref()));
}

/// Writes a message to stderr when `LIBGL_DEBUG` asks for it.
pub(crate) fn debug_message(text: impl AsRef<[u8]>) {
    let is_verbose = std::env::var_os("LIBGL_DEBUG")
        .is_some_and(|value| value.as_bytes().windows(7).any(|part| part == b"verbose"));
    if is_verbose {
        message(text);
    }
}

pub(crate) fn errno() -> c_int {
    // INFALLIBLE: last_os_error always holds an OS error.
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Spells an error number as the C `strerror` does.
pub(crate) fn strerror(code: c_int) -> Vec<u8> {
    let mut text = [0; 256];
    // SAFETY: `text` has room for the length passed with it.
    unsafe { libc::strerror_r(code, text.as_mut_ptr().cast(), text.len()) };
    text.split(|byte| *byte == 0)
        .next()
        .map_or_else(Vec::new, <[u8]>::to_vec)
}

/// Issues an ioctl again while a signal or a busy kernel interrupts it.
///
/// # Safety
///
/// `T` must be the argument type of `request`, and every pointer in `argument` must be valid for
/// what the kernel does with it.
pub(crate) unsafe fn ioctl<T>(fd: c_int, request: c_ulong, argument: &mut T) -> c_int {
    loop {
        // SAFETY: the caller pairs the request with its argument type.
        let result = unsafe { libc::ioctl(fd, request, &raw mut *argument) };
        if result != -1 || !matches!(errno(), libc::EINTR | libc::EAGAIN) {
            return result;
        }
    }
}

/// Issues an ioctl and returns 0 or the negated errno.
///
/// # Safety
///
/// As for `ioctl`.
pub(crate) unsafe fn command<T>(fd: c_int, request: u32, argument: &mut T) -> c_int {
    // SAFETY: the caller upholds the contract of `ioctl`.
    let result = unsafe { ioctl(fd, c_ulong::from(request), argument) };
    if result == 0 { 0 } else { -errno() }
}

#[derive(Debug)]
struct Node {
    sys_dir: String,
    minor: c_uint,
}

/// Finds the DRM device node behind a file descriptor.
fn node(fd: c_int) -> Option<Node> {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `stat` has room for the result.
    if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: a successful fstat fills the whole struct.
    let stat = unsafe { stat.assume_init() };
    let minor = libc::minor(stat.st_rdev);
    let sys_dir = format!(
        "/sys/dev/char/{}:{minor}/device/drm",
        libc::major(stat.st_rdev)
    );
    let is_character_device = stat.st_mode & libc::S_IFMT == libc::S_IFCHR;
    (is_character_device && has_sys_dir(&sys_dir)).then_some(Node { sys_dir, minor })
}

// Mesa's drm-shim (src/drm-shim/drm_shim.c) fakes the sysfs directory in `stat` only.
fn has_sys_dir(path: &str) -> bool {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    CString::new(path).is_ok_and(|path| {
        // SAFETY: `path` is a NUL terminated string and `stat` has room for the result.
        unsafe { libc::stat(path.as_ptr(), stat.as_mut_ptr()) == 0 }
    })
}

fn has_device_node(path: &str) -> bool {
    CString::new(path).is_ok_and(|path| {
        // SAFETY: `path` is a NUL terminated string.
        unsafe { libc::access(path.as_ptr(), libc::F_OK) == 0 }
    })
}

fn is_render_node(fd: c_int) -> bool {
    node(fd).is_some_and(|Node { minor, .. }| {
        !has_device_node(&format!("/dev/dri/card{minor}"))
            && has_device_node(&format!("/dev/dri/renderD{minor}"))
    })
}

/// Names the primary node of the device behind a file descriptor.
pub(crate) fn primary_node_name(fd: c_int) -> Option<OsString> {
    fs::read_dir(node(fd)?.sys_dir)
        .ok()?
        .map_while(Result::ok)
        .map(|entry| entry.file_name())
        .find(|name| name.as_bytes().starts_with(b"card"))
}

/// Reports whether a file descriptor is an authenticated primary node, or the raw ioctl failure.
pub(crate) fn is_authenticated(fd: c_int) -> Result<bool, c_int> {
    if is_render_node(fd) {
        return Ok(false);
    }
    let mut client = Client::default();
    // SAFETY: GET_CLIENT takes a `Client`, which holds no pointer.
    match unsafe { ioctl(fd, DRM_IOCTL_GET_CLIENT, &mut client) } {
        0 => Ok(client.auth != 0),
        code => Err(code),
    }
}

/// Queries the major, minor and patch level of the driver, or `None` when the kernel refuses.
pub(crate) fn version(fd: c_int) -> Option<[c_int; 3]> {
    let mut version = Version {
        major: 0,
        minor: 0,
        patchlevel: 0,
        name_len: 0,
        name: ptr::null_mut(),
        date_len: 0,
        date: ptr::null_mut(),
        desc_len: 0,
        desc: ptr::null_mut(),
    };
    // SAFETY: VERSION takes a `Version`, and zero lengths make the kernel write no string.
    if unsafe { ioctl(fd, DRM_IOCTL_VERSION, &mut version) } != 0 {
        return None;
    }
    let buffer = |len: usize| vec![0; len];
    let mut name = buffer(version.name_len);
    let mut date = buffer(version.date_len);
    let mut desc = buffer(version.desc_len);
    let pointer = |buffer: &mut Vec<c_char>| {
        if buffer.is_empty() {
            ptr::null_mut()
        } else {
            buffer.as_mut_ptr()
        }
    };
    version.name = pointer(&mut name);
    version.date = pointer(&mut date);
    version.desc = pointer(&mut desc);
    // SAFETY: each pointer has room for the length next to it, which bounds what the kernel writes.
    let result = unsafe { ioctl(fd, DRM_IOCTL_VERSION, &mut version) };
    if result != 0 {
        debug_message([b"DRM_IOCTL_VERSION: ", strerror(errno()).as_slice(), b"\n"].concat());
        return None;
    }
    Some([version.major, version.minor, version.patchlevel])
}
