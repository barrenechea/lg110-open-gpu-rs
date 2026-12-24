use std::collections::BTreeMap;
use std::ffi::{c_int, c_uint, c_void};
use std::mem::ManuallyDrop;
use std::num::Wrapping;
use std::os::fd::IntoRawFd as _;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_GEM_CREATE, DRM_IOCTL_GSGPU_GEM_METADATA, DRM_IOCTL_GSGPU_GEM_MMAP,
    DRM_IOCTL_GSGPU_GEM_OP, DRM_IOCTL_GSGPU_GEM_USERPTR, DRM_IOCTL_GSGPU_GEM_VA,
    DRM_IOCTL_GSGPU_GEM_WAIT_IDLE, GSGPU_GEM_DOMAIN_GTT, GSGPU_GEM_DOMAIN_VRAM,
    GSGPU_GEM_METADATA_OP_GET_METADATA, GSGPU_GEM_METADATA_OP_SET_METADATA,
    GSGPU_GEM_OP_GET_GEM_CREATE_INFO, GSGPU_GEM_USERPTR_ANONONLY, GSGPU_GEM_USERPTR_REGISTER,
    GSGPU_GEM_USERPTR_VALIDATE, GSGPU_VA_OP_CLEAR, GSGPU_VA_OP_MAP, GSGPU_VA_OP_REPLACE,
    GSGPU_VA_OP_UNMAP, GSGPU_VM_PAGE_EXECUTABLE, GSGPU_VM_PAGE_READABLE, GSGPU_VM_PAGE_WRITEABLE,
    GemCreate, GemCreateIn, GemMetadata, GemMetadataData, GemMmap, GemMmapIn, GemOp, GemUserptr,
    GemVa, GemWaitIdle, GemWaitIdleIn,
};

use crate::cs::absolute_timeout;
use crate::device::Device;
use crate::drm::{self, errno, lock, message};
use crate::types::{
    BoAllocRequest, BoImportResult, BoInfo, BoMetadata, BufferSizeAlignments,
    GSGPU_BO_HANDLE_TYPE_DMA_BUF_FD, GSGPU_BO_HANDLE_TYPE_GEM_FLINK_NAME, GSGPU_BO_HANDLE_TYPE_KMS,
};
use crate::va::align;

const BO_ALIGN_SIZE: u32 = 16 << 10;
const IOC_READ: u32 = 2 << 30;
// The C (`gsgpu_bo.c`) sends GEM_VA with drmCommandWriteRead, the uAPI header has write only.
const GEM_VA_READ_WRITE: u32 = DRM_IOCTL_GSGPU_GEM_VA | IOC_READ;

#[derive(Debug)]
pub struct Bo {
    dev: *const Device,
    alloc_size: u64,
    pub(crate) handle: u32,
    flink_name: AtomicU32,
    mapping: Mutex<Option<Mapping>>,
}

// SAFETY: the device is `Sync` and outlives the buffer, and `mapping` guards the mapped address.
unsafe impl Send for Bo {}
// SAFETY: as for `Send`.
unsafe impl Sync for Bo {}

#[derive(Debug)]
struct Mapping {
    address: *mut c_void,
    count: usize,
}

#[derive(Debug, Default)]
pub(crate) struct BoTable {
    handles: BTreeMap<u32, Weak<Bo>>,
    flink_names: BTreeMap<u32, Weak<Bo>>,
}

impl Bo {
    fn new(dev: *const Device, alloc_size: u64, handle: u32, flink_name: u32) -> Arc<Self> {
        Arc::new(Self {
            dev,
            alloc_size,
            handle,
            flink_name: AtomicU32::new(flink_name),
            mapping: Mutex::new(None),
        })
    }

    fn device(&self) -> &Device {
        // SAFETY: the C API requires the device to outlive its buffers.
        unsafe { &*self.dev }
    }

    /// Issues a gsgpu ioctl on the device of the buffer.
    ///
    /// # Safety
    ///
    /// As for `drm::ioctl`.
    unsafe fn command<T>(&self, request: u32, argument: &mut T) -> c_int {
        // SAFETY: the caller upholds the contract of `ioctl`.
        unsafe { drm::command(self.device().fd.0, request, argument) }
    }

    /// Names the buffer for other processes.
    fn flink(&self) -> Result<u32, c_int> {
        let device = self.device();
        let flink_fd = lock(&device.flink_fd);
        let Some(flink_fd) = &*flink_fd else {
            return drm::flink(&device.fd, self.handle);
        };
        let handle = drm::share_handle(&device.fd, self.handle, flink_fd)?;
        let name = drm::flink(flink_fd, handle)?;
        drm::close_handle(flink_fd, handle);
        Ok(name)
    }

    /// Drops one map of the buffer and unmaps it with the last one.
    fn unmap(&self) -> c_int {
        let mut mapping = lock(&self.mapping);
        let Some(Mapping { address, count }) = &mut *mapping else {
            return -libc::EINVAL;
        };
        *count -= 1;
        if *count > 0 {
            return 0;
        }
        // SAFETY: `address` is a live map of the whole buffer, and the caller has given up its use.
        let result = unsafe { libc::munmap(*address, map_length(self.alloc_size)) };
        let code = if result == 0 { 0 } else { -errno() };
        *mapping = None;
        code
    }
}

fn map_length(alloc_size: u64) -> usize {
    // INFALLIBLE: usize has 64 bits.
    usize::try_from(alloc_size).unwrap_or(usize::MAX)
}

/// Allocates a buffer.
///
/// # Safety
///
/// `dev` must be a live device handle that outlives the buffer, `alloc_buffer` valid for reads and
/// `buf_handle` for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_alloc(
    dev: *mut Device,
    alloc_buffer: *mut BoAllocRequest,
    buf_handle: *mut *mut Bo,
) -> c_int {
    // SAFETY: the caller passes a valid pointer.
    let request = unsafe { *alloc_buffer };
    let domains = u64::from(request.preferred_heap);
    if domains & (GSGPU_GEM_DOMAIN_GTT | GSGPU_GEM_DOMAIN_VRAM) == 0 {
        return -libc::EINVAL;
    }
    let mut create = GemCreate {
        r#in: GemCreateIn {
            bo_size: request.alloc_size,
            alignment: request.phys_alignment,
            domains,
            domain_flags: request.flags,
        },
    };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: GEM_CREATE takes a `GemCreate`, which holds no pointer.
    let code = unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_GEM_CREATE, &mut create) };
    if code != 0 {
        return code;
    }
    // SAFETY: both sides of the union are integers.
    let handle = unsafe { create.out.handle };
    let bo = Bo::new(dev, request.alloc_size, handle, 0);
    // SAFETY: the caller passes a valid pointer.
    unsafe { *buf_handle = Arc::into_raw(bo).cast_mut() };
    0
}

/// Stores the flags, the tiling and the opaque metadata of a buffer in the kernel.
///
/// # Safety
///
/// `bo` must be a live buffer handle and `info` valid for reads. When its size is at most 256, that
/// many bytes of opaque metadata must be set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_set_metadata(bo: *mut Bo, info: *mut BoMetadata) -> c_int {
    // SAFETY: the caller passes a live handle.
    let bo = unsafe { &*bo };
    let mut data = GemMetadataData {
        // SAFETY: the caller passes a valid pointer.
        flags: unsafe { (*info).flags },
        // SAFETY: as above.
        tiling_info: unsafe { (*info).tiling_info },
        // SAFETY: as above.
        data_size_bytes: unsafe { (*info).size_metadata },
        ..GemMetadataData::default()
    };
    // SAFETY: as above.
    let umd_metadata = unsafe { &raw const (*info).umd_metadata };
    // SAFETY: the caller sets that many bytes when they fit.
    if !unsafe { copy_metadata(umd_metadata, &mut data.data, data.data_size_bytes) } {
        return -libc::EINVAL;
    }
    let mut metadata = GemMetadata {
        handle: bo.handle,
        op: GSGPU_GEM_METADATA_OP_SET_METADATA,
        data,
    };
    // SAFETY: GEM_METADATA takes a `GemMetadata`, which holds no pointer.
    unsafe { bo.command(DRM_IOCTL_GSGPU_GEM_METADATA, &mut metadata) }
}

/// Copies the first bytes of opaque metadata, or reports that it has fewer.
///
/// # Safety
///
/// When `size` fits in the array, that many bytes of `from` must be set.
unsafe fn copy_metadata(from: *const [u32; 64], to: &mut [u32; 64], size: u32) -> bool {
    match usize::try_from(size) {
        Ok(size) if size <= size_of_val(to) => {
            // SAFETY: both arrays have at least `size` bytes, and the caller vouches for those of
            // `from`.
            unsafe {
                ptr::copy_nonoverlapping(from.cast::<u8>(), to.as_mut_ptr().cast(), size);
            }
            true
        }
        _ => false,
    }
}

/// Queries how a buffer was allocated, and its metadata.
///
/// # Safety
///
/// `bo` must be a live buffer handle and `info` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_query_info(bo: *mut Bo, info: *mut BoInfo) -> c_int {
    // SAFETY: the caller passes a live handle.
    let bo = unsafe { &*bo };
    if bo.handle == 0 {
        return -libc::EINVAL;
    }
    let mut metadata = GemMetadata {
        handle: bo.handle,
        op: GSGPU_GEM_METADATA_OP_GET_METADATA,
        ..GemMetadata::default()
    };
    // SAFETY: GEM_METADATA takes a `GemMetadata`, which holds no pointer.
    let code = unsafe { bo.command(DRM_IOCTL_GSGPU_GEM_METADATA, &mut metadata) };
    if code != 0 {
        return code;
    }
    let mut umd_metadata = [0; 64];
    let size_metadata = metadata.data.data_size_bytes;
    // SAFETY: the whole array is set.
    if !unsafe {
        copy_metadata(
            &raw const metadata.data.data,
            &mut umd_metadata,
            size_metadata,
        )
    } {
        return -libc::EINVAL;
    }
    let mut created = GemCreateIn::default();
    let mut gem_op = GemOp {
        handle: bo.handle,
        op: GSGPU_GEM_OP_GET_GEM_CREATE_INFO,
        value: drm::address(&raw mut created),
    };
    // SAFETY: GEM_OP takes a `GemOp`, whose pointer has room for the `GemCreateIn` the kernel
    // writes.
    let code = unsafe { bo.command(DRM_IOCTL_GSGPU_GEM_OP, &mut gem_op) };
    if code != 0 {
        return code;
    }
    // SAFETY: the caller passes a valid pointer.
    unsafe { ptr::write_bytes(info, 0, 1) };
    // SAFETY: the caller passes a valid pointer, and zero bytes are a valid `BoInfo`.
    let info = unsafe { &mut *info };
    info.alloc_size = created.bo_size;
    info.phys_alignment = created.alignment;
    info.preferred_heap = low_word(created.domains);
    info.alloc_flags = created.domain_flags;
    info.metadata.flags = metadata.data.flags;
    info.metadata.tiling_info = metadata.data.tiling_info;
    info.metadata.size_metadata = size_metadata;
    info.metadata.umd_metadata = umd_metadata;
    0
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the C struct has 32 bits for the 64-bit kernel value"
)]
fn low_word(value: u64) -> u32 {
    value as u32
}

/// Shares a buffer as a name, a GEM handle or a dma-buf.
///
/// # Safety
///
/// `bo` must be a live buffer handle and `shared_handle` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_export(
    bo: *mut Bo,
    r#type: c_uint,
    shared_handle: *mut u32,
) -> c_int {
    // SAFETY: the handle came from `Arc::into_raw`, and `ManuallyDrop` leaves its reference alone.
    let bo = &*ManuallyDrop::new(unsafe { Arc::from_raw(bo) });
    let shared = match r#type {
        GSGPU_BO_HANDLE_TYPE_GEM_FLINK_NAME => export_name(bo),
        GSGPU_BO_HANDLE_TYPE_KMS => {
            add_handle(bo);
            Ok(bo.handle)
        }
        GSGPU_BO_HANDLE_TYPE_DMA_BUF_FD => {
            add_handle(bo);
            drm::prime_handle_to_fd(&bo.device().fd, bo.handle)
                .map(|dma_buf| dma_buf.into_raw_fd().cast_unsigned())
        }
        _ => Err(-libc::EINVAL),
    };
    match shared {
        Ok(shared) => {
            // SAFETY: the caller passes a valid pointer.
            unsafe { *shared_handle = shared };
            0
        }
        Err(code) => code,
    }
}

fn add_handle(bo: &Arc<Bo>) {
    lock(&bo.device().bo_table)
        .handles
        .insert(bo.handle, Arc::downgrade(bo));
}

/// Returns the name of a buffer, which the first export makes.
fn export_name(bo: &Arc<Bo>) -> Result<u32, c_int> {
    let name = bo.flink_name.load(Ordering::Relaxed);
    if name != 0 {
        return Ok(name);
    }
    let name = bo.flink()?;
    bo.flink_name.store(name, Ordering::Relaxed);
    lock(&bo.device().bo_table)
        .flink_names
        .insert(name, Arc::downgrade(bo));
    Ok(name)
}

/// Opens a shared buffer, or takes a reference to the one that is open.
///
/// # Safety
///
/// `dev` must be a live device handle that outlives the buffer, and `output` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_import(
    dev: *mut Device,
    r#type: c_uint,
    shared_handle: u32,
    output: *mut BoImportResult,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let device = unsafe { &*dev };
    let imported = match r#type {
        GSGPU_BO_HANDLE_TYPE_GEM_FLINK_NAME => import_name(device, shared_handle),
        GSGPU_BO_HANDLE_TYPE_DMA_BUF_FD => import_dma_buf(device, shared_handle.cast_signed()),
        GSGPU_BO_HANDLE_TYPE_KMS => Err(-libc::EPERM),
        _ => Err(-libc::EINVAL),
    };
    match imported {
        Ok(bo) => {
            let alloc_size = bo.alloc_size;
            let buf_handle = Arc::into_raw(bo).cast_mut();
            // SAFETY: the caller passes a valid pointer.
            unsafe {
                *output = BoImportResult {
                    buf_handle,
                    alloc_size,
                }
            };
            0
        }
        Err(code) => code,
    }
}

fn import_name(device: &Device, name: u32) -> Result<Arc<Bo>, c_int> {
    let mut table = lock(&device.bo_table);
    if let Some(bo) = table.flink_names.get(&name).and_then(Weak::upgrade) {
        return Ok(bo);
    }
    let flink_fd = lock(&device.flink_fd);
    let open = drm::open_name(flink_fd.as_ref().unwrap_or(&device.fd), name)?;
    let handle = match &*flink_fd {
        Some(flink_fd) => drm::share_handle(flink_fd, open.handle, &device.fd)?,
        None => open.handle,
    };
    let bo = Bo::new(device, open.size, handle, name);
    table.flink_names.insert(name, Arc::downgrade(&bo));
    table.handles.insert(handle, Arc::downgrade(&bo));
    Ok(bo)
}

fn import_dma_buf(device: &Device, dma_buf: c_int) -> Result<Arc<Bo>, c_int> {
    let mut table = lock(&device.bo_table);
    let handle = drm::prime_fd_to_handle(&device.fd, dma_buf)?;
    // SAFETY: lseek accepts any integer and fails on one that is not a descriptor.
    let size = unsafe { libc::lseek(dma_buf, 0, libc::SEEK_END) };
    if size == -1 {
        drm::close_handle(&device.fd, handle);
        return Err(-errno());
    }
    // SAFETY: as above.
    unsafe { libc::lseek(dma_buf, 0, libc::SEEK_SET) };
    if let Some(bo) = table.handles.get(&handle).and_then(Weak::upgrade) {
        return Ok(bo);
    }
    let bo = Bo::new(device, size.cast_unsigned(), handle, 0);
    table.handles.insert(handle, Arc::downgrade(&bo));
    Ok(bo)
}

/// Drops one reference to a buffer and closes it with the last one.
///
/// # Safety
///
/// `buf_handle` must hold a reference to a live buffer, which the caller gives up. Nothing may use
/// the CPU map of the buffer once the last reference is gone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_free(buf_handle: *mut Bo) -> c_int {
    // SAFETY: the caller passes a live handle.
    let dev = unsafe { (*buf_handle).dev };
    // SAFETY: the C API requires the device to outlive its buffers.
    let device = unsafe { &*dev };
    let mut table = lock(&device.bo_table);
    // SAFETY: the handle came from `Arc::into_raw` and the caller gives up its reference.
    let Some(bo) = Arc::into_inner(unsafe { Arc::from_raw(buf_handle) }) else {
        return 0;
    };
    table.handles.remove(&bo.handle);
    let flink_name = bo.flink_name.load(Ordering::Relaxed);
    if flink_name != 0 {
        table.flink_names.remove(&flink_name);
    }
    if let Some(mapping) = &mut *lock(&bo.mapping) {
        mapping.count = 1;
    }
    bo.unmap();
    drm::close_handle(&device.fd, bo.handle);
    0
}

/// Maps a buffer for the CPU, or counts one more user of its map.
///
/// # Safety
///
/// `bo` must be a live buffer handle and `cpu` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_cpu_map(bo: *mut Bo, cpu: *mut *mut c_void) -> c_int {
    // SAFETY: the caller passes a live handle.
    match map(unsafe { &*bo }) {
        Ok(address) => {
            // SAFETY: the caller passes a valid pointer.
            unsafe { *cpu = address };
            0
        }
        Err(code) => code,
    }
}

fn map(bo: &Bo) -> Result<*mut c_void, c_int> {
    let mut mapping = lock(&bo.mapping);
    if let Some(Mapping { address, count }) = &mut *mapping {
        *count += 1;
        return Ok(*address);
    }
    let mut mmap = GemMmap {
        r#in: GemMmapIn {
            handle: bo.handle,
            pad: 0,
        },
    };
    // SAFETY: GEM_MMAP takes a `GemMmap`, which holds no user pointer.
    let code = unsafe { bo.command(DRM_IOCTL_GSGPU_GEM_MMAP, &mut mmap) };
    if code != 0 {
        return Err(code);
    }
    // SAFETY: both sides of the union are integers.
    let offset = unsafe { mmap.out.addr_ptr }.cast_signed();
    // SAFETY: the kernel picks a free address for the new map.
    let address = unsafe {
        libc::mmap(
            ptr::null_mut(),
            map_length(bo.alloc_size),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            bo.device().fd.0,
            offset,
        )
    };
    if address == libc::MAP_FAILED {
        return Err(-errno());
    }
    *mapping = Some(Mapping { address, count: 1 });
    Ok(address)
}

/// Gives up one user of the CPU map of a buffer.
///
/// # Safety
///
/// `bo` must be a live buffer handle, and nothing may use the map after the last unmap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_cpu_unmap(bo: *mut Bo) -> c_int {
    // SAFETY: the caller passes a live handle.
    unsafe { &*bo }.unmap()
}

/// Returns the best alignments of buffer sizes in local and remote memory.
///
/// # Safety
///
/// `dev` must be a live device handle and `info` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_query_buffer_size_alignment(
    dev: *mut Device,
    info: *mut BufferSizeAlignments,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let dev_info = unsafe { &(*dev).dev_info };
    // SAFETY: the caller passes a valid pointer.
    unsafe {
        *info = BufferSizeAlignments {
            size_local: u64::from(dev_info.pte_fragment_size),
            size_remote: u64::from(dev_info.gart_page_size),
        }
    };
    0
}

/// Waits until the GPU is done with a buffer, or the timeout ends.
///
/// # Safety
///
/// `bo` must be a live buffer handle and `busy` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_wait_for_idle(
    bo: *mut Bo,
    timeout_ns: u64,
    busy: *mut bool,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let bo = unsafe { &*bo };
    let mut wait = GemWaitIdle {
        r#in: GemWaitIdleIn {
            handle: bo.handle,
            flags: 0,
            timeout: absolute_timeout(timeout_ns),
        },
    };
    // SAFETY: GEM_WAIT_IDLE takes a `GemWaitIdle`, which holds no pointer.
    let code = unsafe { bo.command(DRM_IOCTL_GSGPU_GEM_WAIT_IDLE, &mut wait) };
    if code != 0 {
        message(format!("gsgpu: GEM_WAIT_IDLE failed with {code}\n"));
        return code;
    }
    // SAFETY: both sides of the union are integers.
    let status = unsafe { wait.out.status };
    // SAFETY: the caller passes a valid pointer.
    unsafe { *busy = status != 0 };
    0
}

/// Makes a buffer of memory the process owns.
///
/// # Safety
///
/// `dev` must be a live device handle that outlives the buffer, `cpu` must point to `size` bytes
/// that stay mapped as long as the buffer lives, and `buf_handle` must be valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_create_bo_from_user_mem(
    dev: *mut Device,
    cpu: *mut c_void,
    size: u64,
    buf_handle: *mut *mut Bo,
) -> c_int {
    let mut userptr = GemUserptr {
        addr: drm::address(cpu),
        size,
        flags: GSGPU_GEM_USERPTR_ANONONLY | GSGPU_GEM_USERPTR_REGISTER | GSGPU_GEM_USERPTR_VALIDATE,
        handle: 0,
    };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: GEM_USERPTR takes a `GemUserptr`, and the caller vouches for the memory behind it.
    let code = unsafe { drm::command(fd.0, DRM_IOCTL_GSGPU_GEM_USERPTR, &mut userptr) };
    if code != 0 {
        return code;
    }
    let bo = Bo::new(dev, size, userptr.handle, 0);
    // SAFETY: the caller passes a valid pointer.
    unsafe { *buf_handle = Arc::into_raw(bo).cast_mut() };
    0
}

/// Changes the GPU mapping of whole pages of a buffer, with every access allowed.
///
/// # Safety
///
/// `bo` must be a live buffer handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_va_op(
    bo: *mut Bo,
    offset: u64,
    size: u64,
    addr: u64,
    _flags: u64,
    ops: u32,
) -> c_int {
    // SAFETY: the caller passes a live handle.
    let dev = unsafe { (*bo).dev };
    let flags = GSGPU_VM_PAGE_READABLE | GSGPU_VM_PAGE_WRITEABLE | GSGPU_VM_PAGE_EXECUTABLE;
    let size = align(Wrapping(size), BO_ALIGN_SIZE).0;
    // SAFETY: the device outlives its buffer, and the caller passes a live one.
    unsafe { gsgpu_bo_va_op_raw(dev.cast_mut(), bo, offset, size, addr, flags.into(), ops) }
}

/// Changes the GPU mapping of a buffer, or of no buffer.
///
/// # Safety
///
/// `dev` must be a live device handle and `bo` null or a live buffer handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsgpu_bo_va_op_raw(
    dev: *mut Device,
    bo: *mut Bo,
    offset: u64,
    size: u64,
    addr: u64,
    flags: u64,
    ops: u32,
) -> c_int {
    if !matches!(
        ops,
        GSGPU_VA_OP_MAP | GSGPU_VA_OP_UNMAP | GSGPU_VA_OP_CLEAR | GSGPU_VA_OP_REPLACE
    ) {
        return -libc::EINVAL;
    }
    // INFALLIBLE: the mask leaves 32 bits.
    let flags = u32::try_from(flags & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    let mut va = GemVa {
        // SAFETY: the caller passes null or a live handle.
        handle: unsafe { bo.as_ref() }.map_or(0, |bo| bo.handle),
        pad: 0,
        operation: ops,
        flags,
        va_address: addr,
        offset_in_bo: offset,
        map_size: size,
    };
    // SAFETY: the caller passes a live handle.
    let fd = unsafe { &(*dev).fd };
    // SAFETY: GEM_VA takes a `GemVa`, which holds no pointer.
    unsafe { drm::command(fd.0, GEM_VA_READ_WRITE, &mut va) }
}
