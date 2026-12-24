use std::ffi::{c_int, c_uint};
use std::num::Wrapping;
use std::sync::Mutex;

use lg1xx_uapi::InfoDevice;

use crate::device::Device;
use crate::drm::lock;
use crate::types::{GSGPU_VA_RANGE_32_BIT, GSGPU_VA_RANGE_HIGH};

const INVALID_ADDRESS: Wrapping<u64> = Wrapping(u64::MAX);
const FOUR_GIB: Wrapping<u64> = Wrapping(1 << 32);

#[derive(Debug)]
struct Hole {
    offset: Wrapping<u64>,
    size: Wrapping<u64>,
}

impl Hole {
    fn end(&self) -> Wrapping<u64> {
        self.offset + self.size
    }
}

#[derive(Debug)]
pub(crate) struct VaManager {
    pub(crate) end: Wrapping<u64>,
    alignment: u32,
    holes: Mutex<Vec<Hole>>,
}

impl VaManager {
    fn new(start: Wrapping<u64>, end: Wrapping<u64>, alignment: u32) -> Self {
        Self {
            end,
            alignment,
            holes: Mutex::new(vec![Hole {
                offset: start,
                size: end - start,
            }]),
        }
    }

    /// Takes a range of an aligned size out of the lowest hole that fits.
    fn find(&self, size: Wrapping<u64>, alignment: u64, required: Wrapping<u64>) -> Wrapping<u64> {
        let alignment = alignment.max(u64::from(self.alignment));
        if required.0.checked_rem(alignment) != Some(0) {
            return INVALID_ADDRESS;
        }
        let mut holes = lock(&self.holes);
        for (index, hole) in holes.iter_mut().enumerate() {
            let address = if required.0 == 0 {
                let address = match hole.offset.0 % alignment {
                    0 => hole.offset,
                    excess => hole.offset + Wrapping(alignment - excess),
                };
                if address >= hole.end() {
                    continue;
                }
                address
            } else {
                if hole.offset > required || hole.end() < required + size {
                    continue;
                }
                required
            };
            let waste = address - hole.offset;
            let left = hole.size - waste;
            if left > size {
                let below = Hole {
                    offset: hole.offset,
                    size: waste,
                };
                hole.offset = address + size;
                hole.size = left - size;
                if waste.0 != 0 {
                    holes.insert(index, below);
                }
                return address;
            }
            if left == size {
                hole.size = waste;
                if waste.0 == 0 {
                    holes.remove(index);
                }
                return address;
            }
        }
        INVALID_ADDRESS
    }

    /// Gives a range back and joins it with the holes beside it.
    fn free(&self, address: Wrapping<u64>, size: Wrapping<u64>) {
        let mut holes = lock(&self.holes);
        let index = holes
            .iter()
            .rposition(|hole| hole.offset < address)
            .map_or(0, |below| below + 1);
        let mut range = Hole {
            offset: address,
            size,
        };
        let is_joined_above = holes
            .get(index)
            .is_some_and(|above| above.offset == range.end());
        if is_joined_above {
            range.size += holes.remove(index).size;
        }
        match index.checked_sub(1).and_then(|below| holes.get_mut(below)) {
            Some(below) if below.end() == address => below.size += range.size,
            _ => holes.insert(index, range),
        }
    }
}

#[derive(Debug)]
pub(crate) struct VaManagers {
    low: VaManager,
    pub(crate) low_32: VaManager,
    high: VaManager,
    pub(crate) high_32: VaManager,
}

impl VaManagers {
    pub(crate) fn new(info: &InfoDevice) -> Self {
        let manager = |start, end| VaManager::new(start, end, info.virtual_address_alignment);
        let end_of_4_gib = |start: Wrapping<u64>| (start & !(FOUR_GIB - Wrapping(1))) + FOUR_GIB;

        let low_end = Wrapping(info.virtual_address_max);
        let low_32_end = low_end.min(FOUR_GIB);
        let high_start = Wrapping(info.high_va_offset);
        let high_end = Wrapping(info.high_va_max);
        let high_32_end = high_end.min(end_of_4_gib(high_start));
        Self {
            low: manager(low_32_end, low_end.max(FOUR_GIB)),
            low_32: manager(Wrapping(info.virtual_address_offset), low_32_end),
            high: manager(high_32_end, high_end.max(end_of_4_gib(high_32_end))),
            high_32: manager(high_start, high_32_end),
        }
    }
}

#[derive(Debug)]
pub struct Va {
    address: Wrapping<u64>,
    size: Wrapping<u64>,
    manager: *const VaManager,
}

/// Rounds a size up with the mask of the C `ALIGN`.
pub(crate) fn align(size: Wrapping<u64>, alignment: u32) -> Wrapping<u64> {
    let mask = Wrapping(u64::from(alignment.wrapping_sub(1)));
    (size + mask) & !mask
}

/// Allocates a range of GPU addresses.
///
/// # Safety
///
/// `dev` must be a live device handle that outlives the range, `va_base_allocated` and
/// `va_range_handle` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_va_range_alloc(
    dev: *mut Device,
    _va_range_type: c_uint,
    size: u64,
    va_base_alignment: u64,
    va_base_required: u64,
    va_base_allocated: *mut u64,
    va_range_handle: *mut *mut Va,
    flags: u64,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let managers = unsafe { &(*dev).va_managers };
    let is_high = flags & GSGPU_VA_RANGE_HIGH != 0 && managers.high_32.end.0 != 0;
    let (whole, first_4_gib) = if is_high {
        (&managers.high, &managers.high_32)
    } else {
        (&managers.low, &managers.low_32)
    };
    let is_32_bit = flags & GSGPU_VA_RANGE_32_BIT != 0;
    let mut manager = if is_32_bit { first_4_gib } else { whole };
    let size = align(Wrapping(size), manager.alignment);
    let required = Wrapping(va_base_required);
    let mut address = manager.find(size, va_base_alignment, required);
    if address == INVALID_ADDRESS && !is_32_bit {
        manager = first_4_gib;
        address = manager.find(size, va_base_alignment, required);
    }
    // SAFETY: the caller passes a valid pointer.
    unsafe { *va_base_allocated = address.0 };
    if address == INVALID_ADDRESS {
        return -libc::EINVAL;
    }
    let range = Box::new(Va {
        address,
        size,
        manager,
    });
    // SAFETY: the caller passes a valid pointer.
    unsafe { *va_range_handle = Box::into_raw(range) };
    0
}

/// Gives a range of GPU addresses back, but keeps one at address 0.
///
/// # Safety
///
/// `va_range_handle` must be null or a live range handle, and is not one after the call unless its
/// address is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_va_range_free(va_range_handle: *mut Va) -> c_int {
    // SAFETY: the caller passes null or a live handle.
    if unsafe { va_range_handle.as_ref() }.is_none_or(|range| range.address.0 == 0) {
        return 0;
    }
    // SAFETY: the handle came from `Box::into_raw` and the caller gives it up.
    let range = unsafe { Box::from_raw(va_range_handle) };
    // SAFETY: the device, which holds the manager, outlives the range.
    unsafe { &*range.manager }.free(range.address, range.size);
    0
}

#[cfg(test)]
mod tests {
    use std::ptr;
    use std::sync::Arc;

    use super::*;
    use crate::device::gsgpu_device_deinitialize;

    #[test]
    fn no_alignment_finds_nothing() {
        let manager = VaManager::new(FOUR_GIB, FOUR_GIB + FOUR_GIB, 0);

        assert_eq!(manager.find(FOUR_GIB, 0, Wrapping(0)), INVALID_ADDRESS);
        assert_eq!(manager.find(FOUR_GIB, 1, Wrapping(0)), FOUR_GIB);
    }

    #[test]
    fn handles_reach_the_managers_until_the_device_closes() {
        let device = Device::without_file(&InfoDevice {
            virtual_address_offset: 0x1000,
            virtual_address_max: 1 << 40,
            virtual_address_alignment: 0x1000,
            ..InfoDevice::default()
        });
        let device = Arc::into_raw(Arc::new(device)).cast_mut();
        let allocate = |flags| {
            let (mut address, mut range) = (0, ptr::null_mut());
            // SAFETY: the device is live and the pointers are valid for writes.
            let code = unsafe {
                gsgpu_va_range_alloc(device, 0, 1, 0, 0, &raw mut address, &raw mut range, flags)
            };
            assert_eq!(code, 0);
            (address, range)
        };
        let ranges = [(0, FOUR_GIB.0), (GSGPU_VA_RANGE_32_BIT, 0x1000)].map(|(flags, start)| {
            let (address, range) = allocate(flags);
            assert_eq!(address, start);
            (flags, address, range)
        });

        for (flags, address, range) in ranges {
            // SAFETY: the range is live.
            assert_eq!(unsafe { gsgpu_va_range_free(range) }, 0);
            let (again, range) = allocate(flags);
            assert_eq!(again, address);
            // SAFETY: the range is live.
            assert_eq!(unsafe { gsgpu_va_range_free(range) }, 0);
        }
        // SAFETY: the handle holds the only reference.
        assert_eq!(unsafe { gsgpu_device_deinitialize(device) }, 0);
    }
}
