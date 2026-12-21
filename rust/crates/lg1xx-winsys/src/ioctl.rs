//! The ioctl retry layer.
//!
//! Every winsys call reaches the gsgpu kernel driver through one `ioctl`, so
//! this module ports the C `lg1xx_ioctl` wrapper (`lg1xx_winsys.c:51`) that all
//! of them go through. It is `pub(crate)`. The winsys objects call it.

use core::ffi::c_void;

use rustix::fd::AsFd;
use rustix::io::Errno;
use rustix::ioctl::{Ioctl, Opcode, ioctl};

/// Mirror of the C `lg1xx_ioctl` (`lg1xx_winsys.c:51`): call `ioctl` and retry
/// while it fails with `EINTR` or `EAGAIN`, returning the kernel value or the
/// errno.
///
/// The C returns `-1` and sets `errno` on failure and the kernel return value,
/// zero for the gsgpu ioctls, on success. The port returns `Ok` with that
/// return value on success and `Err` carrying the [`Errno`] on failure, so a
/// caller maps an error the way the C maps `-errno`.
///
/// # Safety
///
/// The caller supplies a valid `fd`, a `request` that matches the gsgpu or core
/// DRM ioctl numbering, and an `arg` pointer whose size and mutability the ioctl
/// expects. This is the same contract the C `lg1xx_ioctl` relies on.
pub(crate) unsafe fn lg1xx_ioctl<F: AsFd>(
    fd: F,
    request: u32,
    arg: *mut c_void,
) -> Result<i32, Errno> {
    struct RawIoctl {
        request: Opcode,
        arg: *mut c_void,
    }

    // SAFETY: the request and the arg pointer come from the caller and match
    // the C `lg1xx_ioctl` contract, and the kernel upholds its side.
    // `IS_MUTATING` is true, the safe default that serves this shared wrapper.
    // The gsgpu `IOWR` ioctls copy their result back into the buffer, so true
    // is the precise value for them. The `IOW` ioctls (`INFO`, `SCHED`,
    // `GEM_VA` and the core DRM `GEM_CLOSE`) have no copy-back, so they leave
    // the userspace buffer alone and true over-approximates them safely.
    // `GEM_VA` does mask `va_address` in place (`gsgpu_gem.c:647`), but that
    // write is kernel-internal and never reaches userspace.
    unsafe impl Ioctl for RawIoctl {
        type Output = i32;
        const IS_MUTATING: bool = true;

        fn opcode(&self) -> Opcode {
            self.request
        }

        fn as_ptr(&mut self) -> *mut c_void {
            self.arg
        }

        unsafe fn output_from_ptr(out: i32, _arg: *mut c_void) -> Result<i32, Errno> {
            Ok(out)
        }
    }

    if cfg!(miri) {
        return Err(Errno::NOTTY);
    }

    loop {
        let command = RawIoctl {
            // INFALLIBLE: the gsgpu ioctl numbers are `u32`, and `Opcode` is
            // `u32` under the linux raw backend and `u64` under the glibc and
            // uclibc libc backends, so `From<u32>` keeps or widens it. The
            // musl and android libc backends use `i32` and are not targets.
            request: Opcode::from(request),
            arg,
        };
        // SAFETY: the caller's `fd`, `request` and `arg` satisfy the ioctl
        // contract, and `RawIoctl` hands rustix the same request and pointer.
        match unsafe { ioctl(&fd, command) } {
            Ok(value) => return Ok(value),
            Err(errno) if !should_retry(errno) => return Err(errno),
            Err(_) => {}
        }
    }
}

/// The C retry condition, `errno == EINTR || errno == EAGAIN`
/// (`lg1xx_winsys.c:57`), as a predicate so a test pins it.
fn should_retry(errno: Errno) -> bool {
    matches!(errno, Errno::INTR | Errno::AGAIN)
}

/// The C `strerror(errno)` description string for a winsys errno, the reason the
/// failure diagnostics print (`lg1xx_winsys.c` calls `strerror(errno)` inside
/// every failure `fprintf`). rustix's `Errno` has no method returning the bare
/// `strerror` message, and its `Display` and `std::io::Error`'s `Display` both
/// carry the C `strerror` message plus an ` (os error N)` suffix the C does not
/// print, so the helper builds the message through
/// `std::io::Error::from_raw_os_error` and strips the suffix to match the C
/// output byte for byte.
pub(crate) fn strerror(errno: Errno) -> String {
    // Miri's message already includes the suffix that std's Display appends.
    let mut msg = std::io::Error::from_raw_os_error(errno.raw_os_error()).to_string();
    if let Some(i) = msg.find(" (os error ") {
        msg.truncate(i);
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the retry predicate against EINTR, EAGAIN, ENOTTY and EINVAL.
    /// Negative control: narrowing `should_retry` to EINTR only fails this.
    #[test]
    fn should_retry_covers_intr_and_again_and_rejects_the_rest() {
        assert!(should_retry(Errno::INTR));
        assert!(should_retry(Errno::AGAIN));
        assert!(!should_retry(Errno::NOTTY));
        assert!(!should_retry(Errno::INVAL));
    }

    /// Pins the strerror output against the C `strerror` for common errnos, the
    /// bare message with no " (os error N)" suffix, which the C does not print.
    /// Negative control: dropping the suffix strip leaves the " (os error N)"
    /// suffix on the message and fails the assert.
    #[test]
    fn strerror_matches_the_c_bare_message() {
        assert_eq!(strerror(Errno::NOENT), "No such file or directory");
        assert_eq!(strerror(Errno::NOTTY), "Inappropriate ioctl for device");
        assert_eq!(strerror(Errno::INVAL), "Invalid argument");
    }

    /// A call through `/dev/null`, which has no gsgpu ioctl, fails without
    /// retrying, and the errno reaches the caller. On Linux that errno is
    /// `ENOTTY`. This drives the real rustix path end to end.
    /// Negative control: mapping the failure to `Ok` fails this.
    #[test]
    #[cfg_attr(miri, ignore = "requires a real Linux ioctl")]
    fn lg1xx_ioctl_reports_the_errno_of_a_rejected_call() {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        let mut arg: u32 = 0;
        // SAFETY: `fd` is a live descriptor from `open`, and `arg` points at a
        // live `u32` the call may write, which matches the `lg1xx_ioctl`
        // contract the test exercises.
        let result = unsafe {
            lg1xx_ioctl(
                &fd,
                0xdead_beef,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        };
        let errno = result.unwrap_err();
        assert!(!should_retry(errno));
        // On Linux, `/dev/null` has no gsgpu ioctl and the errno is `ENOTTY`.
        #[cfg(target_os = "linux")]
        assert_eq!(errno, Errno::NOTTY);
    }

    /// A successful call returns the kernel value through the `Ok` arm and
    /// `output_from_ptr`. `FIOCLEX` (`0x5451`, `asm-generic/ioctls.h:86`) on
    /// `/dev/null` sets close-on-exec and returns zero.
    /// Negative control: returning `Err` on success or mis-mapping the value in
    /// `output_from_ptr` fails this.
    // Linux only, because `FIOCLEX` is `0x5451` there.
    #[cfg(target_os = "linux")]
    #[test]
    #[cfg_attr(miri, ignore = "requires a real Linux ioctl")]
    fn lg1xx_ioctl_returns_the_kernel_value_on_success() {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        // SAFETY: `fd` is a live descriptor from `open`, and `FIOCLEX` takes no
        // argument, so the pointer is unused. The call satisfies the contract.
        let result = unsafe { lg1xx_ioctl(&fd, 0x5451, core::ptr::null_mut()) };
        assert_eq!(result, Ok(0));
    }
}
