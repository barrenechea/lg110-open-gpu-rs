use std::ffi::c_int;
use std::sync::{Mutex, PoisonError};

use lg1xx_uapi::{
    CsChunkDep, Ctx, CtxIn, CtxOut, DRM_IOCTL_GSGPU_CTX, GSGPU_CTX_OP_ALLOC_CTX,
    GSGPU_CTX_OP_FREE_CTX, GSGPU_CTX_OP_QUERY_STATE, GSGPU_CTX_PRIORITY_NORMAL,
};

use crate::device::Device;
use crate::drm;
use crate::semaphore::QueuedSignal;

// `GSGPU_HW_IP_NUM` of the libdrm `gsgpu_drm.h`. The kernel header has 9.
const IP_TYPE_COUNT: usize = 8;
const MAX_RINGS: usize = 8;

type Rings = [[Ring; MAX_RINGS]; IP_TYPE_COUNT];

#[derive(Debug, Default)]
pub(crate) struct Ring {
    pub(crate) last_seq: u64,
    pub(crate) signals: Vec<QueuedSignal>,
}

impl Ring {
    /// Empties the queue, ends its signals and returns their fences, the newest first.
    pub(crate) fn take_fences(&mut self) -> Vec<CsChunkDep> {
        self.signals
            .drain(..)
            .rev()
            .map(QueuedSignal::take_fence)
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RingIndex {
    ip_type: usize,
    ring: usize,
}

impl RingIndex {
    pub(crate) fn new(ip_type: u32, ip_instance: u32, ring: u32) -> Option<Self> {
        if ip_instance != 0 {
            return None;
        }
        let ip_type = usize::try_from(ip_type).ok()?;
        let ring = usize::try_from(ring).ok()?;
        (ip_type < IP_TYPE_COUNT && ring < MAX_RINGS).then_some(Self { ip_type, ring })
    }

    pub(crate) fn find(self, rings: &mut Rings) -> &mut Ring {
        &mut rings[self.ip_type][self.ring]
    }
}

/// Reports whether the library knows a ring, whatever its instance.
pub(crate) fn is_ring(ip_type: u32, ring: u32) -> bool {
    RingIndex::new(ip_type, 0, ring).is_some()
}

#[derive(Debug)]
pub struct Context {
    dev: *const Device,
    pub(crate) id: u32,
    pub(crate) rings: Mutex<Rings>,
}

impl Context {
    pub(crate) fn new(dev: *const Device, id: u32) -> Self {
        Self {
            dev,
            id,
            rings: Mutex::default(),
        }
    }

    pub(crate) fn device(&self) -> &Device {
        // SAFETY: the device outlives the context.
        unsafe { &*self.dev }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        let rings = self.rings.get_mut().unwrap_or_else(PoisonError::into_inner);
        for ring in rings.iter_mut().flatten() {
            ring.take_fences();
        }
    }
}

/// Issues one operation on a context.
fn call(dev: &Device, op: u32, ctx_id: u32, priority: i32) -> Result<CtxOut, c_int> {
    let mut ctx = Ctx {
        r#in: CtxIn {
            op,
            flags: 0,
            ctx_id,
            priority,
        },
    };
    // SAFETY: CTX takes a `Ctx`, which holds no pointer.
    match unsafe { drm::command(dev.fd.0, DRM_IOCTL_GSGPU_CTX, &mut ctx) } {
        // SAFETY: both sides of the union are integers.
        0 => Ok(unsafe { ctx.out }),
        code => Err(code),
    }
}

/// Creates a context with a priority.
///
/// # Safety
///
/// `dev` must be null or a live device handle that outlives the context, and `context` null or
/// valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_ctx_create2(
    dev: *mut Device,
    priority: u32,
    context: *mut *mut Context,
) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    let Some(device) = (unsafe { dev.as_ref() }) else {
        return -libc::EINVAL;
    };
    if context.is_null() {
        return -libc::EINVAL;
    }
    match call(device, GSGPU_CTX_OP_ALLOC_CTX, 0, priority.cast_signed()) {
        Ok(out) => {
            // SAFETY: both sides of the union are integers.
            let id = unsafe { out.alloc.ctx_id };
            // SAFETY: the caller passes a valid pointer.
            unsafe { *context = Box::into_raw(Box::new(Context::new(dev, id))) };
            0
        }
        Err(code) => code,
    }
}

/// Creates a context with the normal priority.
///
/// # Safety
///
/// As for `gsgpu_cs_ctx_create2`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_ctx_create(
    dev: *mut Device,
    context: *mut *mut Context,
) -> c_int {
    // SAFETY: the caller upholds the contract.
    unsafe { gsgpu_cs_ctx_create2(dev, GSGPU_CTX_PRIORITY_NORMAL.cast_unsigned(), context) }
}

/// Frees a context, also when the kernel refuses.
///
/// # Safety
///
/// `context` must be null or a live context handle, and is not one after the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_ctx_free(context: *mut Context) -> c_int {
    if context.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the handle came from `Box::into_raw` and the caller gives it up.
    let context = unsafe { Box::from_raw(context) };
    call(context.device(), GSGPU_CTX_OP_FREE_CTX, context.id, 0)
        .err()
        .unwrap_or(0)
}

/// Queries whether the GPU was reset since the last query of the context.
///
/// # Safety
///
/// `context` must be null or a live context handle, `state` and `hangs` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_query_reset_state(
    context: *mut Context,
    state: *mut u32,
    hangs: *mut u32,
) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -libc::EINVAL;
    };
    match call(context.device(), GSGPU_CTX_OP_QUERY_STATE, context.id, 0) {
        Ok(out) => {
            // SAFETY: both sides of the union are integers.
            let answer = unsafe { out.state };
            // SAFETY: the caller passes a valid pointer.
            unsafe { *state = answer.reset_status };
            // SAFETY: the caller passes a valid pointer.
            unsafe { *hangs = answer.hangs };
            0
        }
        Err(code) => code,
    }
}
