//! The device object.
//!
//! This module ports the C `struct lg1xx_winsys` device layer
//! (`lg1xx_winsys.c:197`), the winsys object that owns the dup'd file
//! descriptor, the GPU and device info read once at creation and the VA
//! manager. It ports `lg1xx_winsys_create` (`:395`), `lg1xx_winsys_fd`
//! (`:459`), `lg1xx_winsys_get_fd` (`:490`), `lg1xx_winsys_get_device_info`
//! (`:496`), `lg1xx_query_dev_info` (`:286`), `lg1xx_winsys_destroy` (`:465`),
//! `lg1xx_winsys_reserve_vmid` (`:503`), `lg1xx_winsys_unreserve_vmid` (`:521`),
//! `lg1xx_winsys_va_alloc` (`:1731`), `lg1xx_winsys_va_reserve` (`:1743`),
//! `lg1xx_winsys_last_submit_fence` (`:1366`), the VA manager seeding block
//! (`:416`) and the shared-manager registry `struct lg1xx_va_share` (`:182`) with
//! `lg1xx_va_share_acquire` (`:219`) and `lg1xx_va_share_release` (`:261`). It
//! also ports the sync-object device bridge `lg1xx_winsys_export_signalled_sync_file`
//! (`:1494`), `lg1xx_syncobj_create` (`:1559`), `lg1xx_syncobj_destroy` (`:1578`),
//! `lg1xx_syncobj_import_sync_file` (`:1590`) and `lg1xx_syncobj_export_sync_file`
//! (`:1611`).
//!
//! Unit 15b lands the device object and the device info query. Unit 15g lands
//! the VA manager seeding and the shared-manager registry. Unit 15h lands the
//! device VA and VMID accessors. Unit 15n lands the `last_submit_*` fields and
//! `lg1xx_winsys_last_submit_fence`. Unit 15o lands the sync-object device bridge.
//! The `printf` and `fprintf` diagnostics print through the log sink (unit 16f,
//! `RUST_PORT.md` 6.5).

use core::ffi::c_void;
use core::mem;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use lg1xx_uapi::{
    DRM_IOCTL_GSGPU_INFO, DRM_IOCTL_GSGPU_VM, DRM_IOCTL_SYNCOBJ_CREATE, DRM_IOCTL_SYNCOBJ_DESTROY,
    DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE, DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD, DRM_SYNCOBJ_CREATE_SIGNALED,
    DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE,
    DRM_SYNCOBJ_HANDLE_TO_FD_FLAGS_EXPORT_SYNC_FILE, GSGPU_HW_IP_GFX, GSGPU_INFO_ACCEL_WORKING,
    GSGPU_INFO_DEV_INFO, GSGPU_INFO_HW_IP_INFO, GSGPU_INFO_VRAM_GTT, GSGPU_VM_OP_RESERVE_VMID,
    GSGPU_VM_OP_UNRESERVE_VMID, Info, InfoDevice, InfoHwIp, InfoQueryHwIp, InfoRequest,
    InfoVramGtt, SyncobjCreate, SyncobjDestroy, SyncobjHandle, Vm,
};
use rustix::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use rustix::io::{Errno, fcntl_dupfd_cloexec};

use crate::fence::Fence;
use crate::ioctl::lg1xx_ioctl;
use crate::vamgr::VaManager;

/// The high-segment VA base fallback (`lg1xx_winsys.c:38`), used only when the
/// kernel reports `high_va_offset == 0`. The real base comes from `DEV_INFO`.
const LG1XX_VA_BASE: u64 = 0x1_0000_0000;

/// Mirror of the C `struct lg1xx_device_info` (`lg1xx_winsys.h:50`): the GPU
/// and device info read once at winsys creation. The field order and types
/// follow the C, the `uint32_t` fields as `u32`, the `uint64_t` fields as
/// `u64` and the two `bool` flags as `bool`.
#[repr(C)]
#[derive(Debug, Default)]
pub struct DeviceInfo {
    /// From `LOONGGPU_INFO_DEV_INFO`.
    pub device_id: u32,
    pub family: u32,
    pub num_shader_engines: u32,
    pub num_shader_arrays_per_engine: u32,
    /// kHz.
    pub gpu_counter_freq: u32,
    pub cu_active_number: u32,
    pub enabled_rb_pipes_mask: u32,
    pub num_rb_pipes: u32,
    pub num_hw_gfx_contexts: u32,
    pub virtual_address_offset: u64,
    pub virtual_address_max: u64,
    /// High-segment VA base (the `0x1_` region).
    pub high_va_offset: u64,
    /// High-segment VA ceiling.
    pub high_va_max: u64,
    pub virtual_address_alignment: u32,
    pub gart_page_size: u32,
    pub wave_front_size: u32,
    pub num_shader_visible_vgprs: u32,
    pub num_cu_per_sh: u32,
    pub num_tcc_blocks: u32,
    /// From `LOONGGPU_INFO_HW_IP_INFO` (the gfx ring).
    pub gfx_ib_start_alignment: u32,
    pub gfx_ib_size_alignment: u32,
    pub gfx_available_rings: u32,
    /// From `LOONGGPU_INFO_VRAM_GTT`.
    pub vram_size: u64,
    pub vram_cpu_accessible_size: u64,
    pub gtt_size: u64,
    pub accel_working: bool,
    pub dev_info_valid: bool,
}

/// Reads an env knob per call through the [`lg1xx_knobs`] table, the durable
/// single-owner form: the env read and the parse rule both come from the table
/// row the name indexes, not a hardcoded call. The C `getenv` inside the create
/// (`lg1xx_winsys.c:433`), unmap (`:798`) and import (`:951`) paths apply the
/// winsys rule (`:434`, `:799`, `:952`), on when the value is set, non-empty and
/// not exactly "0", which the table lists as `TruthyWhole` for these three knobs,
/// distinct from the driver's `lg1xx_env_truthy` (`lg1xx_state_map.c:47`) which
/// tests the first character instead. A name the table does not list reads None
/// and so off, and a rule that yields a non-`Bool` value also reads off, the
/// match below taking only `KnobValue::Bool`. The pin test keeps the winsys reads
/// a subset of the table.
pub(crate) fn env_knob_on(name: &str) -> bool {
    lg1xx_knobs::read(name)
        .is_some_and(|value| matches!(value, lg1xx_knobs::KnobValue::Bool(on) if on))
}

/// Lock a mutex, recovering from poison. The C has no poison concept, so the
/// registry lock always works, and recovering matches that.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Linux v6.6 `drm_prime.c` caches handles per DRM file. Serialize import
/// and final close so a cached handle stays live through registration.
#[derive(Debug, Default)]
pub(crate) struct HandleTable {
    owners: Mutex<BTreeMap<u32, usize>>,
}

impl HandleTable {
    fn add(owners: &mut BTreeMap<u32, usize>, handle: u32) {
        if handle != 0 {
            // INFALLIBLE: each owner needs a separate live BO allocation.
            *owners.entry(handle).or_default() += 1;
        }
    }

    pub(crate) fn register(&self, handle: u32) {
        Self::add(&mut lock(&self.owners), handle);
    }

    pub(crate) fn import(
        &self,
        ioctl: impl FnOnce() -> std::io::Result<u32>,
    ) -> std::io::Result<u32> {
        let mut owners = lock(&self.owners);
        let handle = ioctl()?;
        Self::add(&mut owners, handle);
        Ok(handle)
    }

    pub(crate) fn release(&self, handle: u32, close: impl FnOnce()) {
        let mut owners = lock(&self.owners);
        let Some(count) = owners.get_mut(&handle) else {
            return;
        };
        if *count > 1 {
            *count -= 1;
        } else {
            owners.remove(&handle);
            close();
        }
    }
}

/// The VA manager handle (`lg1xx_winsys.c:201`, `:204`). The C keeps `vamgr`
/// as a pointer that is always set, either to a private manager the winsys owns
/// or to the registry manager it aliases in shared mode, and `va_share`
/// (`:204`) is non-NULL only in shared mode. The enum is that pair: the device
/// owns the private manager, or holds the shared registry entry whose manager
/// it aliases.
#[derive(Debug)]
enum Vamgr {
    /// Private mode: the device owns the manager (`lg1xx_winsys.c:445`).
    Private(Mutex<VaManager>),
    /// Shared mode: the registry entry owns the manager and the device aliases
    /// it (`lg1xx_winsys.c:443`). The entry refcount tracks the aliasing
    /// devices and the last release destroys the manager.
    Shared(Arc<VaShareEntry>),
}

/// Mirror of the C `struct lg1xx_va_share` (`lg1xx_winsys.c:182`): a registry
/// entry holding a shared VA manager, keyed by the caller fd and the fstat
/// identity, refcounted so the last release destroys it. The residual risk the
/// C states rather than hides (`:177` to `:180`) is that closing the fd while a
/// device from it is alive and reusing the number for the same node makes the new
/// device wrongly share. The parallel tests inherit it through null devices.
#[derive(Debug)]
struct VaShareEntry {
    /// The caller-visible fd that created the entry (`lg1xx_winsys.c:188`).
    fd: RawFd,
    /// The fstat `st_dev` (`lg1xx_winsys.c:185`).
    dev: u64,
    /// The fstat `st_ino` (`lg1xx_winsys.c:186`).
    ino: u64,
    /// The fstat `st_rdev` (`lg1xx_winsys.c:187`).
    rdev: u64,
    /// The number of devices aliasing this entry's manager (`lg1xx_winsys.c:189`).
    /// An atomic so the refcount can be decremented through the shared `Arc`,
    /// mirroring the C `--e->refcount` under its lock (`:270`). Every access
    /// happens under the registry lock, so `Relaxed` ordering is enough.
    refcount: AtomicU32,
    /// The shared manager, owned by the entry (`lg1xx_winsys.c:184`). Behind a
    /// lock so a BO can mutate it through the shared `Arc<Device>`. The C
    /// mutates it unlocked.
    vamgr: Mutex<VaManager>,
}

/// The process-static registry (`lg1xx_winsys.c:194`), guarded by the lock
/// (`:195`), since winsys creation and destruction can race between threads.
static VA_SHARES: Mutex<Vec<Arc<VaShareEntry>>> = Mutex::new(Vec::new());

/// The device object: owns the dup'd file descriptor, the device info and the
/// VA manager.
///
/// Mirror of the C `struct lg1xx_winsys` (`lg1xx_winsys.c:197`) reduced to the
/// fields this slice ports. The `vamgr` field (`:201`) is the `Vamgr` handle and
/// the C `va_share` field (`:204`) is the `Shared` variant's registry entry.
#[derive(Debug)]
pub struct Device {
    /// The dup'd descriptor, owned so the screen lifetime is independent of the
    /// loader (`lg1xx_winsys.c:403`).
    pub(crate) fd: Arc<OwnedFd>,
    pub(crate) handles: Arc<HandleTable>,
    pub(crate) info: DeviceInfo,
    /// The VA manager (`lg1xx_winsys.c:201`). Private mode owns a manager,
    /// shared mode aliases the registry entry's manager.
    vamgr: Vamgr,
    /// The last successful submit sequence, the C `last_submit_seq`
    /// (`lg1xx_winsys.c:212`). Zero until the first submit records one. The C
    /// comment (`:206` to `:211`) states the single-process winsys records it as
    /// a plain field with no lock. The device sits behind an `Arc`, so the port
    /// carries it as an atomic with `Relaxed` ordering, the lock-free faithful
    /// translation and the `VaShareEntry::refcount` precedent (`:145`). The
    /// submit core writes it on a successful CS (`:1987`) and
    /// `last_submit_fence` reads it lock-free (`:1378`).
    pub(crate) last_submit_seq: AtomicU64,
    /// The context id of the last successful submit, the C `last_submit_ctx_id`
    /// (`lg1xx_winsys.c:213`), written at `:1988` and read at `:1379`.
    pub(crate) last_submit_ctx_id: AtomicU32,
    /// The ip type of the last successful submit, the C `last_submit_ip_type`
    /// (`lg1xx_winsys.c:214`), written at `:1989` and read at `:1380`.
    pub(crate) last_submit_ip_type: AtomicU32,
}

#[cfg(target_os = "linux")]
// SAFETY: This matches the libc declaration in fcntl.h.
unsafe extern "C" {
    pub(crate) fn fcntl(fd: RawFd, command: i32, ...) -> i32;
}

impl Device {
    /// Mirror of the C `lg1xx_winsys_create` (`lg1xx_winsys.c:395`): own a
    /// private fd, read the device info once and seed the VA manager.
    ///
    /// The C dup's the caller fd with `fcntl(fd, F_DUPFD_CLOEXEC, 0)` so the
    /// screen lifetime is independent of the loader. The port dup's it with
    /// `fcntl_dupfd_cloexec`, the same call. The C then queries the device info
    /// and seeds the VA manager from it (`seed_vamgr`).
    ///
    /// The C returns `NULL` when the dup fails. The port returns the `io::Error`
    /// from the dup. The device info query never fails the create, it applies
    /// fallbacks when the kernel does not answer, so the query result is not
    /// propagated. The seed returns `Err` when the manager init fails, matching
    /// the C NULL return from the `!ws->vamgr` arm (`:448`).
    ///
    /// # Errors
    ///
    /// Returns `Err` if the dup or VA manager seed fails, or if Linux cannot
    /// determine which live DRM file owns the GEM handles on `x86_64` or `loongarch64`.
    pub fn new(fd: impl AsFd) -> std::io::Result<Device> {
        let fd = fd.as_fd();
        Self::from_duplicate(fd.as_raw_fd(), fcntl_dupfd_cloexec(fd, 0)?)
    }

    /// Create a device from a raw descriptor supplied by C.
    ///
    /// # Safety
    ///
    /// Invalid numbers are allowed. The caller must authorize device access
    /// to whichever file `fd` names at the time of duplication.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::new`] on Linux and
    /// [`std::io::ErrorKind::Unsupported`] elsewhere.
    pub unsafe fn duplicate_raw(fd: RawFd) -> std::io::Result<Device> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::FromRawFd;

            // SAFETY: F_DUPFD_CLOEXEC takes an integer minimum. The caller
            // authorizes access and fcntl rejects invalid descriptors.
            let dup = unsafe { fcntl(fd, lg1xx_uapi::F_DUPFD_CLOEXEC, 0) };
            if dup < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: F_DUPFD_CLOEXEC returned a fresh descriptor we own.
            let owned = unsafe { OwnedFd::from_raw_fd(dup) };
            Self::from_duplicate(fd, owned)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = fd;
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    fn from_duplicate(caller: RawFd, owned: OwnedFd) -> std::io::Result<Device> {
        let owned = Arc::new(owned);
        #[cfg(all(
            target_os = "linux",
            target_pointer_width = "64",
            any(target_arch = "x86_64", target_arch = "loongarch64")
        ))]
        let handles = crate::drm_file::handles(&owned)?;
        #[cfg(not(all(
            target_os = "linux",
            target_pointer_width = "64",
            any(target_arch = "x86_64", target_arch = "loongarch64")
        )))]
        let handles = Arc::default();
        let mut info = DeviceInfo::default();
        query_dev_info(&owned, &mut info);
        let vamgr = seed_vamgr(caller, &owned, &info)?;
        Ok(Device {
            fd: owned,
            handles,
            info,
            vamgr,
            last_submit_seq: AtomicU64::new(0),
            last_submit_ctx_id: AtomicU32::new(0),
            last_submit_ip_type: AtomicU32::new(0),
        })
    }

    /// Mirror of the C `lg1xx_winsys_fd` (`lg1xx_winsys.c:459`) and
    /// `lg1xx_winsys_get_fd` (`:490`), which both return the raw fd. The C has
    /// two that differ only in the `NULL` guard of `lg1xx_winsys_fd`, and a Rust
    /// `&self` cannot be `NULL`, so one method covers both.
    #[must_use]
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Mirror of the C `lg1xx_winsys_get_device_info` (`lg1xx_winsys.c:496`).
    #[must_use]
    pub fn device_info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Mirror of the C `lg1xx_winsys_last_submit_fence` (`lg1xx_winsys.c:1366`):
    /// build a fence over the last successful submit the device recorded. The C
    /// reads the three plain fields lock-free (`:1378` to `:1380`), returns NULL
    /// when `seq == 0` (`:1382`), then heap-allocates a fence and sets `ws`,
    /// `ctx_id`, `ip_type`, `seq` and `refcnt = 1` (`:1389` to `:1393`). The port
    /// reads the three atomics with `Relaxed` ordering, the C comment (`:1376` to
    /// `:1377`) states the lock-free read is safe because the seq only increases
    /// and a slightly older group is a self-consistent completed submit, returns
    /// `None` when `seq == 0`, and builds the fence through `Fence::from_recorded`,
    /// the `Arc` strong count carrying the C `refcnt`. The C `!ws` guard is
    /// carried by the receiver, and the `!f` calloc guard (`:1386`) is the Arc
    /// allocation, which the global allocator aborts on rather than returning a
    /// null.
    ///
    /// The receiver is the shared `Arc` so the fence can own the device, the C
    /// `f->ws = ws` shared pointer (`:1389`), the same `Arc<Device>` the
    /// `Fence::create` clones from the context (`lg1xx_winsys.c:1353`).
    #[must_use]
    pub fn last_submit_fence(self: &Arc<Self>) -> Option<Arc<Fence>> {
        let seq = self.last_submit_seq.load(Ordering::Relaxed);
        let ctx_id = self.last_submit_ctx_id.load(Ordering::Relaxed);
        let ip_type = self.last_submit_ip_type.load(Ordering::Relaxed);
        if seq == 0 {
            return None;
        }
        Some(Fence::from_recorded(Arc::clone(self), ctx_id, ip_type, seq))
    }

    /// Run `f` against the VA manager, the C `ws->vamgr` access
    /// (`lg1xx_winsys.c:201`). The manager sits behind a lock so the `Bo` can
    /// mutate it through the shared `Arc<Device>`. The C mutates it unlocked.
    /// The private and shared arms both hand `f` the manager the C would reach
    /// through `ws->vamgr`.
    pub(crate) fn with_vamgr<R>(&self, f: impl FnOnce(&mut VaManager) -> R) -> R {
        match &self.vamgr {
            Vamgr::Private(mgr) => f(&mut lock(mgr)),
            Vamgr::Shared(entry) => f(&mut lock(&entry.vamgr)),
        }
    }

    /// Mirror of the C `lg1xx_winsys_va_alloc` (`lg1xx_winsys.c:1731`): allocate
    /// a GPU VA range from the device's VA manager, preferring the high window
    /// because the CP cannot fetch the IB from the low segment. The C guards
    /// `!ws || !ws->vamgr` and returns 0 (`:1736` to `:1737`). `&self` is never
    /// `NULL` and `Device::new` returns `Err` when the seed fails, so a device
    /// always has a `Vamgr` and the guard collapses. The manager answers the
    /// alloc and returns 0 when the window is exhausted, matching the C.
    #[must_use]
    pub fn va_alloc(&self, size: u64) -> u64 {
        self.with_vamgr(|m| m.alloc(size))
    }

    /// Mirror of the C `lg1xx_winsys_va_reserve` (`lg1xx_winsys.c:1743`): reserve
    /// a fixed GPU VA range, the ring BO and the `0x1050xxxx` family. The C
    /// guards `!ws || !ws->vamgr` and returns 0 (`:1745` to `:1746`). The guard
    /// collapses as in `va_alloc`. The manager reserves the range and returns 0
    /// when it does not fit, matching the C.
    #[must_use]
    pub fn va_reserve(&self, va: u64, size: u64) -> u64 {
        self.with_vamgr(|m| m.reserve(va, size))
    }

    /// Mirror of the C `lg1xx_winsys_reserve_vmid` (`lg1xx_winsys.c:503`): reserve
    /// a VMID through the VM ioctl. The C builds the `drm_loonggpu_vm` union with
    /// `RESERVE_VMID` and zero flags (`:505` to `:509`), fires the ioctl (`:511`),
    /// prints a diagnostic and returns the ioctl return (`:513` to `:517`). The
    /// port returns a `Result`, `Ok` on the kernel's zero return and `Err` with
    /// the errno on failure, matching the caller's non-zero check
    /// (`lg1xx_context.c:7381`), and mirrors the diagnostic: the failure branch
    /// prints the `strerror` reason on stderr and the success branch prints the
    /// success line on stdout, matching the C `if`/`else`.
    ///
    /// # Errors
    ///
    /// Returns `Err` with the errno when the VM ioctl fails, matching the C
    /// non-zero return.
    pub fn reserve_vmid(&self) -> std::io::Result<()> {
        // SAFETY: Vm is a union of zeroable integer fields, VmIn and VmOut are
        // all integers, so the zeroed value is valid, matching the C `= {0}` at
        // lg1xx_winsys.c:505.
        let mut vm = unsafe { mem::zeroed::<Vm>() };
        vm.r#in.op = GSGPU_VM_OP_RESERVE_VMID;
        vm.r#in.flags = 0;
        // SAFETY: the request matches the gsgpu VM ioctl numbering and the
        // argument pointer is a live Vm the kernel reads, matching the
        // lg1xx_ioctl contract.
        match unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_GSGPU_VM,
                core::ptr::from_mut(&mut vm).cast::<c_void>(),
            )
        } {
            Ok(_) => {
                lg1xx_log::stdout(format_args!(
                    "[lg1xx] VM RESERVE_VMID 成功（vmid 内部分配，值见 dmesg fault/debugfs）\n"
                ));
                Ok(())
            }
            Err(errno) => {
                lg1xx_log::stderr(format_args!(
                    "lg1xx: VM(RESERVE_VMID) failed: {}\n",
                    crate::ioctl::strerror(errno)
                ));
                Err(errno.into())
            }
        }
    }

    /// Mirror of the C `lg1xx_winsys_unreserve_vmid` (`lg1xx_winsys.c:521`):
    /// return a reserved VMID through the VM ioctl, the §55 leak fix that does
    /// not depend on fd-close timing (`:528`). The C builds the union with
    /// `UNRESERVE_VMID` and zero flags (`:523` to `:526`), fires the ioctl
    /// (`:531`) and prints a diagnostic, returning void (`:532` to `:534`). The
    /// port returns void and mirrors the diagnostic: the failure branch prints
    /// the `strerror` reason on stderr and the success branch prints the success
    /// line on stdout, matching the C `if`/`else`.
    pub fn unreserve_vmid(&self) {
        // SAFETY: Vm is a union of zeroable integer fields, so the zeroed value
        // is valid, matching the C `= {0}` at lg1xx_winsys.c:523.
        let mut vm = unsafe { mem::zeroed::<Vm>() };
        vm.r#in.op = GSGPU_VM_OP_UNRESERVE_VMID;
        vm.r#in.flags = 0;
        // SAFETY: the request matches the gsgpu VM ioctl numbering and the
        // argument pointer is a live Vm the kernel reads, matching the
        // lg1xx_ioctl contract.
        match unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_GSGPU_VM,
                core::ptr::from_mut(&mut vm).cast::<c_void>(),
            )
        } {
            Ok(_) => {
                lg1xx_log::stdout(format_args!("[lg1xx] VM UNRESERVE_VMID 成功\n"));
            }
            Err(errno) => {
                lg1xx_log::stderr(format_args!(
                    "lg1xx: VM(UNRESERVE_VMID) failed: {}\n",
                    crate::ioctl::strerror(errno)
                ));
            }
        }
    }

    /// Mirror of the C `lg1xx_winsys_export_signalled_sync_file`
    /// (`lg1xx_winsys.c:1494`): mint a signalled syncobj, export it as a true
    /// `sync_file` fd and destroy the syncobj. The C guards `!ws` at `:1498`, the
    /// reference carries it. The C mints with `DRM_SYNCOBJ_CREATE_SIGNALED`
    /// (`:1501`), returns -1 on a negative handle (`:1502` to `:1503`), exports
    /// the fd casting the handle to `uint32_t` (`:1505`), destroys the handle
    /// (`:1506`) and returns the fd (`:1508`), which is -1 when the export
    /// failed, the C does not gate the export result. The port mirrors each
    /// step. The C function carries no `fprintf` of its own. The failure
    /// diagnostics land in the callees `syncobj_create` and
    /// `syncobj_export_sync_file`.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_sign_loss,
        reason = "the C casts the non-negative handle to uint32_t at lg1xx_winsys.c:1505 and :1506, the as casts mirror them"
    )]
    pub fn export_signalled_sync_file(&self) -> i32 {
        let handle = self.syncobj_create(DRM_SYNCOBJ_CREATE_SIGNALED);
        if handle < 0 {
            return -1;
        }
        let fd = self.syncobj_export_sync_file(handle as u32);
        self.syncobj_destroy(handle as u32);
        fd
    }

    /// Mirror of the C `lg1xx_syncobj_create` (`lg1xx_winsys.c:1559`): create a
    /// `drm_syncobj` through the DRM core. The C guards `!ws` at `:1564`, the
    /// reference carries it. The C zeroes the arg (`:1561`), sets `flags`
    /// (`:1567`) and fires the ioctl (`:1568`), returning -1 on failure (`:1569`
    /// to `:1572`) and `(int)arg.handle` on success (`:1574`). The port mirrors
    /// each step and prints the C `fprintf` diagnostic (`:1570`) on the failure
    /// branch through the log sink.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        reason = "the C casts the u32 handle to int at lg1xx_winsys.c:1574, the as cast mirrors it"
    )]
    pub fn syncobj_create(&self, flags: u32) -> i32 {
        // The C zeroes the arg at :1561 and sets flags at :1567, so handle
        // stays 0.
        let mut arg = SyncobjCreate { handle: 0, flags };
        // SAFETY: the request matches the DRM core SYNCOBJ_CREATE numbering and
        // the argument pointer is a live SyncobjCreate the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_SYNCOBJ_CREATE,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: SYNCOBJ_CREATE failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return -1;
        }
        arg.handle as i32
    }

    /// Mirror of the C `lg1xx_syncobj_destroy` (`lg1xx_winsys.c:1578`): destroy
    /// a `drm_syncobj` through the DRM core. The C guards `!ws || !handle` at
    /// `:1582`, the reference carries the `!ws` and the `!handle` zero check is
    /// the guard here. The C zeroes the arg (`:1580`), sets `handle` (`:1585`)
    /// and fires the ioctl (`:1586`), a void function that drops the result. The
    /// port mirrors each step and drops the result.
    pub fn syncobj_destroy(&self, handle: u32) {
        if handle == 0 {
            return;
        }
        // The C zeroes the arg at :1580 and sets handle at :1585, so pad stays 0.
        let mut arg = SyncobjDestroy { handle, pad: 0 };
        // SAFETY: the request matches the DRM core SYNCOBJ_DESTROY numbering and
        // the argument pointer is a live SyncobjDestroy the kernel reads,
        // matching the lg1xx_ioctl contract. The C drops the result, so the port
        // drops it.
        let _ = unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_SYNCOBJ_DESTROY,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        };
    }

    /// Mirror of the C `lg1xx_syncobj_import_sync_file` (`lg1xx_winsys.c:1590`):
    /// import a `sync_file` fd as a `drm_syncobj` handle through the DRM core.
    /// The C guards `!ws || sync_file_fd < 0` at `:1595`, the reference carries
    /// the `!ws` and the negative-fd check is the guard here. The C zeroes the
    /// arg (`:1592`), sets `flags` to `IMPORT_SYNC_FILE` (`:1598`) and `fd`
    /// (`:1599`), fires the ioctl (`:1600`), returns -1 on failure (`:1601` to
    /// `:1604`) and `(int)arg.handle` on success (`:1607`). The port mirrors
    /// each step and prints the C `fprintf` diagnostic (`:1602`) on the failure
    /// branch through the log sink.
    #[must_use]
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_wrap,
        reason = "the C casts the u32 handle to int at lg1xx_winsys.c:1607, the as cast mirrors it"
    )]
    pub fn syncobj_import_sync_file(&self, sync_file_fd: i32) -> i32 {
        if sync_file_fd < 0 {
            return -1;
        }
        // The C zeroes the arg at :1592 and sets flags at :1598 and fd at
        // :1599, so handle and pad stay 0. The port zeroes point too, a field
        // the C's struct lacks.
        let mut arg = SyncobjHandle {
            handle: 0,
            flags: DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE,
            fd: sync_file_fd,
            pad: 0,
            point: 0,
        };
        // SAFETY: the request matches the DRM core SYNCOBJ_FD_TO_HANDLE numbering
        // and the argument pointer is a live SyncobjHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: SYNCOBJ_FD_TO_HANDLE failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return -1;
        }
        arg.handle as i32
    }

    /// Mirror of the C `lg1xx_syncobj_export_sync_file` (`lg1xx_winsys.c:1611`):
    /// export a `drm_syncobj` handle as a `sync_file` fd through the DRM core.
    /// The C guards `!ws || !handle` at `:1616`, the reference carries the `!ws`
    /// and the `!handle` zero check is the guard here. The C zeroes the arg
    /// (`:1613`), sets `handle` (`:1619`) and `flags` to `EXPORT_SYNC_FILE`
    /// (`:1620`), fires the ioctl (`:1621`), returns -1 on failure (`:1622` to
    /// `:1625`) and `arg.fd` on success (`:1628`). The port mirrors each step
    /// and prints the C `fprintf` diagnostic (`:1623`) on the failure branch
    /// through the log sink.
    #[must_use]
    pub fn syncobj_export_sync_file(&self, handle: u32) -> i32 {
        if handle == 0 {
            return -1;
        }
        // The C zeroes the arg at :1613 and sets handle at :1619 and flags at
        // :1620, so fd and pad stay 0. The port zeroes point too, a field
        // the C's struct lacks.
        let mut arg = SyncobjHandle {
            handle,
            flags: DRM_SYNCOBJ_HANDLE_TO_FD_FLAGS_EXPORT_SYNC_FILE,
            fd: 0,
            pad: 0,
            point: 0,
        };
        // SAFETY: the request matches the DRM core SYNCOBJ_HANDLE_TO_FD numbering
        // and the argument pointer is a live SyncobjHandle the kernel reads and
        // writes, matching the lg1xx_ioctl contract.
        if let Err(errno) = unsafe {
            lg1xx_ioctl(
                &self.fd,
                DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD,
                core::ptr::from_mut(&mut arg).cast::<c_void>(),
            )
        } {
            lg1xx_log::stderr(format_args!(
                "lg1xx: SYNCOBJ_HANDLE_TO_FD failed: {}\n",
                crate::ioctl::strerror(errno)
            ));
            return -1;
        }
        arg.fd
    }
}

impl Drop for Device {
    /// Mirror of the C `lg1xx_winsys_destroy` (`lg1xx_winsys.c:465`): release
    /// the shared registry reference in shared mode, else the private manager
    /// drops with the struct. A concurrent file comparison can keep the fd
    /// open until it releases its reference. The VA manager holds no fd.
    /// In shared mode the registry owns the manager and the last release frees
    /// it. In private mode the `VaManager` drops its `Vec`s, the C
    /// `lg1xx_vamgr_destroy` (`:322`). The C dumps the T-WAIT-TRACE stats at the
    /// top of destroy when the trace was seen (`:471` to `:475`), so the port
    /// dumps them here before releasing the manager.
    fn drop(&mut self) {
        crate::wait_trace::wait_trace_dump_seen();
        if let Vamgr::Shared(entry) = &self.vamgr {
            va_share_release(entry);
        }
    }
}

/// Seed the VA manager from the device info, mirroring the C create block
/// (`lg1xx_winsys.c:416` to `:454`). The C applies two fallbacks. The
/// `low_max <= low_base` arm sets `low_max` to `0xfffff00000` (`:423` to `:424`)
/// and the device query does not default `virtual_address_max`, so it is the only
/// source. The zero-align arm sets it to 16384 (`:425` to `:426`), redundant with
/// the device query's own align default (`:361` to `:362`) that fires first and
/// leaves the arm dead, and with `VaManager::new`, kept for faithfulness. With the
/// fallbacks the seed is the standard LG110 window. In shared mode
/// (`LG1XX_VA_MGR_SHARED`) it aliases the registry manager, falling back to a
/// private one on any acquire failure (`:428` to `:447`). The C returns NULL when
/// the manager init fails (`:448` to `:453`), the port returns `Err`.
fn seed_vamgr(caller: RawFd, owned: impl AsFd, info: &DeviceInfo) -> std::io::Result<Vamgr> {
    let low_base = info.virtual_address_offset;
    let mut low_max = info.virtual_address_max;
    let high_base = info.high_va_offset;
    let mut align = u64::from(info.virtual_address_alignment);

    if low_max <= low_base {
        // The C `0xfffff00000ull` fallback (lg1xx_winsys.c:424).
        low_max = 0xff_fff0_0000;
    }
    if align == 0 {
        // The C zero-align fallback (lg1xx_winsys.c:425), redundant with
        // VaManager::new but faithful.
        align = 16384;
    }

    // The C computes low_max - low_base in uint64_t, which wraps when the
    // fallback ceiling 0xfffff00000 (lg1xx_winsys.c:424) sits below the kernel's
    // low_base (:436), and lg1xx_vamgr_init rejects the wrapped size
    // (lg1xx_vamgr.c:214-216).
    let size = low_max.wrapping_sub(low_base);

    if env_knob_on("LG1XX_VA_MGR_SHARED") {
        if let Some(entry) = va_share_acquire(caller, owned, low_base, size, align, high_base) {
            return Ok(Vamgr::Shared(entry));
        }
    }

    match VaManager::new(low_base, size, align, high_base) {
        Some(mgr) => Ok(Vamgr::Private(Mutex::new(mgr))),
        // The C `!ws->vamgr` arm returns NULL (lg1xx_winsys.c:448), the only
        // failure the device query fallbacks leave reachable is a hostile kernel
        // reporting invalid window parameters.
        None => Err(std::io::Error::from(Errno::INVAL)),
    }
}

/// Mirror of the C `lg1xx_va_share_acquire` (`lg1xx_winsys.c:219`): find or
/// create the shared manager for `caller`, `None` when the fstat fails or the
/// manager init fails, so the caller builds a private manager.
fn va_share_acquire(
    caller: RawFd,
    owned: impl AsFd,
    base: u64,
    size: u64,
    align: u64,
    high_va_offset: u64,
) -> Option<Arc<VaShareEntry>> {
    // The C registry keys on the caller number (lg1xx_winsys.c:435).
    // The duplicate pins the same file for fstat.
    let st = rustix::fs::fstat(owned).ok()?;
    let dev = st.st_dev;
    let ino = st.st_ino;
    let rdev = st.st_rdev;

    let mut shares = lock(&VA_SHARES);
    for e in shares.iter() {
        if e.fd == caller && e.dev == dev && e.ino == ino && e.rdev == rdev {
            e.refcount.fetch_add(1, Ordering::Relaxed);
            return Some(Arc::clone(e));
        }
    }

    // The C calloc's the entry (:239) and inits the manager (:241) inside the
    // lock, freeing the entry when the init fails (:243).
    let vamgr = VaManager::new(base, size, align, high_va_offset)?;
    let entry = Arc::new(VaShareEntry {
        fd: caller,
        dev,
        ino,
        rdev,
        refcount: AtomicU32::new(1),
        vamgr: Mutex::new(vamgr),
    });
    shares.push(Arc::clone(&entry));
    Some(entry)
}

/// Mirror of the C `lg1xx_va_share_release` (`lg1xx_winsys.c:261`): drop one
/// reference, and on the last one unlink the entry from the registry. The
/// manager and the entry free when the last `Arc` drops, the registry's here or
/// the device's after its `Drop`, matching the C destroy on the last reference
/// (`:282`).
fn va_share_release(e: &Arc<VaShareEntry>) {
    let mut shares = lock(&VA_SHARES);
    // INFALLIBLE: a device holds the entry, so the refcount is at least 1 and
    // the decrement never underflows. The C `unsigned` would wrap anyway
    // (lg1xx_winsys.c:270).
    let old = e.refcount.fetch_sub(1, Ordering::Relaxed);
    if old.wrapping_sub(1) > 0 {
        return;
    }
    if let Some(pos) = shares.iter().position(|x| Arc::ptr_eq(x, e)) {
        shares.remove(pos);
    }
}

/// Mirror of the C `lg1xx_query_dev_info` (`lg1xx_winsys.c:286`): read the four
/// INFO queries and fill the device info, applying the C fallbacks when the
/// kernel does not answer. Returns `dev_info_valid`, which the C create ignores.
/// The caller must pass a zeroed info. The C memsets it at `lg1xx_winsys.c:298`.
fn query_dev_info(fd: &OwnedFd, info: &mut DeviceInfo) -> bool {
    let mut accel: u32 = 0;
    let mut accel_arg = info_arg(core::ptr::from_mut(&mut accel), GSGPU_INFO_ACCEL_WORKING);
    if query_ok(fd, &mut accel_arg) {
        info.accel_working = accel != 0;
    }

    let mut dev = InfoDevice::default();
    let mut dev_arg = info_arg(core::ptr::from_mut(&mut dev), GSGPU_INFO_DEV_INFO);
    if query_ok(fd, &mut dev_arg) {
        info.device_id = dev.device_id;
        info.family = dev.family;
        info.num_shader_engines = dev.num_shader_engines;
        info.num_shader_arrays_per_engine = dev.num_shader_arrays_per_engine;
        info.gpu_counter_freq = dev.gpu_counter_freq;
        info.cu_active_number = dev.cu_active_number;
        info.enabled_rb_pipes_mask = dev.enabled_rb_pipes_mask;
        info.num_rb_pipes = dev.num_rb_pipes;
        info.num_hw_gfx_contexts = dev.num_hw_gfx_contexts;
        info.virtual_address_offset = dev.virtual_address_offset;
        info.virtual_address_max = dev.virtual_address_max;
        info.high_va_offset = dev.high_va_offset;
        info.high_va_max = dev.high_va_max;
        info.virtual_address_alignment = dev.virtual_address_alignment;
        info.gart_page_size = dev.gart_page_size;
        info.wave_front_size = dev.wave_front_size;
        info.num_shader_visible_vgprs = dev.num_shader_visible_vgprs;
        info.num_cu_per_sh = dev.num_cu_per_sh;
        info.num_tcc_blocks = dev.num_tcc_blocks;
        info.dev_info_valid = true;
    }

    let mut hwip = InfoHwIp::default();
    let mut hw_arg = hw_ip_arg(core::ptr::from_mut(&mut hwip));
    if query_ok(fd, &mut hw_arg) {
        info.gfx_ib_start_alignment = hwip.ib_start_alignment;
        info.gfx_ib_size_alignment = hwip.ib_size_alignment;
        info.gfx_available_rings = hwip.available_rings;
    }

    let mut vram = InfoVramGtt::default();
    let mut vram_arg = info_arg(core::ptr::from_mut(&mut vram), GSGPU_INFO_VRAM_GTT);
    if query_ok(fd, &mut vram_arg) {
        info.vram_size = vram.vram_size;
        info.vram_cpu_accessible_size = vram.vram_cpu_accessible_size;
        info.gtt_size = vram.gtt_size;
    }

    // Sensible fallbacks if the kernel did not populate the fields, so the
    // screen still loads (`lg1xx_winsys.c:358`).
    if info.virtual_address_offset == 0 {
        info.virtual_address_offset = 0x10_0000;
    }
    if info.virtual_address_alignment == 0 {
        info.virtual_address_alignment = 16384;
    }
    if info.gfx_ib_start_alignment == 0 {
        info.gfx_ib_start_alignment = 32;
    }
    if info.gfx_ib_size_alignment == 0 {
        info.gfx_ib_size_alignment = 8;
    }
    if info.gfx_available_rings == 0 {
        info.gfx_available_rings = 1;
    }
    if info.wave_front_size == 0 {
        info.wave_front_size = 32;
    }
    if info.num_shader_visible_vgprs == 0 {
        info.num_shader_visible_vgprs = 256;
    }
    if info.high_va_offset == 0 {
        info.high_va_offset = LG1XX_VA_BASE;
    }
    if info.high_va_max == 0 {
        // The C `+` wraps on u64 overflow (`lg1xx_winsys.c:382`). The port
        // wraps too. The high segment base is a small VA offset, so the wrap is
        // not reached in practice, but the port matches the C operator.
        info.high_va_max = (info.high_va_offset & !0xffff_ffff_u64).wrapping_add(0x1_0000_0000);
    }

    // The C prints the VA layout on stdout (`lg1xx_winsys.c:384`) through the
    // log sink, the four u64 fields as `0x%llx` and the u32 alignment as `%u`.
    lg1xx_log::stdout(format_args!(
        "[lg1xx] DEV_INFO VA: low off=0x{:x} max=0x{:x} | high off=0x{:x} max=0x{:x} align={}\n",
        info.virtual_address_offset,
        info.virtual_address_max,
        info.high_va_offset,
        info.high_va_max,
        info.virtual_address_alignment,
    ));

    info.dev_info_valid
}

/// Build the `Info` ioctl argument for a query whose result the kernel writes to
/// `result`, mirroring the C compound-literal form (`lg1xx_winsys.c:301`). The
/// request union is zeroed, matching the C `= {0}`.
#[expect(
    clippy::as_conversions,
    reason = "the kernel uapi Info stores the return pointer as u64"
)]
fn info_arg<T>(result: *mut T, query: u32) -> Info {
    // SAFETY: InfoRequest is a union of zeroable integer fields, so the zeroed
    // value is valid, matching the C `= {0}`.
    let request = unsafe { mem::zeroed::<InfoRequest>() };
    Info {
        return_pointer: result as u64,
        // INFALLIBLE: the largest result struct, InfoDevice, is 352 bytes, far
        // below u32::MAX, so the size fits a u32 and the fallback is unreachable.
        return_size: u32::try_from(size_of::<T>()).unwrap_or(u32::MAX),
        query,
        request,
    }
}

/// Build the `Info` ioctl argument for the `HW_IP` query, the only query whose
/// request carries a ring selection. The C sets `query_hw_ip.type` to the gfx
/// ring and `.ip_instance` to 0 (`lg1xx_winsys.c:340-341`).
fn hw_ip_arg(result: *mut InfoHwIp) -> Info {
    let mut info = info_arg(result, GSGPU_INFO_HW_IP_INFO);
    info.request.query_hw_ip = InfoQueryHwIp {
        r#type: GSGPU_HW_IP_GFX,
        ip_instance: 0,
    };
    info
}

/// Run one INFO query and report whether the kernel accepted it. The C checks
/// `lg1xx_ioctl(...) == 0` (`lg1xx_winsys.c:305`), so only a zero return counts
/// as success.
fn query_ok<F: AsFd>(fd: F, arg: &mut Info) -> bool {
    // SAFETY: the fd is a live descriptor and arg points at a live Info the
    // kernel reads, writing the result through its return_pointer, matching the
    // lg1xx_ioctl contract.
    unsafe {
        lg1xx_ioctl(
            fd,
            DRM_IOCTL_GSGPU_INFO,
            core::ptr::from_mut(arg).cast::<c_void>(),
        )
    }
    .is_ok_and(|value| value == 0)
}

/// Supply a descriptor for the device tests without reading from it.
///
/// # Errors
///
/// Returns the open error or, under Miri isolation, the duplication error.
#[cfg(any(test, miri))]
pub fn test_fd() -> std::io::Result<OwnedFd> {
    if cfg!(miri) {
        std::io::stdin().as_fd().try_clone_to_owned()
    } else {
        std::fs::File::open("/dev/null").map(Into::into)
    }
}

#[cfg(test)]
pub(crate) fn null_device() -> Device {
    Device::new(test_fd().expect("test fd")).expect("device new")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_table_counts_each_wrapper() {
        let table = HandleTable::default();
        table.register(7);
        table.register(8);
        table.register(7);
        table.import(|| Ok(7)).unwrap();
        let mut closed = Vec::new();
        for handle in [7, 8, 7] {
            table.release(handle, || closed.push(handle));
        }
        assert_eq!(closed, [8]);
        table.release(7, || closed.push(7));
        assert_eq!(closed, [8, 7]);
        assert!(lock(&table.owners).is_empty());
    }

    #[test]
    fn handle_table_ignores_zero_and_failed_imports() {
        let table = HandleTable::default();
        table.register(0);
        assert_eq!(table.import(|| Ok(0)).unwrap(), 0);
        assert!(table.import(|| Err(Errno::INVAL.into())).is_err());
        assert!(lock(&table.owners).is_empty());
        table.release(0, || panic!("closed zero"));
        table.release(1, || panic!("closed missing handle"));
    }

    #[test]
    fn handle_table_serializes_import_and_last_close() {
        let table = HandleTable::default();
        table.register(7);
        let mut closes = 0;
        std::thread::scope(|scope| {
            let imported = table.import(|| {
                let (checked, resume) = std::sync::mpsc::channel();
                let shared = &table;
                scope.spawn(move || {
                    assert!(shared.owners.try_lock().is_err());
                    checked.send(()).unwrap();
                    shared.release(7, || panic!("closed during import"));
                });
                resume.recv().unwrap();
                Ok(7)
            });
            assert_eq!(imported.unwrap(), 7);
        });
        std::thread::scope(|scope| {
            table.release(7, || {
                let (checked, resume) = std::sync::mpsc::channel();
                let shared = &table;
                scope.spawn(move || {
                    assert!(shared.owners.try_lock().is_err());
                    checked.send(()).unwrap();
                    assert_eq!(shared.import(|| Ok(7)).unwrap(), 7);
                });
                resume.recv().unwrap();
                closes += 1;
            });
        });
        assert_eq!(closes, 1);
        table.release(7, || closes += 1);
        assert_eq!(closes, 2);
        assert!(lock(&table.owners).is_empty());
    }

    /// The device dup's the caller fd, so the device fd is a different
    /// descriptor that shares the same open file description, and the dup sets
    /// close-on-exec like the C `F_DUPFD_CLOEXEC`.
    /// Negative control: using the caller fd without dup'ing fails the first
    /// assert, and a dup without CLOEXEC fails the second.
    #[test]
    fn device_new_dups_the_fd() {
        let fd = test_fd().expect("test fd");
        let device = Device::new(&fd).expect("device new");
        assert_ne!(device.fd(), fd.as_raw_fd());
        assert!(
            rustix::io::fcntl_getfd(&device.fd)
                .expect("getfd")
                .contains(rustix::io::FdFlags::CLOEXEC)
        );
    }

    /// When the kernel does not answer the INFO queries, the device info takes
    /// the C fallback values, so the screen still loads, and the fields the C
    /// does not fall back stay zero.
    /// Negative control: dropping any fallback arm fails the value asserts, and
    /// an extra fallback on a non-fallback field fails the zero asserts.
    #[test]
    fn device_new_applies_the_device_info_fallbacks() {
        let device = null_device();
        let info = device.device_info();
        assert!(!info.dev_info_valid);
        assert!(!info.accel_working);
        assert_eq!(info.virtual_address_offset, 0x10_0000);
        assert_eq!(info.virtual_address_alignment, 16384);
        assert_eq!(info.gfx_ib_start_alignment, 32);
        assert_eq!(info.gfx_ib_size_alignment, 8);
        assert_eq!(info.gfx_available_rings, 1);
        assert_eq!(info.wave_front_size, 32);
        assert_eq!(info.num_shader_visible_vgprs, 256);
        assert_eq!(info.high_va_offset, LG1XX_VA_BASE);
        assert_eq!(info.high_va_max, 0x2_0000_0000);
        // The C has nine fallbacks and leaves the rest at zero through the
        // memset (lg1xx_winsys.c:298), so every non-fallback field stays 0.
        assert_eq!(info.device_id, 0);
        assert_eq!(info.family, 0);
        assert_eq!(info.num_shader_engines, 0);
        assert_eq!(info.num_shader_arrays_per_engine, 0);
        assert_eq!(info.gpu_counter_freq, 0);
        assert_eq!(info.cu_active_number, 0);
        assert_eq!(info.enabled_rb_pipes_mask, 0);
        assert_eq!(info.num_rb_pipes, 0);
        assert_eq!(info.num_hw_gfx_contexts, 0);
        assert_eq!(info.virtual_address_max, 0);
        assert_eq!(info.gart_page_size, 0);
        assert_eq!(info.num_cu_per_sh, 0);
        assert_eq!(info.num_tcc_blocks, 0);
        assert_eq!(info.vram_size, 0);
        assert_eq!(info.vram_cpu_accessible_size, 0);
        assert_eq!(info.gtt_size, 0);
    }

    /// The Info argument carries the result pointer, the result size and the
    /// query number to the kernel, so each query is told the size of its own
    /// result struct.
    /// Negative control: a fixed size in `info_arg` fails the arms whose struct
    /// is not that size.
    #[expect(
        clippy::as_conversions,
        reason = "the result pointer is stored as u64 and the size is compared as usize"
    )]
    #[test]
    fn info_arg_sets_pointer_size_and_query() {
        let mut accel: u32 = 0;
        let accel_arg = info_arg(core::ptr::from_mut(&mut accel), GSGPU_INFO_ACCEL_WORKING);
        assert_eq!(
            accel_arg.return_pointer,
            core::ptr::from_mut(&mut accel) as u64
        );
        assert_eq!(accel_arg.return_size as usize, size_of::<u32>());
        assert_eq!(accel_arg.query, GSGPU_INFO_ACCEL_WORKING);

        let mut dev = InfoDevice::default();
        let dev_arg = info_arg(core::ptr::from_mut(&mut dev), GSGPU_INFO_DEV_INFO);
        assert_eq!(dev_arg.return_pointer, core::ptr::from_mut(&mut dev) as u64);
        assert_eq!(dev_arg.return_size as usize, size_of::<InfoDevice>());
        assert_eq!(dev_arg.query, GSGPU_INFO_DEV_INFO);

        let mut hwip = InfoHwIp::default();
        let hw_arg = info_arg(core::ptr::from_mut(&mut hwip), GSGPU_INFO_HW_IP_INFO);
        assert_eq!(hw_arg.return_pointer, core::ptr::from_mut(&mut hwip) as u64);
        assert_eq!(hw_arg.return_size as usize, size_of::<InfoHwIp>());
        assert_eq!(hw_arg.query, GSGPU_INFO_HW_IP_INFO);

        let mut vram = InfoVramGtt::default();
        let vram_arg = info_arg(core::ptr::from_mut(&mut vram), GSGPU_INFO_VRAM_GTT);
        assert_eq!(
            vram_arg.return_pointer,
            core::ptr::from_mut(&mut vram) as u64
        );
        assert_eq!(vram_arg.return_size as usize, size_of::<InfoVramGtt>());
        assert_eq!(vram_arg.query, GSGPU_INFO_VRAM_GTT);
    }

    /// The `HW_IP` query selects the gfx ring in the request union, so the
    /// kernel answers for the gfx ring and not another. `GSGPU_HW_IP_GFX` is 0,
    /// so the test cannot distinguish an explicit set from the zeroed default,
    /// though both yield the same bytes.
    /// Negative control: a wrong ring type in `hw_ip_arg` fails the first assert.
    #[test]
    fn hw_ip_arg_selects_the_gfx_ring() {
        let mut hwip = InfoHwIp::default();
        let hw_arg = hw_ip_arg(core::ptr::from_mut(&mut hwip));
        // SAFETY: hw_ip_arg just wrote query_hw_ip, so the union field is
        // initialized and the read is safe.
        let selection = unsafe { hw_arg.request.query_hw_ip };
        assert_eq!(selection.r#type, GSGPU_HW_IP_GFX);
        assert_eq!(selection.ip_instance, 0);
        assert_eq!(hw_arg.query, GSGPU_INFO_HW_IP_INFO);
    }

    /// A null device seeds the VA manager with the standard LG110 window
    /// through the two create fallbacks: `virtual_address_max` stays 0, so
    /// `low_max <= low_base` sets it to `0xfffff00000`, and the device query
    /// already defaulted the offset and the align. The manager is the 15f
    /// `std_mgr` window, so an alloc hands out the high base. Negative control:
    /// dropping the `low_max` fallback wraps `low_max - low_base` past `u64::MAX`,
    /// `VaManager::new` returns None and the create returns Err, so the
    /// `null_device` expect panics.
    #[test]
    fn device_new_seeds_the_standard_va_window() {
        let device = null_device();
        let va = device.with_vamgr(|m| m.alloc(16384));
        assert_eq!(va, 0x1_0000_0000);
    }

    /// The shared registry finds an entry by the fd and fstat identity and bumps
    /// its refcount, and the last release unlinks it. Two acquires on one fd
    /// give one entry, and releasing both drops it from the registry. Negative
    /// control: dropping the refcount bump leaves it at 1, failing the second
    /// assert, and dropping the unlink leaves the entry in the registry, failing
    /// the last.
    #[test]
    #[cfg_attr(miri, ignore = "requires fstat on a device node")]
    fn va_share_registry_find_or_create_and_release() {
        // The registry keys on the fd number plus the fstat identity, and test
        // fds are recycled, so a parallel /dev/null entry can match a reused
        // fd. No other test acquires a VA manager for /dev/zero.
        let fd = rustix::fs::open(
            "/dev/zero",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/zero");
        let caller = fd.as_raw_fd();
        let e1 = va_share_acquire(caller, &fd, 0x10_0000, 0xff_ffe0_0000, 16384, 0x1_0000_0000)
            .expect("acquire");
        let e2 = va_share_acquire(caller, &fd, 0x10_0000, 0xff_ffe0_0000, 16384, 0x1_0000_0000)
            .expect("acquire");
        assert!(Arc::ptr_eq(&e1, &e2));
        assert_eq!(e1.refcount.load(Ordering::Relaxed), 2);
        va_share_release(&e1);
        assert_eq!(e1.refcount.load(Ordering::Relaxed), 1);
        va_share_release(&e2);
        assert_eq!(e1.refcount.load(Ordering::Relaxed), 0);
        assert!(!lock(&VA_SHARES).iter().any(|x| Arc::ptr_eq(x, &e1)));
    }

    /// In shared mode two devices on one fd alias the one registry manager, so
    /// the second alloc follows the first on the same first-fit manager, and
    /// dropping both devices releases the registry reference and unlinks the
    /// entry. Negative control: making the shared path build a private manager
    /// gives each device its own manager, the second alloc returns the high
    /// base again, failing the second assert, and dropping the shared-release
    /// branch in Drop leaves the entry in the registry, failing the last assert.
    #[test]
    #[cfg_attr(miri, ignore = "requires fstat on a device node")]
    fn device_shared_mode_aliases_the_registry_manager() {
        // SAFETY: edition 2024 makes set_var unsafe because setenv can
        // reallocate the environ array while another thread reads it in var_os.
        // The suite runs in parallel, so the race exists. It is test-only, a
        // concurrent read may see a stale or absent entry, and it is accepted.
        unsafe { std::env::set_var("LG1XX_VA_MGR_SHARED", "1") };
        let fd = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        )
        .expect("open /dev/null");
        let d1 = Device::new(&fd).expect("device");
        let d2 = Device::new(&fd).expect("device");
        let a1 = d1.with_vamgr(|m| m.alloc(16384));
        let a2 = d2.with_vamgr(|m| m.alloc(16384));
        assert_eq!(a1, 0x1_0000_0000);
        assert_eq!(a2, 0x1_0000_4000);
        let entry = match &d1.vamgr {
            Vamgr::Shared(e) => Arc::clone(e),
            Vamgr::Private(_) => panic!("shared mode expected"),
        };
        drop(d1);
        drop(d2);
        assert!(!lock(&VA_SHARES).iter().any(|x| Arc::ptr_eq(x, &entry)));
        // SAFETY: as above, remove_var races unsetenv against a concurrent var_os.
        unsafe { std::env::remove_var("LG1XX_VA_MGR_SHARED") };
    }

    /// The `va_alloc` accessor reaches the device's VA manager and allocates from
    /// the high window, the first fit at the high base, so the wrapper delegates
    /// to the manager the C reaches through `ws->vamgr`. Negative control: a
    /// wrapper that does not reach the manager, for example one returning the C's
    /// zero-guard value, fails the assert.
    #[test]
    fn device_va_alloc_allocates_from_the_high_window() {
        let device = null_device();
        assert_eq!(device.va_alloc(16384), 0x1_0000_0000);
    }

    /// The `va_reserve` and `va_alloc` accessors reach the one device manager: the
    /// reserve fixes the high base and the next alloc skips it, the first fit
    /// past the reserved range, so the reserve is visible to the alloc. Negative
    /// control: a `va_reserve` that returns the VA without reserving it leaves the
    /// manager's alloc list empty, so the alloc returns the high base again,
    /// failing the second assert.
    #[test]
    fn device_va_reserve_and_alloc_share_the_manager() {
        let device = null_device();
        assert_eq!(device.va_reserve(0x1_0000_0000, 16384), 0x1_0000_0000);
        assert_eq!(device.va_alloc(16384), 0x1_0000_4000);
    }

    /// The `reserve_vmid` and `unreserve_vmid` accessors fire the VM ioctl. On the
    /// null device the ioctl has no gsgpu handler, so the reserve reports the
    /// failure and the unreserve drops its result without panicking, matching the
    /// C's void return. The success path is unexercised until the parity harness
    /// lands. Negative control: a `reserve_vmid` that reports success fails the
    /// assert.
    #[test]
    fn device_vmid_accessors_run_on_the_null_device() {
        let device = null_device();
        assert!(device.reserve_vmid().is_err());
        device.unreserve_vmid();
    }

    /// `last_submit_fence` returns `None` when no submit is recorded, the C
    /// `if (seq == 0) return NULL` at `lg1xx_winsys.c:1382` to `:1383`. A fresh
    /// device has `last_submit_seq` zero. Negative control: dropping the `seq == 0`
    /// guard builds a fence over seq 0, so `is_none` fails.
    #[test]
    fn last_submit_fence_returns_none_when_no_submit_recorded() {
        let device = Arc::new(null_device());
        assert!(device.last_submit_fence().is_none());
    }

    /// `last_submit_fence` builds a fence over the recorded triple, the C field
    /// set at `lg1xx_winsys.c:1389` to `:1393`: `ws`, `ctx_id`, `ip_type`, `seq`.
    /// The test stores a known triple on the device, reads the fence back and
    /// confirms each field. The write side, the submit core recording the triple
    /// on a successful CS, lands at P7 with the CS success arm, so the test seeds
    /// the atomics directly. Negative control: `from_recorded` storing a wrong
    /// field, or the readback reading the wrong atomic, fails one assert.
    #[test]
    fn last_submit_fence_builds_the_recorded_fence() {
        let device = Arc::new(null_device());
        device.last_submit_seq.store(42, Ordering::Relaxed);
        device.last_submit_ctx_id.store(7, Ordering::Relaxed);
        device
            .last_submit_ip_type
            .store(lg1xx_uapi::GSGPU_HW_IP_DMA, Ordering::Relaxed);
        let fence = device.last_submit_fence().expect("recorded fence");
        assert_eq!(fence.get_seq(), 42);
        assert_eq!(fence.ctx_id(), 7);
        assert_eq!(fence.ip_type(), lg1xx_uapi::GSGPU_HW_IP_DMA);
    }

    /// On `/dev/null` the DRM core `SYNCOBJ_CREATE` ioctl is rejected, so
    /// `syncobj_create` maps the ioctl `Err` to -1, mirroring the C `if (r)` at
    /// `lg1xx_winsys.c:1569`. The success path, the kernel writing the new
    /// handle into `arg.handle`, lands at the section 6.4 parity harness at P7.
    /// Negative control: returning the zeroed `arg.handle` or 0 instead of -1 on
    /// the rejected ioctl fails both asserts.
    #[test]
    fn syncobj_create_returns_minus_one_when_the_ioctl_is_rejected() {
        let device = null_device();
        assert_eq!(device.syncobj_create(0), -1);
        assert_eq!(device.syncobj_create(DRM_SYNCOBJ_CREATE_SIGNALED), -1);
    }

    /// On `/dev/null` the `SYNCOBJ_FD_TO_HANDLE` ioctl is rejected, so
    /// `syncobj_import_sync_file` maps the ioctl `Err` to -1, mirroring the C
    /// `if (r)` at `lg1xx_winsys.c:1601`. A negative fd short-circuits to -1
    /// before the ioctl at `:1595`, the same result on the null device, so the
    /// guard is not separately observable here and the success path lands at P7.
    /// Negative control: dropping the `is_err` check makes the non-guarded fd 3
    /// arm return `arg.handle` 0 instead of -1 and fails the first assert, the
    /// guarded fd -1 arm returns -1 through its guard either way.
    #[test]
    fn syncobj_import_sync_file_returns_minus_one_on_the_null_device() {
        let device = null_device();
        assert_eq!(device.syncobj_import_sync_file(3), -1);
        assert_eq!(device.syncobj_import_sync_file(-1), -1);
    }

    /// On `/dev/null` the `SYNCOBJ_HANDLE_TO_FD` ioctl is rejected, so
    /// `syncobj_export_sync_file` maps the ioctl `Err` to -1, mirroring the C
    /// `if (r)` at `lg1xx_winsys.c:1622`. A zero handle short-circuits to -1
    /// before the ioctl at `:1616`, the same result on the null device, so the
    /// guard is not separately observable here and the success path lands at P7.
    /// Negative control: dropping the `is_err` check makes the non-guarded
    /// handle 1 arm return `arg.fd` 0 instead of -1 and fails the first assert,
    /// the guarded handle 0 arm returns -1 through its guard either way.
    #[test]
    fn syncobj_export_sync_file_returns_minus_one_on_the_null_device() {
        let device = null_device();
        assert_eq!(device.syncobj_export_sync_file(1), -1);
        assert_eq!(device.syncobj_export_sync_file(0), -1);
    }

    /// On `/dev/null` `export_signalled_sync_file` mints a signalled syncobj,
    /// which `syncobj_create` rejects with -1, so the negative handle
    /// short-circuits to -1 at `lg1xx_winsys.c:1502`, mirroring the C. The
    /// `:1502` guard is not separately observable on the null device. Dropping
    /// it still returns -1 because the export rejects its own ioctl. Reverting
    /// the create `is_err` still returns -1 because the export zero guard
    /// rejects a handle of 0. The pin is the end-to-end -1. The success path
    /// lands at P7.
    #[test]
    fn export_signalled_sync_file_returns_minus_one_on_the_null_device() {
        let device = null_device();
        assert_eq!(device.export_signalled_sync_file(), -1);
    }

    /// `syncobj_destroy` is void and drops the ioctl result, mirroring the C
    /// `lg1xx_syncobj_destroy` at `lg1xx_winsys.c:1578`. A zero handle
    /// short-circuits at `:1582`. On `/dev/null` the ioctl is rejected and the
    /// result is dropped, so the test verifies the no-panic contract for both the
    /// zero-handle guard and the rejected-ioctl path. Negative control: a panic
    /// on either path fails the test.
    #[test]
    fn syncobj_destroy_is_a_no_op_on_the_null_device() {
        let device = null_device();
        device.syncobj_destroy(0);
        device.syncobj_destroy(5);
    }
}
