//! The fence: the C `struct lg1xx_fence` (`lg1xx_winsys.c:1337`) and its
//! create, set-ip-type, wait and get-seq functions.
//!
//! The fence wraps a submission sequence so the screen, the readback and the
//! queue can wait on it with `WAIT_CS`. The C `ws` (`:1338`) becomes the
//! `Arc<Device>`, and the C `refcnt` (`:1342`) is carried by the `Arc` strong
//! count, the `Bo` precedent (`lg1xx_winsys.c:547`). The C `lg1xx_fence_destroy`
//! (`:1406`) is the `Arc` drop, the `refcnt` the strong count and the `FREE` the
//! struct drop, and the fence holds no resource to release, so there is no
//! `Drop` impl. The C `lg1xx_fence_reference` (`:1419`) is the `Arc` clone and
//! move, deferred with the C `lg1xx_bo_reference` (`:613`). Unit 15n lands
//! `Device::last_submit_fence` (`lg1xx_winsys.c:1366`), which reaches this
//! module through `Fence::from_recorded`. The sync-object exports (`:1494` to
//! `:1699`) land with the syncobj unit.
//!
//! The C diagnostics (the `fprintf` at `lg1xx_winsys.c:1461`) and the
//! T-WAIT-TRACE timing (`:1439` to `:1467`) land with the log sink at P7.

use core::ffi::c_void;
use core::mem;
use std::sync::Arc;

use rustix::time::{ClockId, clock_gettime};

use lg1xx_uapi::{DRM_IOCTL_GSGPU_WAIT_CS, GSGPU_HW_IP_GFX, WaitCs};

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

/// Mirror of the C static `now_ns` (`lg1xx_winsys.c:44`): the absolute
/// `CLOCK_MONOTONIC` nanosecond clock the zero-timeout `WAIT_CS` default at
/// `lg1xx_winsys.c:1450` is computed from. The C `os_time_get_nano` reads
/// `CLOCK_MONOTONIC`, the clock the kernel subtracts the deadline against
/// (`gsgpu_gem.c:456`).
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

/// The `WAIT_CS` deadline for a wait call, the C `timeout_ns ? timeout_ns :
/// (now_ns() + 3000000000ull)` at `lg1xx_winsys.c:1450`. A zero timeout means
/// three seconds from now, a non-zero one is used as given. The C `+` wraps,
/// the wrapping add matches it, and the overflow needs a monotonic clock past
/// 584 years so it never diverges in practice.
fn wait_deadline(timeout_ns: u64) -> u64 {
    if timeout_ns != 0 {
        timeout_ns
    } else {
        now_ns().wrapping_add(DEFAULT_WAIT_NS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lg1xx_uapi::GSGPU_HW_IP_DMA;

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
}
