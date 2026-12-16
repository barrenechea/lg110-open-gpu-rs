//! The fence: the C `struct lg1xx_fence` (`lg1xx_winsys.c:1337`) and its
//! create, set-ip-type, wait and get-seq functions, the reference move, the
//! read-wait deadline, and the sync-object exports.
//!
//! The fence wraps a submission sequence so the screen, the readback and the
//! queue can wait on it with `WAIT_CS`. The C `ws` (`:1338`) becomes the
//! `Arc<Device>`, and the C `refcnt` (`:1342`) is carried by the `Arc` strong
//! count, the `Bo` precedent (`lg1xx_winsys.c:547`). The C `lg1xx_fence_destroy`
//! (`:1406`) is the `Arc` drop, the `refcnt` the strong count and the `FREE` the
//! struct drop, and the fence holds no resource to release, so there is no
//! `Drop` impl. Unit 15n lands `Device::last_submit_fence`
//! (`lg1xx_winsys.c:1366`), which reaches this module through
//! `Fence::from_recorded`. Unit 15o lands the sync-object fence exports
//! `lg1xx_fence_export_sync_file` (`:1519`), `lg1xx_fence_export_syncobj`
//! (`:1633`) and `lg1xx_fence_export_syncobj_fd` (`:1665`). Unit 15p lands
//! `lg1xx_fence_reference` (`:1419`), the `Arc` clone and move, with the C
//! `lg1xx_bo_reference` (`:613`) in `bo.rs`. Unit 15p also lands
//! `lg1xx_read_wait_deadline_ns` (`:103`), the read-wait deadline the readback
//! path computes from `LG1XX_READ_WAIT_MS`, beside the `now_ns` and
//! `wait_deadline` helpers it shares.
//!
//! The C diagnostics (the `fprintf` at `lg1xx_winsys.c:1461`) and the
//! T-WAIT-TRACE timing (`:1439` to `:1467`) land with the log sink at P7.

use core::ffi::c_void;
use core::mem;
use std::sync::Arc;

use rustix::time::{ClockId, clock_gettime};

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_FENCE_TO_HANDLE, DRM_IOCTL_GSGPU_WAIT_CS, DRM_SYNCOBJ_CREATE_SIGNALED,
    FenceToHandle, GSGPU_FENCE_TO_HANDLE_GET_SYNC_FILE_FD, GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ,
    GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ_FD, GSGPU_HW_IP_GFX, WaitCs,
};

use crate::ctx::Ctx;
use crate::device::Device;
use crate::ioctl::lg1xx_ioctl;

/// The default `WAIT_CS` deadline offset, the C `3000000000ull` at
/// `lg1xx_winsys.c:1450`. A zero timeout means three seconds from now.
const DEFAULT_WAIT_NS: u64 = 3_000_000_000;

/// The fence: the C `struct lg1xx_fence` (`lg1xx_winsys.c:1337`) mirrored field
/// for field. The `device` is the C `ws` (`:1338`), the `ctx_id` the C `ctx_id`
/// (`:1339`), the `ip_type` the C `ip_type` (`:1340`) and the `seq` the C `seq`
/// (`:1341`). The C `refcnt` (`:1342`) has no field, the `Arc` strong count
/// carries it, the `Bo` precedent (`lg1xx_winsys.c:547`).
#[derive(Debug)]
pub struct Fence {
    /// The device, the C `ws` (`lg1xx_winsys.c:1338`). The wait reaches its fd.
    device: Arc<Device>,
    /// The context id, the C `ctx_id` (`lg1xx_winsys.c:1339`).
    ctx_id: u32,
    /// The IP type, the C `ip_type` (`lg1xx_winsys.c:1340`), GFX or DMA.
    ip_type: u32,
    /// The submission sequence, the C `seq` (`lg1xx_winsys.c:1341`). Zero means
    /// "already signalled", the fence was never submitted.
    seq: u64,
}

impl Fence {
    /// Mirror of the C `lg1xx_fence_create` (`lg1xx_winsys.c:1345`): wrap the
    /// submission `seq` in a fence over the context. The C sets `ws` from
    /// `lg1xx_ctx_winsys` (`:1353`) and `ctx_id` from `lg1xx_ctx_id` (`:1354`),
    /// each guarded on a NULL ctx, the reference type carries that guard, and
    /// sets `ip_type` to GFX (`:1355`), `seq` (`:1356`) and `refcnt` to 1
    /// (`:1357`), the `Arc` strong count. The C `!f` calloc guard at `:1350` is
    /// the `Arc` allocation, which the global allocator aborts on rather than
    /// returning a null.
    #[must_use]
    pub fn create(ctx: &Ctx, seq: u64) -> Arc<Fence> {
        Arc::new(Fence {
            device: Arc::clone(ctx.device()),
            ctx_id: ctx.ctx_id(),
            ip_type: GSGPU_HW_IP_GFX,
            seq,
        })
    }

    /// Build a fence over the recorded last submit, the C
    /// `lg1xx_winsys_last_submit_fence` field set at `lg1xx_winsys.c:1389` to
    /// `:1393`: the device, the ctx id, the ip type and the seq. The C `refcnt = 1`
    /// (`:1393`) is carried by the `Arc` strong count, the `Bo` precedent. The
    /// device is an owned `Arc<Device>` the caller clones, the C `f->ws = ws`
    /// shared pointer (`:1389`). `Device::last_submit_fence` reaches this through
    /// the shared `Arc`, so it is `pub(crate)`.
    pub(crate) fn from_recorded(
        device: Arc<Device>,
        ctx_id: u32,
        ip_type: u32,
        seq: u64,
    ) -> Arc<Fence> {
        Arc::new(Fence {
            device,
            ctx_id,
            ip_type,
            seq,
        })
    }

    /// Mirror of the C `lg1xx_fence_set_ip_type` (`lg1xx_winsys.c:1399`): set
    /// the target ring for this fence's `WAIT_CS`. The C guards `!fence` at
    /// `:1401`, the reference carries it.
    pub fn set_ip_type(&mut self, ip_type: u32) {
        self.ip_type = ip_type;
    }

    /// Mirror of the C `lg1xx_fence_wait` (`lg1xx_winsys.c:1436`): wait for the
    /// submission to signal. A `seq` of zero is "already signalled" and returns
    /// true without the ioctl (`:1443`), the C `!fence` guard carried by the
    /// reference. The C builds the `WAIT_CS` union (`:1449` to `:1454`), defaulting
    /// a zero timeout to three seconds from now (`:1450`), fires the ioctl on the
    /// device fd (`:1456`) and returns `out.status == 0` (`:1469`). The C gates
    /// the failure on `if (r)` (`:1457`), `lg1xx_ioctl` returns `Err` exactly
    /// when the kernel returns negative and the gsgpu `WAIT_CS` returns 0 on
    /// success, so `is_err` carries the C failure. The C diagnostics (`:1461`)
    /// and the T-WAIT-TRACE timing (`:1439` to `:1467`) land with the log sink at
    /// P7.
    #[must_use]
    pub fn wait(&self, timeout_ns: u64) -> bool {
        // The C short-circuits a seq==0 fence, already signalled, at
        // lg1xx_winsys.c:1443, before building the WAIT_CS union.
        if self.seq == 0 {
            return true;
        }
        // SAFETY: WaitCs is a union of zeroable integer fields, so the zeroed
        // value is valid, matching the C `= {0}` at lg1xx_winsys.c:1438.
        let mut arg = unsafe { mem::zeroed::<WaitCs>() };
        arg.r#in.handle = self.seq;
        arg.r#in.timeout = wait_deadline(timeout_ns);
        arg.r#in.ip_type = self.ip_type;
        arg.r#in.ip_instance = 0;
        arg.r#in.ring = 0;
        arg.r#in.ctx_id = self.ctx_id;

        // SAFETY: the request matches the gsgpu WAIT_CS numbering and the
        // argument pointer is a live WaitCs the kernel reads and writes, matching
        // the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_WAIT_CS,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        };
        if r.is_err() {
            return false;
        }
        // SAFETY: the WAIT_CS ioctl wrote the result into the union, so the out
        // arm read is safe, matching the C read at lg1xx_winsys.c:1469.
        let status = unsafe { arg.out.status };
        status == 0
    }

    /// Mirror of the C `lg1xx_fence_get_seq` (`lg1xx_winsys.c:1476`): the
    /// submission sequence this fence wraps, zero for "already signalled". The C
    /// guards `!fence` and returns 0, the reference carries it.
    #[must_use]
    pub fn get_seq(&self) -> u64 {
        self.seq
    }

    /// Mirror of the C `lg1xx_fence_export_sync_file` (`lg1xx_winsys.c:1519`):
    /// export the fence as a `sync_file` fd. A `seq` of zero is "already
    /// signalled" and is exported via `Device::export_signalled_sync_file`
    /// (`:1527` to `:1528`), a real signalled `sync_file`, because `FENCE_TO_HANDLE`
    /// with `seq_no` 0 on a fresh ctx would return -EINVAL. A `seq` of one or more
    /// goes through the gsgpu `FENCE_TO_HANDLE` ioctl with
    /// `GSGPU_FENCE_TO_HANDLE_GET_SYNC_FILE_FD` (`:1533` to `:1540`), the kernel
    /// returns the `sync_file` fd in `out.handle`, and the C casts it to int
    /// (`:1547`). The C guards `!fence || !fence->ws` (`:1524`), the reference
    /// and the owned `Arc<Device>` carry it. The fence is identified by the full
    /// `(ctx_id, ip_type, ip_instance, ring, seq_no)` tuple, not just seq, the
    /// C comment (`:1530` to `:1532`). The C `fprintf` diagnostic (`:1542`)
    /// lands with the log sink at P7.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        reason = "the C casts the u32 out handle to int at lg1xx_winsys.c:1547, the as cast mirrors it"
    )]
    pub fn export_sync_file(&self) -> i32 {
        // The C short-circuits a seq==0 fence, already signalled, at
        // lg1xx_winsys.c:1527 to :1528, before building the FENCE_TO_HANDLE union.
        if self.seq == 0 {
            return self.device.export_signalled_sync_file();
        }
        // SAFETY: FenceToHandle is a union of zeroable integer fields, so the
        // zeroed value is valid, matching the C `= {0}` at lg1xx_winsys.c:1521.
        let mut fh = unsafe { mem::zeroed::<FenceToHandle>() };
        // The C fills the in fence at :1533 to :1537 and the what at :1538.
        fh.r#in.fence.ctx_id = self.ctx_id;
        fh.r#in.fence.ip_type = self.ip_type;
        fh.r#in.fence.ip_instance = 0;
        fh.r#in.fence.ring = 0;
        fh.r#in.fence.seq_no = self.seq;
        fh.r#in.what = GSGPU_FENCE_TO_HANDLE_GET_SYNC_FILE_FD;
        // SAFETY: the request matches the gsgpu FENCE_TO_HANDLE numbering and
        // the argument pointer is a live FenceToHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_FENCE_TO_HANDLE,
                core::ptr::from_mut(&mut fh).cast::<c_void>(),
            )
        };
        if r.is_err() {
            return -1;
        }
        // SAFETY: the FENCE_TO_HANDLE ioctl wrote the result into the union, so
        // the out arm read is safe, matching the C read at lg1xx_winsys.c:1547.
        let handle = unsafe { fh.out.handle };
        handle as i32
    }

    /// Mirror of the C `lg1xx_fence_export_syncobj` (`lg1xx_winsys.c:1633`):
    /// export the fence as a `drm_syncobj` handle through the gsgpu
    /// `FENCE_TO_HANDLE` ioctl with `GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ`. A `seq`
    /// of zero is "already signalled" and mints a SIGNALED syncobj so a
    /// `SYNCOBJ_IN` wait on it is a no-op (`:1641` to `:1644`). The C guards
    /// `!fence || !fence->ws` (`:1638`), the reference and the owned `Arc<Device>`
    /// carry it. The C casts the out handle to int (`:1660`). The C `fprintf`
    /// diagnostic (`:1655`) lands with the log sink at P7.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        reason = "the C casts the u32 out handle to int at lg1xx_winsys.c:1660, the as cast mirrors it"
    )]
    pub fn export_syncobj(&self) -> i32 {
        // The C mints a SIGNALED syncobj for a seq==0 fence at
        // lg1xx_winsys.c:1643 to :1644, before building the FENCE_TO_HANDLE union.
        if self.seq == 0 {
            return self.device.syncobj_create(DRM_SYNCOBJ_CREATE_SIGNALED);
        }
        // SAFETY: FenceToHandle is a union of zeroable integer fields, so the
        // zeroed value is valid, matching the C `= {0}` at lg1xx_winsys.c:1635.
        let mut fh = unsafe { mem::zeroed::<FenceToHandle>() };
        // The C fills the in fence at :1646 to :1650 and the what at :1651.
        fh.r#in.fence.ctx_id = self.ctx_id;
        fh.r#in.fence.ip_type = self.ip_type;
        fh.r#in.fence.ip_instance = 0;
        fh.r#in.fence.ring = 0;
        fh.r#in.fence.seq_no = self.seq;
        fh.r#in.what = GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ;
        // SAFETY: the request matches the gsgpu FENCE_TO_HANDLE numbering and
        // the argument pointer is a live FenceToHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_FENCE_TO_HANDLE,
                core::ptr::from_mut(&mut fh).cast::<c_void>(),
            )
        };
        if r.is_err() {
            return -1;
        }
        // SAFETY: the FENCE_TO_HANDLE ioctl wrote the result into the union, so
        // the out arm read is safe, matching the C read at lg1xx_winsys.c:1660.
        let handle = unsafe { fh.out.handle };
        handle as i32
    }

    /// Mirror of the C `lg1xx_fence_export_syncobj_fd` (`lg1xx_winsys.c:1665`):
    /// export the fence as a syncobj fd. A `seq` of zero mints a SIGNALED
    /// syncobj, exports it as a `sync_file` fd and destroys it (`:1673` to
    /// `:1682`), the C inlines this rather than calling
    /// `lg1xx_winsys_export_signalled_sync_file`, so the port inlines it too. A
    /// `seq` of one or more goes through the gsgpu `FENCE_TO_HANDLE` ioctl with
    /// `GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ_FD` (`:1684` to `:1691`). The C guards
    /// `!fence || !fence->ws` (`:1670`), the reference and the owned
    /// `Arc<Device>` carry it. The C casts the out handle to int (`:1698`). The
    /// C `fprintf` diagnostic (`:1693`) lands with the log sink at P7.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        reason = "the C casts the non-negative handle to uint32_t and the u32 out handle to int at lg1xx_winsys.c:1679, :1680 and :1698, the as casts mirror them"
    )]
    pub fn export_syncobj_fd(&self) -> i32 {
        if self.seq == 0 {
            let handle = self.device.syncobj_create(DRM_SYNCOBJ_CREATE_SIGNALED);
            if handle < 0 {
                return -1;
            }
            let fd = self.device.syncobj_export_sync_file(handle as u32);
            self.device.syncobj_destroy(handle as u32);
            return fd;
        }
        // SAFETY: FenceToHandle is a union of zeroable integer fields, so the
        // zeroed value is valid, matching the C `= {0}` at lg1xx_winsys.c:1667.
        let mut fh = unsafe { mem::zeroed::<FenceToHandle>() };
        // The C fills the in fence at :1684 to :1688 and the what at :1689.
        fh.r#in.fence.ctx_id = self.ctx_id;
        fh.r#in.fence.ip_type = self.ip_type;
        fh.r#in.fence.ip_instance = 0;
        fh.r#in.fence.ring = 0;
        fh.r#in.fence.seq_no = self.seq;
        fh.r#in.what = GSGPU_FENCE_TO_HANDLE_GET_SYNCOBJ_FD;
        // SAFETY: the request matches the gsgpu FENCE_TO_HANDLE numbering and
        // the argument pointer is a live FenceToHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        let r = unsafe {
            lg1xx_ioctl(
                &self.device.fd,
                DRM_IOCTL_GSGPU_FENCE_TO_HANDLE,
                core::ptr::from_mut(&mut fh).cast::<c_void>(),
            )
        };
        if r.is_err() {
            return -1;
        }
        // SAFETY: the FENCE_TO_HANDLE ioctl wrote the result into the union, so
        // the out arm read is safe, matching the C read at lg1xx_winsys.c:1698.
        let handle = unsafe { fh.out.handle };
        handle as i32
    }

    /// Test-only: the context id field, so the `last_submit_fence` test in
    /// device.rs can assert the fields the recorded fence carries.
    #[cfg(test)]
    pub(crate) fn ctx_id(&self) -> u32 {
        self.ctx_id
    }

    /// Test-only: the ip type field, so the `last_submit_fence` test in
    /// device.rs can assert the fields the recorded fence carries.
    #[cfg(test)]
    pub(crate) fn ip_type(&self) -> u32 {
        self.ip_type
    }
}

/// Mirror of the C `lg1xx_fence_reference` (`lg1xx_winsys.c:1419`): move a
/// fence reference into `dst`, replacing the old one. The C increments the src
/// refcnt (`:1427`), stores it (`:1429`) and destroys the old (`:1432`, freeing
/// it at zero refcnt). The Rust `Arc` carries the refcnt: the caller clones the
/// Arc, the strong-count increment, and `*dst = src` moves that reference into
/// `dst`, dropping the old, the destroy path running when the strong count
/// reaches zero. The C `old == src` early
/// return (`:1423`) skips the refcount dance when the caller re-stores the same
/// fence. The port compares the Arc pointers and returns, matching it. The C
/// `!src` arm (`:1426`) leaves `refcnt` untouched and stores NULL, the port
/// stores `None` and drops the old.
pub fn lg1xx_fence_reference(dst: &mut Option<Arc<Fence>>, src: Option<Arc<Fence>>) {
    if let (Some(old), Some(new)) = (dst.as_ref(), src.as_ref()) {
        if Arc::ptr_eq(old, new) {
            return;
        }
    }
    *dst = src;
}

/// Mirror of the C static `now_ns` (`lg1xx_winsys.c:44`): the absolute
/// `CLOCK_MONOTONIC` nanosecond clock the zero-timeout `WAIT_CS` default at
/// `lg1xx_winsys.c:1450` is computed from. The C `os_time_get_nano` reads
/// `CLOCK_MONOTONIC`, the clock the kernel subtracts the deadline against
/// (`gsgpu_gem.c:456`). The C `now_ns` is `static`, so this stays private. The
/// Bo wait-idle path reaches the same clock through `wait_deadline`.
fn now_ns() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    // INFALLIBLE: CLOCK_MONOTONIC counts from boot and never goes negative, so
    // both i64 fields fit u64 and the try_from conversions never fail, the
    // unwrap_or fallbacks defensive. The saturating mul and add then cap the
    // scaled sum at u64::MAX, about 584 years of uptime, never reached in practice.
    let secs = u64::try_from(ts.tv_sec).unwrap_or(u64::MAX);
    let nanos = u64::try_from(ts.tv_nsec).unwrap_or(u64::MAX);
    secs.saturating_mul(1_000_000_000).saturating_add(nanos)
}

/// The wait deadline for a wait call, the C `timeout_ns ? timeout_ns :
/// (now_ns() + 3000000000ull)` the fence `WAIT_CS` computes at
/// `lg1xx_winsys.c:1450` and the Bo `GEM_WAIT_IDLE` computes at `:823`. A zero
/// timeout means three seconds from now, a non-zero one is used as given. The C
/// `+` wraps, the wrapping add matches it, and the overflow needs a monotonic
/// clock past 584 years so it never diverges in practice. The Bo wait-idle path
/// reaches it through `crate::fence::wait_deadline`, so this is `pub(crate)`.
pub(crate) fn wait_deadline(timeout_ns: u64) -> u64 {
    if timeout_ns != 0 {
        timeout_ns
    } else {
        now_ns().wrapping_add(DEFAULT_WAIT_NS)
    }
}

/// Mirror of the C `lg1xx_read_wait_deadline_ns` (`lg1xx_winsys.c:103`): read
/// `LG1XX_READ_WAIT_MS` per call and return the deadline `now_ns() + ms`
/// milliseconds. The C defaults 3000 ms for an unset or empty value (`:106`),
/// then computes `now_ns() + (uint64_t)ms * 1000000ull` (`:108`), the `+`
/// wrapping. The readback path (`lg1xx_context.c:5252`, `:5969`) feeds this to
/// `lg1xx_fence_wait`, and the read path (`:5956`) to `lg1xx_bo_wait_idle`.
pub fn lg1xx_read_wait_deadline_ns() -> u64 {
    let raw = std::env::var_os("LG1XX_READ_WAIT_MS");
    let ms = parse_wait_ms(raw.as_deref().map(std::ffi::OsStr::as_encoded_bytes));
    now_ns().wrapping_add(u64::from(ms) * 1_000_000)
}

/// The parsed `LG1XX_READ_WAIT_MS` value, the C
/// `(unsigned)strtoul(ev, NULL, 0)` at `lg1xx_winsys.c:106`, extracted as a pure
/// function over the env bytes so a test pins it, the `parse_retry_count` shape
/// (`bo.rs`). The C skips the parse for an unset (NULL) or empty value and keeps
/// the default 3000, so both keep it. The C `strtoul` skips the isspace set,
/// reads an optional sign, detects the base on a `0x` or leading-`0` prefix, and
/// accumulates the digit run, then the C `(unsigned)` cast truncates it to u32.
/// The u32 wrapping accumulation is that truncation for the whole u64 range, so
/// "4294967296" gives 0 like the C. A value past `u64::MAX` diverges from the
/// glibc ERANGE saturation, an edge the debug knob never reaches.
fn parse_wait_ms(env: Option<&[u8]>) -> u32 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return 3000,
    };
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], 0x09..=0x0d | 0x20) {
        i += 1;
    }
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    // The C base-0 detection: a `0x` or `0X` prefix is hex, a leading `0` is
    // octal, otherwise decimal (lg1xx_winsys.c:106, `strtoul` base 0).
    let mut base: u32 = 10;
    if i + 1 < bytes.len() && bytes[i] == b'0' && matches!(bytes[i + 1], b'x' | b'X') {
        base = 16;
        i += 2;
    } else if i < bytes.len() && bytes[i] == b'0' {
        base = 8;
        i += 1;
    }
    let mut acc: u32 = 0;
    while i < bytes.len() {
        let Some(digit) = digit_value(bytes[i], base) else {
            break;
        };
        acc = acc.wrapping_mul(base).wrapping_add(digit);
        i += 1;
    }
    if negative { acc.wrapping_neg() } else { acc }
}

/// The digit value of one byte in the given base, None past the digit run, the
/// `strtoul` stop rule (`lg1xx_winsys.c:106`).
fn digit_value(byte: u8, base: u32) -> Option<u32> {
    let value = match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' => u32::from(byte - b'a') + 10,
        b'A'..=b'F' => u32::from(byte - b'A') + 10,
        _ => return None,
    };
    if value < base { Some(value) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lg1xx_uapi::GSGPU_HW_IP_DMA;
    use std::sync::Mutex;

    /// Serializes the tests that drive `LG1XX_READ_WAIT_MS`, so one test's
    /// `set_var` cannot land between another's write and its read of the knob,
    /// which would otherwise hand the wrong value to a parallel deadline read.
    static READ_WAIT_KNOB: Mutex<()> = Mutex::new(());

    /// Opens `/dev/null` and builds a device on it, which has no gsgpu ioctl,
    /// so the device info falls back to the C defaults.
    fn null_device() -> Device {
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        Device::new(&fd).expect("device new")
    }

    /// Build a device and a context on it. The null device has no gsgpu ioctl,
    /// so the `WAIT_CS` ioctl fails and a live fence wait returns false.
    fn fence_ctx() -> (Arc<Device>, Ctx) {
        let device = Arc::new(null_device());
        let ctx = Ctx::null(&device, 7);
        (device, ctx)
    }

    /// `create` mirrors the C `lg1xx_fence_create` field writes at
    /// `lg1xx_winsys.c:1353` to `:1357`: the device from the context, the ctx
    /// id, the GFX ip type and the seq. Negative control: setting a different
    /// ip type or a different seq fails the assert.
    #[test]
    fn fence_create_mirrors_the_c_fields() {
        let (device, ctx) = fence_ctx();
        let fence = Fence::create(&ctx, 42);
        assert_eq!(fence.ctx_id, 7);
        assert_eq!(fence.ip_type, GSGPU_HW_IP_GFX);
        assert_eq!(fence.seq, 42);
        // The fence device is the context device, the shared C `ws` pointer.
        assert!(Arc::ptr_eq(&fence.device, ctx.device()));
        assert!(Arc::ptr_eq(&device, ctx.device()));
    }

    /// `set_ip_type` sets the target ring, mirroring the C
    /// `lg1xx_fence_set_ip_type` at `lg1xx_winsys.c:1399`. The C caller at
    /// `lg1xx_context.c:989` to `:990` creates the fence then mutates it, the
    /// sole owner, so the `Arc::get_mut` is the Rust form of that mutation.
    /// Negative control: dropping the assignment leaves the GFX default, failing
    /// the assert.
    #[test]
    fn set_ip_type_sets_the_ip_type() {
        let (_device, ctx) = fence_ctx();
        let mut fence = Fence::create(&ctx, 1);
        Arc::get_mut(&mut fence)
            .expect("a freshly created fence is the sole Arc owner")
            .set_ip_type(GSGPU_HW_IP_DMA);
        assert_eq!(fence.ip_type, GSGPU_HW_IP_DMA);
    }

    /// `get_seq` returns the wrapped seq, mirroring the C
    /// `lg1xx_fence_get_seq` at `lg1xx_winsys.c:1476`. Negative control:
    /// returning a constant fails the assert.
    #[test]
    fn get_seq_returns_the_wrapped_seq() {
        let (_device, ctx) = fence_ctx();
        let fence = Fence::create(&ctx, 99);
        assert_eq!(fence.get_seq(), 99);
    }

    /// `wait` short-circuits a seq==0 fence, already signalled, and returns true
    /// without the ioctl, mirroring the C `:1443`. Negative control: dropping
    /// the short-circuit sends the zero fence through the `WAIT_CS` ioctl, which
    /// the null device rejects, returning false and failing the assert.
    #[test]
    fn wait_short_circuits_a_seq_zero_fence() {
        let (_device, ctx) = fence_ctx();
        let fence = Fence::create(&ctx, 0);
        assert!(fence.wait(0));
        assert!(fence.wait(u64::MAX));
    }

    /// `wait` on a live fence fires the `WAIT_CS` ioctl and, on the null device
    /// where it is rejected, returns false, mirroring the C `if (r)` at
    /// `lg1xx_winsys.c:1457`. The success path lands at the P7 parity harness.
    /// Negative control: a wait that returned true for the rejected ioctl fails
    /// the assert.
    #[test]
    fn wait_reports_false_for_a_live_fence_on_a_rejected_ioctl() {
        let (_device, ctx) = fence_ctx();
        let fence = Fence::create(&ctx, 5);
        assert!(!fence.wait(0));
        assert!(!fence.wait(1_000_000));
    }

    /// `now_ns` is a positive monotonic clock, mirroring the C `os_time_get_nano`
    /// at `lg1xx_winsys.c:44`. Negative control: returning zero or a constant
    /// fails the assert.
    #[test]
    fn now_ns_is_positive_and_monotonic() {
        let a = now_ns();
        let b = now_ns();
        assert!(a > 0);
        assert!(b > a);
    }

    /// `wait_deadline` passes a non-zero timeout through and defaults a zero one
    /// to three seconds from now, mirroring the C `:1450`. The deadline is read
    /// between two `now_ns` samples, so a zero timeout must land in
    /// `[lo + 3s, hi + 3s]`. Negative control: a zero timeout that does not land
    /// in that window, or a non-zero one altered, fails the assert.
    #[test]
    fn wait_deadline_passes_through_and_defaults_zero() {
        assert_eq!(wait_deadline(12345), 12345);
        let lo = now_ns();
        let d = wait_deadline(0);
        let hi = now_ns();
        assert!(d >= lo.wrapping_add(DEFAULT_WAIT_NS));
        assert!(d <= hi.wrapping_add(DEFAULT_WAIT_NS));
    }

    /// On `/dev/null` the gsgpu `FENCE_TO_HANDLE` ioctl is rejected, so
    /// `export_sync_file` maps the ioctl `Err` to -1 for a live fence, mirroring
    /// the C `if (r)` at `lg1xx_winsys.c:1541`. A seq==0 fence short-circuits to
    /// `Device::export_signalled_sync_file`, which also rejects on the null
    /// device, so both arms return -1 and the short-circuit is not separately
    /// observable here. The success path lands at P7. Negative control:
    /// returning `fh.out.handle` (0 on the rejected ioctl) instead of -1 fails
    /// the live-fence assert.
    #[test]
    fn export_sync_file_returns_minus_one_on_the_null_device() {
        let (_device, ctx) = fence_ctx();
        let seq0 = Fence::create(&ctx, 0);
        let seq5 = Fence::create(&ctx, 5);
        assert_eq!(seq0.export_sync_file(), -1);
        assert_eq!(seq5.export_sync_file(), -1);
    }

    /// On `/dev/null` the gsgpu `FENCE_TO_HANDLE` ioctl is rejected, so
    /// `export_syncobj` maps the ioctl `Err` to -1 for a live fence, mirroring
    /// the C `if (r)` at `lg1xx_winsys.c:1654`. A seq==0 fence mints a SIGNALED
    /// syncobj through `Device::syncobj_create`, which also rejects, so both
    /// arms return -1. The success path lands at P7. Negative control:
    /// returning `fh.out.handle` (0) instead of -1 fails the live-fence assert.
    #[test]
    fn export_syncobj_returns_minus_one_on_the_null_device() {
        let (_device, ctx) = fence_ctx();
        let seq0 = Fence::create(&ctx, 0);
        let seq5 = Fence::create(&ctx, 5);
        assert_eq!(seq0.export_syncobj(), -1);
        assert_eq!(seq5.export_syncobj(), -1);
    }

    /// On `/dev/null` the gsgpu `FENCE_TO_HANDLE` ioctl is rejected, so
    /// `export_syncobj_fd` maps the ioctl `Err` to -1 for a live fence,
    /// mirroring the C `if (r)` at `lg1xx_winsys.c:1692`. A seq==0 fence mints a
    /// SIGNALED syncobj, which `syncobj_create` rejects, so the negative handle
    /// short-circuits to -1 at `:1677`. Both arms return -1. The success path
    /// lands at P7. Negative control: returning `fh.out.handle` (0) instead of
    /// -1 fails the live-fence assert.
    #[test]
    fn export_syncobj_fd_returns_minus_one_on_the_null_device() {
        let (_device, ctx) = fence_ctx();
        let seq0 = Fence::create(&ctx, 0);
        let seq5 = Fence::create(&ctx, 5);
        assert_eq!(seq0.export_syncobj_fd(), -1);
        assert_eq!(seq5.export_syncobj_fd(), -1);
    }

    /// `lg1xx_fence_reference` moves a fence reference into `dst`, replacing the
    /// old, which the `Arc` drop destroys, mirroring the C refcount dance at
    /// `lg1xx_winsys.c:1419`. The two fences carry different seqs, so the
    /// replace is observable through `get_seq`. Negative control: a reference
    /// that did not replace the old fails the seq assert.
    #[test]
    fn fence_reference_replaces_the_old() {
        let (_device, ctx) = fence_ctx();
        let old = Fence::create(&ctx, 11);
        let new = Fence::create(&ctx, 22);
        let mut dst = Some(old);
        lg1xx_fence_reference(&mut dst, Some(new));
        assert_eq!(dst.as_ref().unwrap().get_seq(), 22);
    }

    /// `lg1xx_fence_reference` with a `None` src stores `None`, mirroring the C
    /// `!src` arm at `lg1xx_winsys.c:1426`. Negative control: a reference that
    /// kept the old fails the `is_none` assert.
    #[test]
    fn fence_reference_stores_none() {
        let (_device, ctx) = fence_ctx();
        let old = Fence::create(&ctx, 11);
        let mut dst = Some(old);
        lg1xx_fence_reference(&mut dst, None);
        assert!(dst.is_none());
    }

    /// The C `old == src` early return (`lg1xx_winsys.c:1423`) is the `Arc`
    /// `ptr_eq` check: re-storing the same fence leaves `dst` untouched. The early
    /// return is an optimization, unobservable in the final state, so this test
    /// is weak: it pins that the path does not corrupt `dst`. Negative control:
    /// a reference that replaced `dst` with a different fence fails the `ptr_eq`
    /// assert.
    #[test]
    fn fence_reference_self_assign_keeps_the_same_fence() {
        let (_device, ctx) = fence_ctx();
        let fence = Fence::create(&ctx, 42);
        let mut dst = Some(Arc::clone(&fence));
        let src = Arc::clone(&fence);
        lg1xx_fence_reference(&mut dst, Some(src));
        assert!(Arc::ptr_eq(dst.as_ref().unwrap(), &fence));
        assert_eq!(dst.as_ref().unwrap().get_seq(), 42);
    }

    /// `parse_wait_ms` clones the C `(unsigned)strtoul(ev, NULL, 0)` at
    /// `lg1xx_winsys.c:106`: skip isspace, optional sign, base-0 detection, u32
    /// wrapping accumulation. An unset or empty value keeps the 3000 default.
    /// Negative control: a parse that skipped the base-0 detection, the sign or
    /// the wrapping fails its row.
    #[test]
    fn parse_wait_ms_clones_strtoul_base_zero() {
        // Unset and empty keep the default.
        assert_eq!(parse_wait_ms(None), 3000);
        assert_eq!(parse_wait_ms(Some(b"")), 3000);
        // Plain decimal.
        assert_eq!(parse_wait_ms(Some(b"3000")), 3000);
        assert_eq!(parse_wait_ms(Some(b"  3000")), 3000);
        assert_eq!(parse_wait_ms(Some(b"+5")), 5);
        // Leading zero is octal.
        assert_eq!(parse_wait_ms(Some(b"010")), 8);
        assert_eq!(parse_wait_ms(Some(b"0")), 0);
        // 0x prefix is hex.
        assert_eq!(parse_wait_ms(Some(b"0x10")), 16);
        // Negative wraps in u32, matching the (unsigned) truncation.
        assert_eq!(parse_wait_ms(Some(b"-3")), 0xFFFF_FFFD);
        // A non-digit run stops the parse.
        assert_eq!(parse_wait_ms(Some(b"abc")), 0);
        assert_eq!(parse_wait_ms(Some(b"12abc")), 12);
        // Past u32 range wraps to zero, matching the (unsigned) truncation.
        assert_eq!(parse_wait_ms(Some(b"4294967296")), 0);
    }

    /// `lg1xx_read_wait_deadline_ns` reads `LG1XX_READ_WAIT_MS` per call and
    /// returns `now_ns() + ms` milliseconds, mirroring the C at
    /// `lg1xx_winsys.c:103`. The deadline is read between two `now_ns` samples,
    /// so a 100 ms value must land in `[lo + 100ms, hi + 100ms]`. Negative
    /// control: a deadline that ignored the env value or the clock fails the
    /// window assert.
    #[test]
    fn read_wait_deadline_uses_the_env_ms() {
        let _knob = READ_WAIT_KNOB.lock().expect("READ_WAIT_KNOB not poisoned");
        // SAFETY: set_var races a concurrent var_os, test-only, accepted.
        unsafe { std::env::set_var("LG1XX_READ_WAIT_MS", "100") };
        let lo = now_ns();
        let d = lg1xx_read_wait_deadline_ns();
        let hi = now_ns();
        assert!(d >= lo.wrapping_add(100_000_000));
        assert!(d <= hi.wrapping_add(100_000_000));
        // SAFETY: as above, remove_var races a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_READ_WAIT_MS") };
    }

    /// `lg1xx_read_wait_deadline_ns` defaults 3000 ms for an unset value,
    /// mirroring the C `:106`. The deadline must land in `[lo + 3s, hi + 3s]`.
    /// Negative control: a default that used a different ms or no clock fails
    /// the window assert.
    #[test]
    fn read_wait_deadline_defaults_to_3000_ms() {
        let _knob = READ_WAIT_KNOB.lock().expect("READ_WAIT_KNOB not poisoned");
        // SAFETY: remove_var races a concurrent var_os, test-only, accepted.
        unsafe { std::env::remove_var("LG1XX_READ_WAIT_MS") };
        let lo = now_ns();
        let d = lg1xx_read_wait_deadline_ns();
        let hi = now_ns();
        assert!(d >= lo.wrapping_add(3_000_000_000));
        assert!(d <= hi.wrapping_add(3_000_000_000));
    }
}
