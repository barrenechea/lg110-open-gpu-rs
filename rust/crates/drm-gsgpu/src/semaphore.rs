use std::ffi::c_int;
use std::sync::{Arc, Mutex};

use lg1xx_uapi::CsChunkDep;

use crate::context::{Context, RingIndex};
use crate::drm::lock;

#[derive(Debug)]
struct Signal {
    fence: CsChunkDep,
    is_queued: bool,
}

#[derive(Debug, Default)]
pub struct Semaphore {
    // A thread that holds this lock never takes the ring lock of a context.
    signal: Mutex<Option<Signal>>,
}

impl Semaphore {
    fn is_signaled(&self) -> bool {
        lock(&self.signal).is_some()
    }
}

#[derive(Debug)]
pub(crate) struct QueuedSignal {
    fence: CsChunkDep,
    semaphore: Arc<Semaphore>,
}

impl QueuedSignal {
    /// Takes the signal off its semaphore and returns the fence to wait for.
    pub(crate) fn take_fence(self) -> CsChunkDep {
        *lock(&self.semaphore.signal) = None;
        self.fence
    }
}

/// Stores a signal and adds a reference for the first wait to take over.
///
/// # Safety
///
/// `sem` must be a live semaphore handle.
unsafe fn store_signal(sem: *const Semaphore, fence: CsChunkDep) -> c_int {
    // SAFETY: the caller passes a live handle.
    let mut signal = lock(unsafe { &(*sem).signal });
    if signal.is_some() {
        return -libc::EINVAL;
    }
    // SAFETY: the handle came from `Arc::into_raw` and holds a reference.
    unsafe { Arc::increment_strong_count(sem) };
    *signal = Some(Signal {
        fence,
        is_queued: false,
    });
    0
}

/// Takes the signal of a semaphore for a queue, with a reference to the semaphore.
///
/// # Safety
///
/// `sem` must be a semaphore handle that is live or has a signal no wait took.
unsafe fn take_signal(sem: *const Semaphore) -> Option<QueuedSignal> {
    // SAFETY: the reference of the caller or of the signal keeps the semaphore.
    let mut signal = lock(unsafe { &(*sem).signal });
    let signal = signal.as_mut()?;
    if signal.is_queued {
        // SAFETY: the handle came from `Arc::into_raw` and holds a reference.
        unsafe { Arc::increment_strong_count(sem) };
    }
    signal.is_queued = true;
    Some(QueuedSignal {
        fence: signal.fence,
        // SAFETY: `store_signal` left a reference for the first wait, and a later one adds its own.
        semaphore: unsafe { Arc::from_raw(sem) },
    })
}

/// Creates a semaphore.
///
/// # Safety
///
/// `sem` must be null or valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_create_semaphore(sem: *mut *mut Semaphore) -> c_int {
    if sem.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the caller passes a valid pointer.
    unsafe { *sem = Arc::into_raw(Arc::<Semaphore>::default()).cast_mut() };
    0
}

/// Signals a semaphore with the last submit on a ring.
///
/// # Safety
///
/// `ctx` must be null or a live context handle, and `sem` null or a live semaphore handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_signal_semaphore(
    ctx: *mut Context,
    ip_type: u32,
    ip_instance: u32,
    ring: u32,
    sem: *mut Semaphore,
) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    let Some(context) = (unsafe { ctx.as_ref() }) else {
        return -libc::EINVAL;
    };
    // SAFETY: the caller passes null or a live handle.
    let Some(semaphore) = (unsafe { sem.as_ref() }) else {
        return -libc::EINVAL;
    };
    let Some(index) = RingIndex::new(ip_type, ip_instance, ring) else {
        return -libc::EINVAL;
    };
    if semaphore.is_signaled() {
        return -libc::EINVAL;
    }
    let mut rings = lock(&context.rings);
    let fence = CsChunkDep {
        ip_type,
        ip_instance,
        ring,
        ctx_id: context.id,
        handle: index.find(&mut rings).last_seq,
    };
    // SAFETY: the caller passes a live handle.
    unsafe { store_signal(sem, fence) }
}

/// Makes the next submit on a ring wait for the signal of a semaphore.
///
/// # Safety
///
/// `ctx` must be null or a live context handle, and `sem` null or a semaphore handle that is live
/// or has a signal no wait took.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_wait_semaphore(
    ctx: *mut Context,
    ip_type: u32,
    ip_instance: u32,
    ring: u32,
    sem: *mut Semaphore,
) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    let Some(context) = (unsafe { ctx.as_ref() }) else {
        return -libc::EINVAL;
    };
    let Some(index) = RingIndex::new(ip_type, ip_instance, ring) else {
        return -libc::EINVAL;
    };
    if sem.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the reference of the caller or of the signal keeps the semaphore.
    let Some(signal) = (unsafe { take_signal(sem) }) else {
        return -libc::EINVAL;
    };
    index.find(&mut lock(&context.rings)).signals.push(signal);
    0
}

/// Gives up a semaphore, which lives on while a signal or a queue holds it.
///
/// # Safety
///
/// `sem` must be null or a semaphore handle that still holds the reference of its creation or of a
/// signal no wait took. The call gives up one of them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_destroy_semaphore(sem: *mut Semaphore) -> c_int {
    if sem.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the handle came from `Arc::into_raw` and the call gives up one reference.
    drop(unsafe { Arc::from_raw(sem) });
    0
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    const IP_TYPE: u32 = 2;
    const RING: u32 = 3;

    fn context(id: u32) -> Context {
        Context::new(ptr::null(), id)
    }

    fn semaphore() -> *mut Semaphore {
        let mut semaphore = ptr::null_mut();
        // SAFETY: the pointer is valid for writes.
        assert_eq!(unsafe { gsgpu_cs_create_semaphore(&raw mut semaphore) }, 0);
        semaphore
    }

    fn signal(context: &mut Context, semaphore: *mut Semaphore) -> c_int {
        // SAFETY: the tests pass live handles.
        unsafe { gsgpu_cs_signal_semaphore(context, IP_TYPE, 0, RING, semaphore) }
    }

    fn wait(context: &mut Context, ip_instance: u32, semaphore: *mut Semaphore) -> c_int {
        // SAFETY: the context is live and the semaphore still has a reference.
        unsafe { gsgpu_cs_wait_semaphore(context, IP_TYPE, ip_instance, RING, semaphore) }
    }

    fn destroy(semaphore: *mut Semaphore) {
        // SAFETY: the semaphore still has a reference.
        assert_eq!(unsafe { gsgpu_cs_destroy_semaphore(semaphore) }, 0);
    }

    fn take_fences(context: &Context) -> Vec<CsChunkDep> {
        let index = RingIndex::new(IP_TYPE, 0, RING).unwrap();
        index.find(&mut lock(&context.rings)).take_fences()
    }

    fn fence_of(ctx_id: u32) -> CsChunkDep {
        CsChunkDep {
            ip_type: IP_TYPE,
            ip_instance: 0,
            ring: RING,
            ctx_id,
            handle: 0,
        }
    }

    #[test]
    fn a_destroyed_semaphore_keeps_its_signal_for_a_wait() {
        let mut context = context(1);
        let semaphore = semaphore();

        assert_eq!(signal(&mut context, semaphore), 0);
        destroy(semaphore);
        assert_eq!(wait(&mut context, 1, semaphore), -libc::EINVAL);
        assert_eq!(wait(&mut context, 0, semaphore), 0);
        assert_eq!(take_fences(&context), [fence_of(1)]);
    }

    #[test]
    fn a_context_drops_a_destroyed_semaphore_of_its_queue() {
        let mut context = context(1);
        let semaphore = semaphore();

        assert_eq!(signal(&mut context, semaphore), 0);
        assert_eq!(wait(&mut context, 0, semaphore), 0);
        destroy(semaphore);
    }

    #[test]
    fn a_signal_outlives_its_context() {
        let (mut signaling, mut waiting) = (context(1), context(2));
        let semaphore = semaphore();

        assert_eq!(signal(&mut signaling, semaphore), 0);
        drop(signaling);
        assert_eq!(wait(&mut waiting, 0, semaphore), 0);
        assert_eq!(take_fences(&waiting), [fence_of(1)]);
        destroy(semaphore);
    }

    #[test]
    fn an_older_queue_entry_ends_a_newer_signal() {
        let (mut first, mut second) = (context(1), context(2));
        let semaphore = semaphore();

        assert_eq!(signal(&mut first, semaphore), 0);
        assert_eq!(wait(&mut first, 0, semaphore), 0);
        assert_eq!(wait(&mut first, 0, semaphore), 0);
        assert_eq!(wait(&mut second, 0, semaphore), 0);
        assert_eq!(take_fences(&first), [fence_of(1); 2]);
        assert_eq!(signal(&mut second, semaphore), 0);
        assert_eq!(take_fences(&second), [fence_of(1)]);
        assert_eq!(wait(&mut first, 0, semaphore), -libc::EINVAL);
        destroy(semaphore);
        destroy(semaphore);
    }

    #[test]
    fn a_second_store_keeps_the_first_signal() {
        let mut context = context(1);
        let semaphore = semaphore();

        // SAFETY: the handle is live.
        assert_eq!(unsafe { store_signal(semaphore, fence_of(3)) }, 0);
        assert_eq!(
            // SAFETY: the handle is live.
            unsafe { store_signal(semaphore, fence_of(4)) },
            -libc::EINVAL
        );
        assert_eq!(wait(&mut context, 0, semaphore), 0);
        assert_eq!(take_fences(&context), [fence_of(3)]);
        destroy(semaphore);
    }
}
