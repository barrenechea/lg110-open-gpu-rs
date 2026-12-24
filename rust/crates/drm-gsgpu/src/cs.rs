use std::ffi::c_int;
use std::mem::MaybeUninit;
use std::slice;

use lg1xx_uapi::{
    Cs, CsChunk, CsChunkDep, CsChunkFence, CsChunkIb, CsIn, DRM_IOCTL_GSGPU_CS,
    DRM_IOCTL_GSGPU_WAIT_CS, DRM_IOCTL_GSGPU_WAIT_FENCES, Fence, GSGPU_CHUNK_ID_DEPENDENCIES,
    GSGPU_CHUNK_ID_FENCE, GSGPU_CHUNK_ID_IB, WaitCs, WaitCsIn, WaitFences, WaitFencesIn,
};

use crate::context::{Context, RingIndex, is_ring};
use crate::drm::{self, errno, lock, low_32_bits, message};
use crate::types::{
    CsFence, CsRequest, GSGPU_CS_MAX_IBS_PER_SUBMIT, GSGPU_QUERY_FENCE_TIMEOUT_IS_ABSOLUTE,
    GSGPU_TIMEOUT_INFINITE,
};

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const NULL_SUBMIT_SEQ: u64 = 0;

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

/// Describes data to the kernel. The data must outlive the submit.
fn chunk<T>(chunk_id: u32, data: &[T]) -> CsChunk {
    let words = size_of_val(data) / size_of::<u32>();
    CsChunk {
        chunk_id,
        // INFALLIBLE: usize has 64 bits.
        length_dw: low_32_bits(u64::try_from(words).unwrap_or(0)),
        chunk_data: drm::address(data.as_ptr()),
    }
}

/// Borrows an array of the caller, whose pointer may be anything when it is empty.
///
/// # Safety
///
/// `values` must hold `count` values unless `count` is 0.
unsafe fn array<'a, T>(count: u32, values: *const T) -> &'a [T] {
    if count == 0 {
        return &[];
    }
    // INFALLIBLE: usize has 64 bits.
    let count = usize::try_from(count).unwrap_or(0);
    // SAFETY: the caller passes `count` values.
    unsafe { slice::from_raw_parts(values, count) }
}

/// Builds the kernel form of the fences a request waits for.
///
/// # Safety
///
/// `dependencies` must hold `count` fences of live contexts unless `count` is 0.
unsafe fn dependency_data(count: u32, dependencies: *const CsFence) -> Vec<CsChunkDep> {
    // SAFETY: the caller vouches for the array.
    unsafe { array(count, dependencies) }
        .iter()
        .map(|fence| CsChunkDep {
            ip_type: fence.ip_type,
            ip_instance: fence.ip_instance,
            ring: fence.ring,
            // SAFETY: the caller passes live contexts.
            ctx_id: unsafe { (*fence.context).id },
            handle: fence.fence,
        })
        .collect()
}

/// Submits one request and stores its sequence number.
///
/// # Safety
///
/// Every pointer and count of the request must be as `gsgpu_cs_submit` requires.
unsafe fn submit_one(context: &Context, request: &mut CsRequest) -> Result<(), c_int> {
    let CsRequest {
        ip_type,
        ip_instance,
        ring,
        ..
    } = *request;
    if !is_ring(ip_type, ring) || request.number_of_ibs > GSGPU_CS_MAX_IBS_PER_SUBMIT {
        return Err(-libc::EINVAL);
    }
    if request.number_of_ibs == 0 {
        request.seq_no = NULL_SUBMIT_SEQ;
        return Ok(());
    }
    let index = RingIndex::new(ip_type, ip_instance, ring).ok_or(-libc::EINVAL)?;
    // SAFETY: the caller vouches for the array.
    let ibs: Vec<CsChunkIb> = unsafe { array(request.number_of_ibs, request.ibs) }
        .iter()
        .map(|ib| CsChunkIb {
            pad: 0,
            flags: low_32_bits(ib.flags),
            va_start: ib.ib_mc_address,
            ib_bytes: ib.size.wrapping_mul(4),
            ip_type,
            ip_instance,
            ring,
        })
        .collect();
    // SAFETY: the caller passes null or a live buffer.
    let user_fence = unsafe { request.fence_info.handle.as_ref() }.map(|bo| CsChunkFence {
        handle: bo.handle,
        offset: low_32_bits(request.fence_info.offset.wrapping_mul(8)),
    });
    // SAFETY: the caller vouches for the array.
    let dependencies =
        unsafe { dependency_data(request.number_of_dependencies, request.dependencies) };
    // SAFETY: the caller passes null or a live list.
    let bo_list_handle = unsafe { request.resources.as_ref() }.map_or(0, |list| list.handle);

    let mut rings = lock(&context.rings);
    let ring = index.find(&mut rings);
    let signal_fences = ring.take_fences();
    let mut chunks: Vec<CsChunk> = ibs
        .iter()
        .map(|ib| chunk(GSGPU_CHUNK_ID_IB, slice::from_ref(ib)))
        .collect();
    chunks.extend(
        user_fence
            .iter()
            .map(|fence| chunk(GSGPU_CHUNK_ID_FENCE, slice::from_ref(fence))),
    );
    chunks.extend(
        [&dependencies, &signal_fences]
            .into_iter()
            .filter(|fences| !fences.is_empty())
            .map(|fences| chunk(GSGPU_CHUNK_ID_DEPENDENCIES, fences)),
    );
    let addresses: Vec<u64> = chunks.iter().map(|chunk| drm::address(chunk)).collect();
    let mut cs = Cs {
        r#in: CsIn {
            ctx_id: context.id,
            bo_list_handle,
            // INFALLIBLE: a request has at most 7 chunks.
            num_chunks: u32::try_from(addresses.len()).unwrap_or(0),
            pad: 0,
            chunks: drm::address(addresses.as_ptr()),
        },
    };
    let fd = &context.device().fd;
    // SAFETY: CS takes a `Cs`, whose pointers lead to the chunks and data above.
    match unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_CS, &mut cs) } {
        0 => {
            // SAFETY: both sides of the union are integers.
            let sequence = unsafe { cs.out.handle };
            request.seq_no = sequence;
            ring.last_seq = sequence;
            Ok(())
        }
        code => Err(code),
    }
}

/// Submits requests in order and stops at the first failure.
///
/// # Safety
///
/// `context` must be null or a live context handle and `ibs_request` null or hold
/// `number_of_requests` requests. In each one, `ibs` and `dependencies` must hold as many values as
/// their counts say, `resources` and the buffer of `fence_info` must be null or live handles, and
/// each dependency must name a live context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_submit(
    context: *mut Context,
    _flags: u64,
    ibs_request: *mut CsRequest,
    number_of_requests: u32,
) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -libc::EINVAL;
    };
    if ibs_request.is_null() {
        return -libc::EINVAL;
    }
    let mut request = ibs_request;
    for _ in 0..number_of_requests {
        // SAFETY: the caller vouches for each request.
        let submission = unsafe { &mut *request };
        // SAFETY: the caller vouches for its pointers and counts.
        if let Err(code) = unsafe { submit_one(context, submission) } {
            return code;
        }
        // SAFETY: the pointer moves to the next request or the end of the array.
        request = unsafe { request.add(1) };
    }
    0
}

/// Waits until a submit is done or the timeout ends.
///
/// # Safety
///
/// `fence` must be null or valid with a context that is null or live, and `expired` null or valid
/// for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_query_fence_status(
    fence: *mut CsFence,
    timeout_ns: u64,
    flags: u64,
    expired: *mut u32,
) -> c_int {
    if expired.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the caller passes null or a valid pointer.
    let Some(fence) = (unsafe { fence.as_ref() }) else {
        return -libc::EINVAL;
    };
    // SAFETY: the caller passes null or a live context.
    let Some(context) = (unsafe { fence.context.as_ref() }) else {
        return -libc::EINVAL;
    };
    if !is_ring(fence.ip_type, fence.ring) {
        return -libc::EINVAL;
    }
    if fence.fence == NULL_SUBMIT_SEQ {
        // SAFETY: the caller passes a valid pointer.
        unsafe { *expired = 1 };
        return 0;
    }
    // SAFETY: the caller passes a valid pointer.
    unsafe { *expired = 0 };
    let is_absolute = flags & GSGPU_QUERY_FENCE_TIMEOUT_IS_ABSOLUTE != 0;
    let mut wait = WaitCs {
        r#in: WaitCsIn {
            handle: fence.fence,
            timeout: if is_absolute {
                timeout_ns
            } else {
                absolute_timeout(timeout_ns)
            },
            ip_type: fence.ip_type,
            ip_instance: fence.ip_instance,
            ring: fence.ring,
            ctx_id: context.id,
        },
    };
    let fd = &context.device().fd;
    // SAFETY: WAIT_CS takes a `WaitCs`, which holds no pointer.
    let code = unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_WAIT_CS, &mut wait) };
    if code != 0 {
        return code;
    }
    // SAFETY: both sides of the union are integers.
    let is_busy = unsafe { wait.out.status } != 0;
    // SAFETY: the caller passes a valid pointer.
    unsafe { *expired = u32::from(!is_busy) };
    0
}

/// Waits until one or all submits are done or the timeout ends.
///
/// # Safety
///
/// `fences` must be null or hold `fence_count` fences, each with a context that is null or live,
/// `status` and `first` null or valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_cs_wait_fences(
    fences: *mut CsFence,
    fence_count: u32,
    wait_all: bool,
    timeout_ns: u64,
    status: *mut u32,
    first: *mut u32,
) -> c_int {
    if fences.is_null() || status.is_null() {
        return -libc::EINVAL;
    }
    // SAFETY: the caller vouches for the array.
    let fences = unsafe { array(fence_count, fences) };
    // SAFETY: the caller passes null or a live context.
    let Some(first_context) = fences
        .first()
        .and_then(|fence| unsafe { fence.context.as_ref() })
    else {
        return -libc::EINVAL;
    };
    let kernel_fence = |fence: &CsFence| {
        // SAFETY: the caller passes null or live contexts.
        let context = unsafe { fence.context.as_ref() }?;
        is_ring(fence.ip_type, fence.ring).then_some(Fence {
            ctx_id: context.id,
            ip_type: fence.ip_type,
            ip_instance: fence.ip_instance,
            ring: fence.ring,
            seq_no: fence.fence,
        })
    };
    let kernel_fences: Option<Vec<Fence>> = fences.iter().map(kernel_fence).collect();
    let Some(kernel_fences) = kernel_fences else {
        return -libc::EINVAL;
    };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *status = 0 };
    let mut wait = WaitFences {
        r#in: WaitFencesIn {
            fences: drm::address(kernel_fences.as_ptr()),
            fence_count,
            wait_all: u32::from(wait_all),
            timeout_ns: absolute_timeout(timeout_ns),
        },
    };
    let fd = &first_context.device().fd;
    // SAFETY: WAIT_FENCES takes a `WaitFences`, whose pointer covers the fences it counts.
    let code = unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_WAIT_FENCES, &mut wait) };
    if code != 0 {
        return code;
    }
    // SAFETY: both sides of the union are integers.
    let answer = unsafe { wait.out };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *status = answer.status };
    if !first.is_null() {
        // SAFETY: the caller passes a valid pointer.
        unsafe { *first = answer.first_signaled };
    }
    0
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    #[test]
    fn dependency_data_reads_no_pointer_for_a_count_of_0() {
        // SAFETY: a count of 0 allows any pointer.
        assert_eq!(unsafe { dependency_data(0, ptr::null()) }, []);
    }

    #[test]
    fn dependency_data_names_the_context_of_each_fence() {
        let mut contexts = [5, 6].map(|id| Context::new(ptr::null(), id));
        let fences = contexts.each_mut().map(|context| CsFence {
            context,
            ip_type: 9,
            ip_instance: 7,
            ring: 10,
            fence: 1 << 40,
        });

        // SAFETY: the array holds two fences of live contexts.
        let data = unsafe { dependency_data(2, fences.as_ptr()) };
        assert_eq!(
            data,
            [5, 6].map(|ctx_id| CsChunkDep {
                ip_type: 9,
                ip_instance: 7,
                ring: 10,
                ctx_id,
                handle: 1 << 40,
            })
        );
    }
}
