use std::ffi::c_int;
use std::slice;

use lg1xx_uapi::{
    self as uapi, BoListEntry, BoListIn, DRM_IOCTL_GSGPU_BO_LIST, GSGPU_BO_LIST_OP_CREATE,
    GSGPU_BO_LIST_OP_DESTROY, GSGPU_BO_LIST_OP_UPDATE,
};

use crate::bo::Bo;
use crate::device::Device;
use crate::drm;

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a const cannot call try_from, and an entry has a few bytes"
)]
const ENTRY_SIZE: u32 = size_of::<BoListEntry>() as u32;

#[derive(Debug)]
pub struct BoList {
    dev: *const Device,
    pub(crate) handle: u32,
}

/// Builds the kernel entries of a list.
///
/// # Safety
///
/// `resources` must hold `count` live buffer handles, and `priorities` must be null or hold `count`
/// values.
unsafe fn entries(
    count: u32,
    resources: *const *mut Bo,
    priorities: *const u8,
) -> Result<Vec<BoListEntry>, c_int> {
    if count == 0 || count > u32::MAX / ENTRY_SIZE {
        return Err(-libc::EINVAL);
    }
    // INFALLIBLE: usize has 64 bits.
    let count = usize::try_from(count).unwrap_or(0);
    // SAFETY: the caller passes `count` handles.
    let resources = unsafe { slice::from_raw_parts(resources, count) };
    let priorities = if priorities.is_null() {
        None
    } else {
        // SAFETY: the caller passes `count` priorities.
        Some(unsafe { slice::from_raw_parts(priorities, count) })
    };
    let entry = |(index, bo): (usize, &*mut Bo)| BoListEntry {
        // SAFETY: the caller passes live handles.
        bo_handle: unsafe { (**bo).handle },
        bo_priority: priorities.map_or(0, |priorities| u32::from(priorities[index])),
    };
    Ok(resources.iter().enumerate().map(entry).collect())
}

/// Issues one operation on a list and returns the handle of the answer.
fn call(
    dev: &Device,
    operation: u32,
    list_handle: u32,
    entries: &[BoListEntry],
) -> Result<u32, c_int> {
    let is_empty = entries.is_empty();
    let mut list = uapi::BoList {
        r#in: BoListIn {
            operation,
            list_handle,
            // INFALLIBLE: `entries` checks the count.
            bo_number: u32::try_from(entries.len()).unwrap_or(0),
            bo_info_size: if is_empty { 0 } else { ENTRY_SIZE },
            bo_info_ptr: if is_empty {
                0
            } else {
                drm::address(entries.as_ptr())
            },
        },
    };
    // SAFETY: BO_LIST takes a `BoList`, whose pointer covers the entries it counts.
    match unsafe { drm::command(dev.fd.0, DRM_IOCTL_GSGPU_BO_LIST, &mut list) } {
        // SAFETY: both sides of the union are integers.
        0 => Ok(unsafe { list.out.list_handle }),
        code => Err(code),
    }
}

/// Creates a list of buffers for command submissions.
///
/// # Safety
///
/// `dev` must be a live device handle that outlives the list, `resources` must hold
/// `number_of_resources` live buffer handles, `resource_prios` must be null or hold as many values,
/// and `result` must be valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_list_create(
    dev: *mut Device,
    number_of_resources: u32,
    resources: *mut *mut Bo,
    resource_prios: *mut u8,
    result: *mut *mut BoList,
) -> c_int {
    // SAFETY: the caller vouches for the arrays.
    let entries = match unsafe { entries(number_of_resources, resources, resource_prios) } {
        Ok(entries) => entries,
        Err(code) => return code,
    };
    // SAFETY: the caller passes a live handle.
    match call(unsafe { &*dev }, GSGPU_BO_LIST_OP_CREATE, 0, &entries) {
        Ok(handle) => {
            // SAFETY: the caller passes a valid pointer.
            unsafe { *result = Box::into_raw(Box::new(BoList { dev, handle })) };
            0
        }
        Err(code) => code,
    }
}

/// Destroys a list, which stays valid when the kernel refuses.
///
/// # Safety
///
/// `list` must be a live list handle, and is not one after a success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_list_destroy(list: *mut BoList) -> c_int {
    // SAFETY: the caller passes a live handle.
    let BoList { dev, handle } = *unsafe { &*list };
    // SAFETY: the device outlives the list.
    match call(unsafe { &*dev }, GSGPU_BO_LIST_OP_DESTROY, handle, &[]) {
        Ok(_) => {
            // SAFETY: the handle came from `Box::into_raw` and the caller gives it up.
            drop(unsafe { Box::from_raw(list) });
            0
        }
        Err(code) => code,
    }
}

/// Replaces the buffers of a list.
///
/// # Safety
///
/// `handle` must be a live list handle, `resources` must hold `number_of_resources` live buffer
/// handles, and `resource_prios` must be null or hold as many values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_list_update(
    handle: *mut BoList,
    number_of_resources: u32,
    resources: *mut *mut Bo,
    resource_prios: *mut u8,
) -> c_int {
    // SAFETY: the caller vouches for the arrays.
    let entries = match unsafe { entries(number_of_resources, resources, resource_prios) } {
        Ok(entries) => entries,
        Err(code) => return code,
    };
    // SAFETY: the caller passes a live handle.
    let BoList { dev, handle } = *unsafe { &*handle };
    // SAFETY: the device outlives the list.
    call(unsafe { &*dev }, GSGPU_BO_LIST_OP_UPDATE, handle, &entries)
        .err()
        .unwrap_or(0)
}
