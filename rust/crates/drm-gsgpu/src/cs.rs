use std::mem::MaybeUninit;

use crate::drm::{errno, message};
use crate::types::GSGPU_TIMEOUT_INFINITE;

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

/// Turns a relative timeout into a time of the monotonic clock.
pub(crate) fn absolute_timeout(timeout_ns: u64) -> u64 {
    if timeout_ns == GSGPU_TIMEOUT_INFINITE {
        return timeout_ns;
    }
    let mut now = MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: `now` has room for the result.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, now.as_mut_ptr()) };
    if result != 0 {
        message(format!("clock_gettime() returned error ({})!", errno()));
        return GSGPU_TIMEOUT_INFINITE;
    }
    // SAFETY: a successful clock_gettime fills the struct.
    let now = unsafe { now.assume_init() };
    now.tv_sec
        .cast_unsigned()
        .wrapping_mul(NANOSECONDS_PER_SECOND)
        .wrapping_add(now.tv_nsec.cast_unsigned())
        .saturating_add(timeout_ns)
}
