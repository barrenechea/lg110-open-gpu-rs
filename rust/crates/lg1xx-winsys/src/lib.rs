//! The LG110 winsys.
//!
//! This crate ports the self-contained winsys C (`lg1xx_winsys.c` and
//! `lg1xx_winsys.h`), the layer that talks to the gsgpu kernel DRM driver
//! through ioctls and owns the buffer objects, the VA manager, the contexts,
//! the command submissions, the fences and the sync objects.
//!
//! It is a boundary crate, so `unsafe` is allowed at the rustix sites, each a
//! small audited wrapper with a `// SAFETY:` comment. Unlike `lg1xx-hw`, which
//! is pure computation over `no_std` with `forbid(unsafe_code)`, this crate
//! will use the standard library for the file descriptors, the locks and the
//! heap the C reference uses.
//!
//! Unit 15a lands the crate skeleton and the ioctl retry layer, the
//! `lg1xx_ioctl` wrapper every winsys call goes through. Unit 15b lands the
//! device object and the device info query. Unit 15c lands the buffer object
//! core. Unit 15d lands the buffer object CPU mapping. Unit 15e lands the
//! buffer object GPU VA mapping. Unit 15f lands the VA manager. Unit 15g lands
//! the winsys object slice: the device VA-manager seeding, the shared-manager
//! registry and the T-VA-FREE path in `va_unmap`. Unit 15h lands the device VA
//! and VMID accessors, `lg1xx_winsys_va_alloc`, `lg1xx_winsys_va_reserve`,
//! `lg1xx_winsys_reserve_vmid` and `lg1xx_winsys_unreserve_vmid`. Unit 15i lands
//! the buffer object destroy, the `Drop` release path of `lg1xx_bo_destroy` with
//! the core `DRM_IOCTL_GEM_CLOSE`. Unit 15j lands the context core, the `Ctx`
//! object that builds the shared fence and ring BOs and frees them, mirroring
//! the C `struct lg1xx_ctx` create, destroy and accessors. Unit 15k lands the
//! context bo-list group, the shared bo-list set, the residency entry build and
//! the `BO_LIST` create and destroy ioctls, with the update branch staged for
//! the submit unit, mirroring the C `lg1xx_ctx_bo_list_*` functions. Unit 15l
//! lands the command stream, the `Cs` object that borrows the context ring and
//! fence BOs and builds the index buffer, mirroring the C `struct lg1xx_cs`
//! create, destroy and accessor functions. Unit 15m lands the fence, the `Fence`
//! object that wraps a submission sequence and waits on it with `WAIT_CS`,
//! mirroring the C `struct lg1xx_fence` create, set-ip-type, wait and get-seq
//! functions. Unit 15n lands the submit path, the `Submit` container, the shared
//! submit core that writes the IB into the ring and fires the CS ioctl, and the
//! device last-submit fence readback, mirroring the C `lg1xx_submit_core`,
//! `struct lg1xx_submit` and `lg1xx_winsys_last_submit_fence`. The syncobj
//! objects landed with unit 15o. Unit 15p lands the bo wait-idle, the
//! set-metadata full and alias, the prime export and import, the bo and fence
//! reference moves and the read-wait deadline, mirroring the C
//! `lg1xx_bo_wait_idle`, `lg1xx_bo_set_metadata_full`, `lg1xx_bo_set_metadata`,
//! `lg1xx_bo_export_fd`, `lg1xx_bo_import_fd`, `lg1xx_bo_get_tiling`,
//! `lg1xx_bo_reference`, `lg1xx_fence_reference` and
//! `lg1xx_read_wait_deadline_ns`, each checked against the C reference
//! (`RUST_PORT.md` 6.4).

pub mod bo;
pub mod cs;
pub mod ctx;
pub mod device;
pub mod fence;
mod ioctl;
pub mod submit;
pub mod vamgr;
