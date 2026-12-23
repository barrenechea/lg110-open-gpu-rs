/*
 * Copyright 2026 Loongson LG110 (7A2000) open-source driver project
 *
 * SPDX-License-Identifier: MIT
 *
 * The narrow C API the C Gallium frontend calls over the Rust crates,
 * hand-written NAK style (RUST_PORT.md 5.3 and 6.5). The Rust side lives in
 * the lg1xx-capi crate. This header declares its surface. The frontend links
 * the Rust static libraries and calls them only through this header, like
 * nak.h.
 *
 * Unit 17 opens the crate with the winsys device surface: the device handle,
 * the fd accessor, the device info query and the destroy, mirroring the C
 * lg1xx_winsys_create, lg1xx_winsys_fd, lg1xx_winsys_get_device_info and
 * lg1xx_winsys_destroy (lg1xx_winsys.c). The two C fd accessors
 * (lg1xx_winsys_fd and lg1xx_winsys_get_fd) both return ws->fd and differ only
 * in the NULL guard, which the one Rust entry keeps.
 *
 * Unit 18 adds the device VA and VM surface: the VMID reserve and release and
 * the VA alloc and reserve, mirroring the C lg1xx_winsys_reserve_vmid,
 * lg1xx_winsys_unreserve_vmid, lg1xx_winsys_va_alloc and
 * lg1xx_winsys_va_reserve (lg1xx_winsys.c).
 *
 * Unit 19 opens the buffer object surface: the BO create, destroy, reference,
 * from-handle and the handle, size, winsys and VA accessors, mirroring the C
 * lg1xx_bo_create, lg1xx_bo_destroy, lg1xx_bo_reference, lg1xx_bo_from_handle,
 * lg1xx_bo_handle, lg1xx_bo_size, lg1xx_bo_winsys and lg1xx_bo_va
 * (lg1xx_winsys.c). The device is an Arc<Device> so a BO shares it, the C
 * bo->ws pointer, and the BO refcount is the Arc strong count.
 *
 * Unit 20 opens the context surface: the context create, destroy, id and
 * winsys accessors and the shared bo-list add and create, mirroring the C
 * lg1xx_ctx_create, lg1xx_ctx_destroy, lg1xx_ctx_id, lg1xx_ctx_winsys,
 * lg1xx_ctx_bo_list_add and lg1xx_ctx_bo_list_create (lg1xx_winsys.c). The
 * context handle starts as a Box<Ctx>, the C ctx is single-owner, the cs and
 * submit borrow it, and Unit 23 supersedes it to an Arc<Ctx> to feed
 * Cs::create and Submit::create, which take a &Arc<Ctx>, as the device did at
 * Unit 19.
 *
 * Unit 21 opens the fence surface: the fence create, destroy, reference,
 * set-ip-type, wait and get-seq, mirroring the C lg1xx_fence_create,
 * lg1xx_fence_destroy, lg1xx_fence_reference, lg1xx_fence_set_ip_type,
 * lg1xx_fence_wait and lg1xx_fence_get_seq (lg1xx_winsys.c). The fence carries
 * the C refcnt (lg1xx_winsys.c:1342), so the fence handle is an Arc<Fence> like
 * the BO, the create Arc::into_raws it and the destroy Arc::from_raws it. The
 * sync-object exports and the last-submit fence land with the syncobj and
 * submit units.
 *
 * Unit 22 opens the sync-object surface: the last-submit fence and the signalled
 * sync-file export over the device, the four syncobj bridge calls and the three
 * fence exports, mirroring the C lg1xx_winsys_last_submit_fence,
 * lg1xx_winsys_export_signalled_sync_file, lg1xx_syncobj_create,
 * lg1xx_syncobj_destroy, lg1xx_syncobj_import_sync_file,
 * lg1xx_syncobj_export_sync_file, lg1xx_fence_export_sync_file,
 * lg1xx_fence_export_syncobj and lg1xx_fence_export_syncobj_fd (lg1xx_winsys.c).
 * The device functions take a const device handle and the fence exports a const
 * fence handle, the read-only convention. The last-submit fence shares the
 * device Arc so the returned fence can own it, the C f->ws = ws.
 *
 * Unit 23 opens the command-stream surface: the cs create, destroy, add-dword,
 * add-bo, set-ip-type, set-ib-flags, set-fence-offset, flush, used-dw and
 * read-fence, mirroring the C lg1xx_cs_create, lg1xx_cs_destroy,
 * lg1xx_cs_add_dword, lg1xx_cs_add_bo, lg1xx_cs_set_ip_type,
 * lg1xx_cs_set_ib_flags, lg1xx_cs_set_fence_offset, lg1xx_cs_flush,
 * lg1xx_cs_used_dw and lg1xx_cs_read_fence (lg1xx_winsys.c). The context
 * handle becomes an Arc<Ctx>, superseding the Unit 20 Box<Ctx> statement, and a
 * Cs or Submit holding a clone keeps the Ctx alive past the ctx handle
 * destroy, the shared-ownership strengthening the C borrowed ctx pointer does
 * not have. The cs handle is a Box<Cs>, single owner, the C cs has no refcnt.
 * The device and ctx handles are const, the read-only convention, and the cs
 * accessors are const and the mutators mut.
 *
 * Unit 24 opens the submit surface: the submit create, destroy, gfx, gfx-sync,
 * xdma, read-fence and last-seq, mirroring the C lg1xx_submit_create,
 * lg1xx_submit_destroy, lg1xx_submit_gfx, lg1xx_submit_gfx_sync,
 * lg1xx_submit_xdma, lg1xx_submit_read_fence and lg1xx_submit_last_seq
 * (lg1xx_winsys.c). Each handle owns a Box<Option<Submit>>.
 * Destroy releases it like the C FREE(submit)
 * (:2045). The lg1xx_rs_submit_sync struct mirrors the C lg1xx_submit_sync
 * (lg1xx_winsys.h:392) as a pointer-plus-count pair, and a layout check pins it
 * against the Rust SubmitSyncC.
 *
 * Unit 25 closes the buffer object surface: the CPU and GPU VA mapping, the
 * idle wait, the metadata setters, the prime export and import, the creation
 * info and tiling queries, and the read-wait deadline helper, mirroring the C
 * lg1xx_bo_map, lg1xx_bo_map_fresh, lg1xx_bo_unmap, lg1xx_bo_va_map,
 * lg1xx_bo_va_unmap, lg1xx_bo_wait_idle, lg1xx_bo_set_metadata_full,
 * lg1xx_bo_set_metadata, lg1xx_bo_export_fd, lg1xx_bo_import_fd,
 * lg1xx_bo_query_info, lg1xx_bo_get_tiling and lg1xx_read_wait_deadline_ns
 * (lg1xx_winsys.c). The lg1xx_rs_bo_info struct mirrors the C lg1xx_bo_info
 * (lg1xx_winsys.h:192) and a layout check pins it against the Rust BoInfo. The
 * fresh CPU mapping entry lg1xx_rs_bo_map_fresh hands the owned CpuMap
 * pointer to the C caller, which munmaps it, the C contract, so the CpuMap
 * Drop is prevented to avoid a double munmap. The bo accessors are const and
 * the mutators mut, joining the unit 23 convention.
 *
 * Unit 36a opens the mip layout surface: the byte offset and the layer stride of
 * a mip level, mirroring the C lg1xx_resource_level_offset and
 * lg1xx_resource_level_layer_stride (lg1xx_surface.h). The caller fills
 * lg1xx_rs_resource_layout with the block values of the format, and a layout
 * check pins the struct against the Rust ResourceLayout.
 *
 * Unit 36b adds the depth-stencil region clear, mirroring the C
 * lg1xx_clear_zs_region_strided (lg1xx_surface.h). It also takes the size of the
 * map, and skips every row that does not fit in it.
 *
 * Unit 36c adds the mip downscale of one layer, mirroring the C
 * lg1xx_mip_generate_layer (lg1xx_surface.h). The caller passes two functions that
 * convert one texel, so the format conversion stays Mesa's and Rust never touches
 * the map.
 *
 * Unit 37 adds the texture and sampler format mapping, mirroring the ten C
 * functions of lg1xx_texture.c. The caller reads the Gallium structs and handles
 * their NULL cases.
 *
 * Unit 38 adds the colour-buffer readback scan, mirroring the gate, the dword
 * parser and the scan of lg1xx_readback.c. The caller waits, maps, syncs, sleeps
 * and prints, and keeps the scan inside the buffer.
 *
 * Unit 39 adds the arena writers and the descriptor chain gate, mirroring
 * lg1xx_arena.c. The caller creates and destroys the arena, reads the options and
 * prints the clamp warning.
 *
 * Unit 40 adds the draw packet builders of lg1xx_state.c. The caller reads the
 * options.
 *
 * Unit 41a adds the state map of lg1xx_state_map.c. The caller reads the options,
 * prints and copies the constants.
 *
 * A device handle is the owned pointer lg1xx_rs_device_new returned, valid
 * until its lg1xx_rs_device_destroy, or a borrowed pointer an accessor returns
 * (lg1xx_rs_bo_winsys, lg1xx_rs_ctx_winsys), valid while the object it came
 * from lives. Every function that borrows a device handle takes either kind.
 * Call lg1xx_rs_device_destroy once per lg1xx_rs_device_new.
 */

#ifndef LG1XX_RS_H
#define LG1XX_RS_H

#include <stdint.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The winsys device, opaque to the C side. The lg1xx-capi crate owns the
 * Rust Device behind the pointer. The C side never sees its layout. */
typedef struct lg1xx_rs_device lg1xx_rs_device;

/* The winsys buffer object, opaque to the C side. The lg1xx-capi crate owns the
 * Rust Bo behind the pointer, an Arc whose strong count is the C refcnt. The C
 * side never sees its layout. */
typedef struct lg1xx_rs_bo lg1xx_rs_bo;

/* The winsys context, opaque to the C side. The lg1xx-capi crate owns the Rust
 * Ctx behind the pointer, an Arc the create stores and the destroy releases,
 * superseding the Unit 20 Box so a Cs or Submit can share it, the C cs and
 * submit borrow the ctx. The C side never sees its layout. */
typedef struct lg1xx_rs_ctx lg1xx_rs_ctx;

/* The winsys fence, opaque to the C side. The lg1xx-capi crate owns the Rust
 * Fence behind the pointer, an Arc whose strong count is the C refcnt
 * (lg1xx_winsys.c:1342). The C side never sees its layout. */
typedef struct lg1xx_rs_fence lg1xx_rs_fence;

/* The command stream, opaque to the C side. The lg1xx-capi crate owns the Rust
 * Cs behind the pointer, a Box the create stores and the destroy reclaims, the
 * C cs is single-owner. The C side never sees its layout. */
typedef struct lg1xx_rs_cs lg1xx_rs_cs;

/* Opaque submit container with a single owner. */
typedef struct lg1xx_rs_submit lg1xx_rs_submit;

/* Mirror of the C struct lg1xx_device_info (lg1xx_winsys.h:50): the GPU and
 * device info read once at device creation. The field order and types follow
 * the C, the uint32_t fields as uint32_t, the uint64_t fields as uint64_t and
 * the two bool flags as bool, so the layout matches the Rust DeviceInfo the
 * lg1xx-winsys crate returns. A layout check in the lg1xx-capi tests pins the
 * two together. */
struct lg1xx_rs_device_info {
   /* From LOONGGPU_INFO_DEV_INFO */
   uint32_t device_id;
   uint32_t family;
   uint32_t num_shader_engines;
   uint32_t num_shader_arrays_per_engine;
   uint32_t gpu_counter_freq;      /* kHz */
   uint32_t cu_active_number;
   uint32_t enabled_rb_pipes_mask;
   uint32_t num_rb_pipes;
   uint32_t num_hw_gfx_contexts;
   uint64_t virtual_address_offset;
   uint64_t virtual_address_max;
   uint64_t high_va_offset;        /* high-segment VA base (0x1_ region) */
   uint64_t high_va_max;           /* high-segment VA ceiling */
   uint32_t virtual_address_alignment;
   uint32_t gart_page_size;
   uint32_t wave_front_size;
   uint32_t num_shader_visible_vgprs;
   uint32_t num_cu_per_sh;
   uint32_t num_tcc_blocks;

   /* From LOONGGPU_INFO_HW_IP_INFO (gfx ring) */
   uint32_t gfx_ib_start_alignment;
   uint32_t gfx_ib_size_alignment;
   uint32_t gfx_available_rings;

   /* From LOONGGPU_INFO_VRAM_GTT */
   uint64_t vram_size;
   uint64_t vram_cpu_accessible_size;
   uint64_t gtt_size;

   bool accel_working;
   bool dev_info_valid;
};

/* Create a device over the C ABI, mirroring the C lg1xx_winsys_create
 * (lg1xx_winsys.c:396). Dups the caller fd, queries the device info and seeds
 * the VA manager. Returns NULL on dup or manager failure. On Linux x86_64
 * and LoongArch64 this also fails if the winsys cannot tell whether another
 * device shares the same open DRM file. */
lg1xx_rs_device *lg1xx_rs_device_new(int fd);

/* Return the device fd, mirroring the C lg1xx_winsys_fd (lg1xx_winsys.c:460).
 * Returns -1 for a NULL handle, the C ws ? ws->fd : -1. The C
 * lg1xx_winsys_get_fd returns the same ws->fd without the NULL guard, so this
 * one entry covers both. */
int lg1xx_rs_device_fd(const lg1xx_rs_device *dev);

/* Return the device info, mirroring the C lg1xx_winsys_get_device_info
 * (lg1xx_winsys.c:497). The pointer is owned by the device and valid while the
 * device handle it came from is valid, the C returns &ws->info. */
const struct lg1xx_rs_device_info *lg1xx_rs_device_info(const lg1xx_rs_device *dev);

/* Destroy the device, mirroring the C lg1xx_winsys_destroy (lg1xx_winsys.c:466).
 * A NULL handle is a no-op. Each BO retains its device. The last release
 * dumps wait traces and releases the VA manager and private fd. A concurrent
 * file comparison can keep the fd open until the comparison ends. */
void lg1xx_rs_device_destroy(lg1xx_rs_device *dev);

/* Reserve a VMID for the device, mirroring the C lg1xx_winsys_reserve_vmid
 * (lg1xx_winsys.c:503). Fires the VM RESERVE_VMID ioctl over the device fd.
 * Returns 0 on success and -1 on failure, the C ioctl failure return. */
int lg1xx_rs_device_reserve_vmid(const lg1xx_rs_device *dev);

/* Return a reserved VMID for the device, mirroring the C
 * lg1xx_winsys_unreserve_vmid (lg1xx_winsys.c:521). Fires the VM
 * UNRESERVE_VMID ioctl, the VMID leak fix that does not depend on fd-close
 * timing. */
void lg1xx_rs_device_unreserve_vmid(const lg1xx_rs_device *dev);

/* Allocate a GPU virtual address for the device, mirroring the C
 * lg1xx_winsys_va_alloc (lg1xx_winsys.c:1731). A NULL handle returns 0, the C
 * !ws arm. Allocates an aligned range from the interval VA manager, returning
 * 0 when the window is exhausted. */
uint64_t lg1xx_rs_device_va_alloc(const lg1xx_rs_device *dev, uint64_t size);

/* Reserve a fixed GPU virtual address range for the device, mirroring the C
 * lg1xx_winsys_va_reserve (lg1xx_winsys.c:1743). A NULL handle returns 0, the C
 * !ws arm. Reserves the fixed range, returning va on success and 0 when it is
 * unaligned, out of bounds, overlapping or in the hole. */
uint64_t lg1xx_rs_device_va_reserve(const lg1xx_rs_device *dev, uint64_t va,
                                    uint64_t size);

/* Wrap the device's last successful submit as a fence, mirroring the C
 * lg1xx_winsys_last_submit_fence (lg1xx_winsys.c:1367). A NULL handle returns
 * NULL, the C !ws arm, and a device with no submit recorded returns NULL, the C
 * seq == 0 arm (:1382). The returned fence owns the device, the C f->ws = ws. */
lg1xx_rs_fence *lg1xx_rs_device_last_submit_fence(const lg1xx_rs_device *dev);

/* Export an already-signalled sync_file for the device, mirroring the C
 * lg1xx_winsys_export_signalled_sync_file (lg1xx_winsys.c:1494). Mints a
 * SIGNALED syncobj, exports it as a true sync_file fd and destroys it. A NULL
 * handle returns -1, the C !ws arm. The fd is importable as a kernel fence. */
int lg1xx_rs_device_export_signalled_sync_file(const lg1xx_rs_device *dev);

/* Create a drm_syncobj for the device, mirroring the C lg1xx_syncobj_create
 * (lg1xx_winsys.c:1559). Fires the DRM core SYNCOBJ_CREATE ioctl, flags may carry
 * DRM_SYNCOBJ_CREATE_SIGNALED. A NULL handle returns -1, the C !ws arm. */
int lg1xx_rs_device_syncobj_create(const lg1xx_rs_device *dev, uint32_t flags);

/* Destroy a drm_syncobj handle for the device, mirroring the C
 * lg1xx_syncobj_destroy (lg1xx_winsys.c:1578). A NULL or zero handle is a no-op,
 * the C !ws || !handle arm. */
void lg1xx_rs_device_syncobj_destroy(const lg1xx_rs_device *dev, uint32_t handle);

/* Import a sync_file fd into a drm_syncobj handle for the device, mirroring the C
 * lg1xx_syncobj_import_sync_file (lg1xx_winsys.c:1590). A NULL handle or a
 * negative fd returns -1, the C !ws || sync_file_fd < 0 arm. */
int lg1xx_rs_device_syncobj_import_sync_file(const lg1xx_rs_device *dev,
                                             int sync_file_fd);

/* Export a drm_syncobj handle as a sync_file fd for the device, mirroring the C
 * lg1xx_syncobj_export_sync_file (lg1xx_winsys.c:1611). A NULL or zero handle
 * returns -1, the C !ws || !handle arm. */
int lg1xx_rs_device_syncobj_export_sync_file(const lg1xx_rs_device *dev,
                                             uint32_t handle);

/* Create a buffer object, mirroring the C lg1xx_bo_create (lg1xx_winsys.c:551).
 * Fires the GEM create ioctl over the device fd. A zero alignment defaults to
 * 16 KiB. Returns the BO handle, or NULL when the create fails, matching the C
 * NULL return from the create failure (:579). */
lg1xx_rs_bo *lg1xx_rs_bo_create(const lg1xx_rs_device *dev, uint64_t size,
                                uint64_t alignment, uint64_t domains,
                                uint64_t flags);

/* Destroy a buffer object, mirroring the C lg1xx_bo_destroy
 * (lg1xx_winsys.c:587). A NULL handle is a no-op, the C if (!bo) return.
 * The last reference releases this BO's GPU VA and CPU mapping.
 * Only the last BO for a handle in its table closes it. Linux x86_64 and
 * LoongArch64 share a table per open DRM file within the winsys. Other
 * targets keep a table per device. */
void lg1xx_rs_bo_destroy(lg1xx_rs_bo *bo);

/* Move a BO reference into a slot, mirroring the C lg1xx_bo_reference
 * (lg1xx_winsys.c:613). Returns early when the slot already holds src, the C
 * old == src arm (:617), else stores src and releases the old, the C refcnt
 * dance. */
void lg1xx_rs_bo_reference(lg1xx_rs_bo **dst, lg1xx_rs_bo *src);

/* Wrap an already-valid GEM handle as a buffer object, mirroring the C
 * lg1xx_bo_from_handle (lg1xx_winsys.c:970). No GEM create, the size and VA
 * start at zero and the BO starts unmapped. Keep the GEM handle live on dev
 * through the call. The returned BO takes over closing it. */
lg1xx_rs_bo *lg1xx_rs_bo_from_handle(const lg1xx_rs_device *dev,
                                     uint32_t handle);

/* Return a buffer object's GEM handle, mirroring the C lg1xx_bo_handle
 * (lg1xx_winsys.c:630). */
uint32_t lg1xx_rs_bo_handle(const lg1xx_rs_bo *bo);

/* Return a buffer object's size in bytes, mirroring the C lg1xx_bo_size
 * (lg1xx_winsys.c:636). */
uint64_t lg1xx_rs_bo_size(const lg1xx_rs_bo *bo);

/* Return the device a buffer object lives on, mirroring the C lg1xx_bo_winsys
 * (lg1xx_winsys.c:642). The pointer is a borrowed device handle (see the top
 * of this header). */
const lg1xx_rs_device *lg1xx_rs_bo_winsys(const lg1xx_rs_bo *bo);

/* Return a buffer object's GPU VA, mirroring the C lg1xx_bo_va
 * (lg1xx_winsys.c:809). A NULL handle returns 0, the C NULL arm. */
uint64_t lg1xx_rs_bo_va(const lg1xx_rs_bo *bo);

/* Map a buffer object into the CPU address space, mirroring the C
 * lg1xx_bo_map (lg1xx_winsys.c:648). A zero size returns MAP_FAILED before
 * any ioctl or retry. Otherwise returns the cached mapping when set, else
 * fires the GEM_MMAP ioctl and mmaps the region over the device fd, caching it,
 * and returns MAP_FAILED after the bounded S4 retries (:695). The C carries no
 * NULL-handle guard, so the handle must be valid. The BO caches the mapping,
 * released with lg1xx_rs_bo_unmap or lg1xx_rs_bo_destroy. */
void *lg1xx_rs_bo_map(const lg1xx_rs_bo *bo);

/* Map a buffer object into the CPU address space without caching, mirroring the
 * C lg1xx_bo_map_fresh (lg1xx_winsys.c:699). A NULL handle returns MAP_FAILED,
 * the C !bo arm (:705). A zero size also returns MAP_FAILED before any ioctl.
 * Otherwise fires the GEM_MMAP ioctl and mmaps a fresh
 * region, returning MAP_FAILED on either failure (:712, :720). The caller owns
 * the returned mapping and releases it with munmap, the C contract, so the Rust
 * CpuMap Drop is prevented to avoid a double munmap. */
void *lg1xx_rs_bo_map_fresh(const lg1xx_rs_bo *bo);

/* Release a buffer object's cached CPU mapping, mirroring the C
 * lg1xx_bo_unmap (lg1xx_winsys.c:724). Munmaps the cached region and resets it,
 * an unmapped BO a no-op (:726). The C carries no NULL-handle guard, so the
 * handle must be valid. */
void lg1xx_rs_bo_unmap(const lg1xx_rs_bo *bo);

/* Map a buffer object into the GPU virtual address space, mirroring the C
 * lg1xx_bo_va_map (lg1xx_winsys.c:733). Fires the GEM_VA map ioctl over the
 * device fd, records the VA on the BO on success (:757) and returns it, or 0 on
 * failure after an fprintf (:754). The C carries no NULL-handle guard, so the
 * handle must be valid. */
uint64_t lg1xx_rs_bo_va_map(lg1xx_rs_bo *bo, uint64_t va_address,
                            uint64_t offset_in_bo, uint64_t map_size,
                            uint32_t flags);

/* Unmap a buffer object from the GPU virtual address space, mirroring the C
 * lg1xx_bo_va_unmap (lg1xx_winsys.c:762). A zero va_address is a no-op, the C
 * !va_address arm (:766). Otherwise fires the GEM_VA unmap ioctl, returns the
 * interval to the VA manager under the knob and clears the BO VA when it
 * matches. The C carries no NULL-handle guard on the BO, so it must be valid. */
void lg1xx_rs_bo_va_unmap(lg1xx_rs_bo *bo, uint64_t va_address);

/* Wait for the GPU to finish writing a buffer object, mirroring the C
 * lg1xx_bo_wait_idle (lg1xx_winsys.c:815). A zero timeout defaults to three
 * seconds from now (:823). Fires the GEM_WAIT_IDLE ioctl and returns -errno on
 * failure (:830) or the out status (:837). The C carries no NULL-handle guard,
 * so the handle must be valid. */
int lg1xx_rs_bo_wait_idle(const lg1xx_rs_bo *bo, uint64_t timeout_ns);

/* Set BO metadata as in lg1xx_winsys.c:849. Returns -EINVAL for a NULL
 * handle, sizes over 256 bytes or a positive size with NULL data. For a
 * valid positive size, keep size_metadata bytes readable and unchanged
 * during the call. Returns 0 on success or -errno on ioctl failure. */
int lg1xx_rs_bo_set_metadata_full(const lg1xx_rs_bo *bo, uint64_t flags,
                                  uint64_t tiling_info, uint32_t size_metadata,
                                  const uint32_t *umd_metadata);

/* Set a buffer object's tiling metadata, mirroring the C lg1xx_bo_set_metadata
 * (lg1xx_winsys.c:883). Delegates to lg1xx_rs_bo_set_metadata_full with zero
 * flags, a zero size and a null metadata. A NULL handle returns -EINVAL, the C
 * reaching it through the delegated full setter's guard (:856). */
int lg1xx_rs_bo_set_metadata(const lg1xx_rs_bo *bo, uint64_t tiling_info);

/* Export a buffer object as a dmabuf fd, mirroring the C lg1xx_bo_export_fd
 * (lg1xx_winsys.c:891). A NULL handle returns -1, the C !bo || !bo->ws ||
 * !bo->handle arm (:896). Otherwise fires the core PRIME_HANDLE_TO_FD ioctl with
 * DRM_CLOEXEC and returns -1 on failure (:908) or the fd (:911). The caller
 * owns the returned fd and closes it. */
int lg1xx_rs_bo_export_fd(const lg1xx_rs_bo *bo);

/* Import a dmabuf fd as a buffer object, mirroring the C lg1xx_bo_import_fd
 * (lg1xx_winsys.c:915). Fires the core PRIME_FD_TO_HANDLE ioctl over the device
 * fd and returns NULL on failure (:922). Otherwise builds the BO over the
 * device, backfills the size from the creation info under G5 and runs the S4
 * opt-in map probe. The C carries no NULL-handle guard on the winsys, so the
 * device must be valid. Release each returned BO separately, even if
 * the imports share a GEM handle. See lg1xx_rs_bo_destroy for ownership. */
lg1xx_rs_bo *lg1xx_rs_bo_import_fd(const lg1xx_rs_device *dev, int fd);

/* Mirror of the C struct lg1xx_bo_info (lg1xx_winsys.h:192): the creation info
 * of a BO returned by lg1xx_rs_bo_query_info. The field order and types follow
 * the C, the four uint64_t fields as uint64_t, so the layout matches the Rust
 * BoInfo the lg1xx-winsys crate returns. A layout check in the lg1xx-capi tests
 * pins the two together, the device_info layout-check precedent. */
struct lg1xx_rs_bo_info {
    /* Authoritative allocation size, the value the import backfills. */
    uint64_t size;
    uint64_t alignment;
    uint64_t domains;
    uint64_t flags;
};

/* Query BO creation info (lg1xx_winsys.c:990). A NULL handle or output
 * returns -EINVAL. Writes info only on success. Returns 0 or -errno. */
int lg1xx_rs_bo_query_info(const lg1xx_rs_bo *bo, struct lg1xx_rs_bo_info *info);

/* Read BO tiling flags (lg1xx_winsys.c:1016). A NULL handle or output
 * returns -EINVAL. Writes tiling_info only on success. Returns 0 or -errno. */
int lg1xx_rs_bo_get_tiling(const lg1xx_rs_bo *bo, uint64_t *tiling_info);

/* Create a context, mirroring the C lg1xx_ctx_create (lg1xx_winsys.c:1082).
 * Allocates the kernel context with CTX(ALLOC_CTX) at normal priority, then
 * builds the shared fence BO and the two ring BOs. Returns the context handle,
 * or NULL when the alloc fails, matching the C NULL return (:1100). */
lg1xx_rs_ctx *lg1xx_rs_ctx_create(const lg1xx_rs_device *dev, bool skip_fixed_va);

/* Destroy a context, mirroring the C lg1xx_ctx_destroy (lg1xx_winsys.c:1160).
 * A NULL handle is a no-op, the C if (!ctx) return. Releases the Arc reference
 * the create stored, and at a zero strong count runs the Rust Ctx Drop: the
 * CTX free, the shared bo-list destroy, the global BO releases and the ring VA
 * reservations returned. A Cs or Submit still holding a clone keeps the Ctx
 * alive past this release. */
void lg1xx_rs_ctx_destroy(lg1xx_rs_ctx *ctx);

/* Return a context's kernel id, mirroring the C lg1xx_ctx_id
 * (lg1xx_winsys.c:1207). */
uint32_t lg1xx_rs_ctx_id(const lg1xx_rs_ctx *ctx);

/* Return the device a context lives on, mirroring the C lg1xx_ctx_winsys
 * (lg1xx_winsys.c:1213). The pointer is a borrowed device handle (see the top
 * of this header). */
const lg1xx_rs_device *lg1xx_rs_ctx_winsys(const lg1xx_rs_ctx *ctx);

/* Register a buffer object into a context's shared bo-list set, mirroring the C
 * lg1xx_ctx_bo_list_add (lg1xx_winsys.c:1220). A NULL ctx or bo is a no-op, the
 * C if (!ctx || !bo) return. Dedups by BO identity, caps at LG1XX_CTX_MAX_BOS
 * and increments the BO refcnt, the Arc clone. */
void lg1xx_rs_ctx_bo_list_add(lg1xx_rs_ctx *ctx, lg1xx_rs_bo *bo);

/* Create a context's shared bo-list, mirroring the C lg1xx_ctx_bo_list_create
 * (lg1xx_winsys.c:1316). A NULL handle returns 0, the C !ctx arm. Returns the
 * existing handle when one is set, else builds the shared bo-list from the ring
 * and fence BOs and the registered global BOs and CREATEs it once. */
uint32_t lg1xx_rs_ctx_bo_list_create(lg1xx_rs_ctx *ctx);

/* Fence creation, last-submit lookup and assignment to a new slot each
 * give the caller one reference on a non-NULL result. Serialize calls on
 * the same fence or slot. Release each reference once by destroying it or
 * replacing the slot. */

/* Create a GFX fence for seq. A NULL context gives it no device and
 * context ID zero (lg1xx_winsys.c:1353). Allocation failure aborts. */
lg1xx_rs_fence *lg1xx_rs_fence_create(const lg1xx_rs_ctx *ctx, uint64_t seq);

/* Destroy a fence, mirroring the C lg1xx_fence_destroy (lg1xx_winsys.c:1406).
 * A NULL handle is a no-op, the C if (!fence) return. Releases the Arc
 * reference, and at a zero strong count frees the allocation, the C --refcnt
 * and FREE. */
void lg1xx_rs_fence_destroy(lg1xx_rs_fence *fence);

/* Retain src in the writable slot and release the old reference.
 * NULL clears the slot. Self-assignment leaves it unchanged
 * (lg1xx_winsys.c:1423). */
void lg1xx_rs_fence_reference(lg1xx_rs_fence **dst, lg1xx_rs_fence *src);

/* Set the ring for all references to this fence. NULL is a no-op
 * (lg1xx_winsys.c:1399). */
void lg1xx_rs_fence_set_ip_type(lg1xx_rs_fence *fence, uint32_t ip_type);

/* NULL and sequence zero count as successful waits without an ioctl
 * (lg1xx_winsys.c:1443). A nonzero sequence without a device returns
 * false. Zero defaults to three seconds from now. Finite nonzero timeouts
 * are absolute CLOCK_MONOTONIC deadlines in nanoseconds. The kernel treats
 * values with bit 63 set as infinite (gsgpu_gem.c:447-458). */
bool lg1xx_rs_fence_wait(const lg1xx_rs_fence *fence, uint64_t timeout_ns);

/* Return the submission sequence a fence wraps, mirroring the C
 * lg1xx_fence_get_seq (lg1xx_winsys.c:1476). A NULL handle returns 0, the C
 * fence ? fence->seq : 0 arm. Zero means already signalled. */
uint64_t lg1xx_rs_fence_get_seq(const lg1xx_rs_fence *fence);

/* Export a fence as a sync_file fd, mirroring the C lg1xx_fence_export_sync_file
 * (lg1xx_winsys.c:1519). A seq of zero is already signalled and exports through
 * the signalled sync-file path, a seq of one or more goes through the gsgpu
 * FENCE_TO_HANDLE ioctl. NULL or a fence without a device returns -1
 * even for sequence zero (lg1xx_winsys.c:1524). */
int lg1xx_rs_fence_export_sync_file(const lg1xx_rs_fence *fence);

/* Export a fence as a drm_syncobj handle, mirroring the C
 * lg1xx_fence_export_syncobj (lg1xx_winsys.c:1633). A seq of zero mints a
 * SIGNALED syncobj, a seq of one or more goes through the gsgpu FENCE_TO_HANDLE
 * ioctl. NULL or a fence without a device returns -1 even for sequence
 * zero (lg1xx_winsys.c:1638). */
int lg1xx_rs_fence_export_syncobj(const lg1xx_rs_fence *fence);

/* Export a fence as a syncobj fd, mirroring the C lg1xx_fence_export_syncobj_fd
 * (lg1xx_winsys.c:1665). A seq of zero mints a SIGNALED syncobj and exports it as
 * a sync_file fd, a seq of one or more goes through the gsgpu FENCE_TO_HANDLE
 * ioctl. NULL or a fence without a device returns -1 even for sequence
 * zero (lg1xx_winsys.c:1670). */
int lg1xx_rs_fence_export_syncobj_fd(const lg1xx_rs_fence *fence);

/* Create a command stream, mirroring the C lg1xx_cs_create
 * (lg1xx_winsys.c:1751). Allocates the cs, points its index buffer and VA at
 * the context GFX ring BO, maps it and memsets LG1XX_RING_SIZE over the map.
 * Returns the cs handle, or NULL when the map fails, the C goto fail at :1771
 * destroying the cs at :1777 and returning NULL at :1778. The C derefs the ctx
 * with no NULL check, so both handles must be valid. From creation through
 * destruction, serialize stream access to both context rings with all other
 * users, including submits and the GPU. Serialize flushes with submissions
 * and BO list changes on the same context across both rings. */
lg1xx_rs_cs *lg1xx_rs_cs_create(const lg1xx_rs_device *dev,
                                const lg1xx_rs_ctx *ctx);

/* Destroy a command stream, mirroring the C lg1xx_cs_destroy
 * (lg1xx_winsys.c:1782). A NULL handle is a no-op, the C if (!cs) return.
 * Reclaims the Box the create stored, releasing each BO it holds, the C BO
 * destroy loop (:1789). The ring and fence BOs are ctx-owned and are not
 * destroyed here. */
void lg1xx_rs_cs_destroy(lg1xx_rs_cs *cs);

/* Append a dword to the command stream's index buffer, mirroring the C
 * lg1xx_cs_add_dword (lg1xx_winsys.c:1798). A NULL handle or a full buffer
 * returns false, the C !cs || ib_dw >= LG1XX_IB_SIZE / 4 guard (:1800). */
bool lg1xx_rs_cs_add_dword(lg1xx_rs_cs *cs, uint32_t dword);

/* Register a buffer object into a command stream's residency list, mirroring
 * the C lg1xx_cs_add_bo (lg1xx_winsys.c:1808). Capped at LG1XX_MAX_BOS, the C
 * num_bos guard (:1810). The C has no NULL guard on either handle, unlike the
 * other CS functions, so both handles must be valid. The BO reference count is
 * the Arc clone, the C bo->refcnt++ (:1814). */
void lg1xx_rs_cs_add_bo(lg1xx_rs_cs *cs, lg1xx_rs_bo *bo);

/* Select the target ring for a command stream, mirroring the C
 * lg1xx_cs_set_ip_type (lg1xx_winsys.c:1818). A NULL handle is a no-op, the C
 * if (!cs) return. Resets the index buffer, reselects the context ring BO by
 * ip type, and re-maps and memsets it only on the map success arm. */
void lg1xx_rs_cs_set_ip_type(lg1xx_rs_cs *cs, uint32_t ip_type);

/* Set a command stream's FENCE chunk offset, mirroring the C
 * lg1xx_cs_set_fence_offset (lg1xx_winsys.c:1839). A NULL handle is a no-op,
 * the C if (cs) guard. Stores the offset. */
void lg1xx_rs_cs_set_fence_offset(lg1xx_rs_cs *cs, uint32_t offset);

/* Set a command stream's IB chunk flags, mirroring the C
 * lg1xx_cs_set_ib_flags (lg1xx_winsys.c:1846). A NULL handle is a no-op, the C
 * if (cs) guard. Stores the flags. */
void lg1xx_rs_cs_set_ib_flags(lg1xx_rs_cs *cs, uint32_t flags);

/* Flush a command stream, mirroring the C lg1xx_cs_flush
 * (lg1xx_winsys.c:2003). A NULL handle returns 0, the C !cs arm. Runs the
 * submit core over the command stream passing the ring BO CPU mapping as the
 * index buffer, then resets the index buffer to zero. Returns the fence seq. */
uint64_t lg1xx_rs_cs_flush(lg1xx_rs_cs *cs);

/* Return the dwords a command stream has used, mirroring the C
 * lg1xx_cs_used_dw (lg1xx_winsys.c:1853). A NULL handle returns 0, the C
 * ternary arm. */
uint32_t lg1xx_rs_cs_used_dw(const lg1xx_rs_cs *cs);

/* Read a command stream's fence value, mirroring the C lg1xx_cs_read_fence
 * (lg1xx_winsys.c:1859). A NULL handle, ctx or fence BO returns 0, the C
 * !cs || !cs->ctx || !cs->ctx->fence_bo guard (:1863), the latter two
 * collapsing on the owned Arc fields. Maps the context fence BO and reads the
 * u64 value. */
uint64_t lg1xx_rs_cs_read_fence(const lg1xx_rs_cs *cs);

/* Mirror of the C struct lg1xx_submit_sync (lg1xx_winsys.h:392): the per-submit
 * syncobj dependencies, a pointer and a count per array. The layout matches the
 * Rust SubmitSyncC the lg1xx-capi crate converts into the SubmitSync slices, the
 * C unsigned counts are the uint32_t on the supported targets. A layout check in
 * the lg1xx-capi tests pins the two together, the device_info layout-check
 * precedent. */
struct lg1xx_rs_submit_sync {
    const uint32_t *syncobj_in;
    uint32_t num_syncobj_in;
    const uint32_t *syncobj_out;
    uint32_t num_syncobj_out;
};

/* Pass NULL or a live context (lg1xx_winsys.c:2038). A NULL context
 * yields a non-NULL handle without a context. Otherwise the handle holds
 * a context reference. Release either handle exactly once with destroy.
 * Allocation failure aborts where C returns NULL. */
lg1xx_rs_submit *lg1xx_rs_submit_create(const lg1xx_rs_ctx *ctx);

/* Destroy a submit container. No other access may overlap destruction.
 * NULL is a no-op like FREE(submit) in lg1xx_winsys.c:2045. */
void lg1xx_rs_submit_destroy(lg1xx_rs_submit *submit);

/* For gfx, gfx_sync and xdma, pass NULL or a live handle with exclusive
 * access, even without a context. A NULL handle or context returns zero
 * before reading ib, bos or sync (lg1xx_winsys.c:2056). Otherwise, if
 * num_bos is positive, bos must address num_bos readable pointers. NULL entries are
 * skipped. All other entries must be live BO handles. Serialize submissions,
 * flushes and BO list changes on the same context across both rings until
 * each call returns. Serialize ring access with all other users, including
 * command streams and the GPU. Wait for GPU completion before reusing a ring.
 * The GPU may fetch the IB after ioctl return (lg1xx_winsys.c:1992-1996).
 * An empty IB may be NULL. A nonempty NULL IB
 * or an IB larger than the ring returns zero. Otherwise ib must be readable
 * for num_dw dwords during the call. */

/* Submit a pre-built IB on the GFX ring, mirroring the C lg1xx_submit_gfx
 * (lg1xx_winsys.c:2066). Runs the submit core on the context with the ring BO
 * and the per-submit residency list, fence chunk offset 0. Returns the seq. */
uint64_t lg1xx_rs_submit_gfx(lg1xx_rs_submit *submit, const uint32_t *ib,
                             uint32_t num_dw, lg1xx_rs_bo *const *bos,
                             uint32_t num_bos);

/* Submit a pre-built IB on the GFX ring with sync chunks, mirroring the C
 * lg1xx_submit_gfx_sync (lg1xx_winsys.c:2075). With a context, supply NULL
 * or a readable sync descriptor. Each nonempty array must contain its stated
 * count of aligned, initialized uint32_t values in one allocation. Keep them
 * readable and unmodified for the whole call. They must not overlap the
 * region written to the ring. */
uint64_t lg1xx_rs_submit_gfx_sync(lg1xx_rs_submit *submit, const uint32_t *ib,
                                  uint32_t num_dw, lg1xx_rs_bo *const *bos,
                                  uint32_t num_bos,
                                  const struct lg1xx_rs_submit_sync *sync);

/* Submit a pre-built IB on the XDMA ring, mirroring the C lg1xx_submit_xdma
 * (lg1xx_winsys.c:2085). Targets the DMA ring BO and the fence chunk offset 16,
 * the M0b XDMA CS#1 recipe. */
uint64_t lg1xx_rs_submit_xdma(lg1xx_rs_submit *submit, const uint32_t *ib,
                              uint32_t num_dw, lg1xx_rs_bo *const *bos,
                              uint32_t num_bos);

/* For both readers, supply NULL or a live handle with no concurrent mutation
 * or destruction. A NULL handle or context returns zero.
 * Read u32 word 16 for DMA and word 0 otherwise. A failed map returns zero
 * (lg1xx_winsys.c:2098-2106). */
uint64_t lg1xx_rs_submit_read_fence(const lg1xx_rs_submit *submit,
                                    uint32_t ip_type);

/* Return the last submission sequence (lg1xx_winsys.c:2112). */
uint64_t lg1xx_rs_submit_last_seq(const lg1xx_rs_submit *submit);

/* Return the read-wait deadline, mirroring the C lg1xx_read_wait_deadline_ns
 * (lg1xx_winsys.c:103). Reads LG1XX_READ_WAIT_MS per call and returns the
 * deadline now_ns() + ms milliseconds, defaulting 3000 ms for an unset or empty
 * value (:106). The readback path feeds this to lg1xx_rs_fence_wait and the
 * read path to lg1xx_rs_bo_wait_idle. */
uint64_t lg1xx_rs_read_wait_deadline_ns(void);

/* The pipe_resource size fields and the block values of its format, from
 * util_format_get_blockwidth, util_format_get_blockheight and
 * util_format_get_blocksize. target is an enum pipe_texture_target value. */
struct lg1xx_rs_resource_layout {
   uint32_t width0;
   uint32_t height0;
   uint16_t depth0;
   uint16_t array_size;
   uint32_t target;
   uint32_t block_width;
   uint32_t block_height;
   uint32_t block_size;
};

/* Return the byte offset of a mip level, mirroring the C
 * lg1xx_resource_level_offset (lg1xx_surface.h:34). NULL returns zero. */
uint64_t
lg1xx_rs_resource_level_offset(const struct lg1xx_rs_resource_layout *layout,
                               uint32_t level);

/* Return the byte stride of one layer of a mip level, mirroring the C
 * lg1xx_resource_level_layer_stride (lg1xx_surface.h:62). NULL returns zero. */
uint64_t
lg1xx_rs_resource_level_layer_stride(const struct lg1xx_rs_resource_layout *layout,
                                     uint32_t level);

/* Clear a depth-stencil region, mirroring the C lg1xx_clear_zs_region_strided
 * (lg1xx_surface.h:125). map holds map_size initialized bytes that no other CPU
 * code accesses during the call. A row that does not fit in them is skipped. A
 * NULL map or layout, or a map_size above INT64_MAX, does nothing. */
void
lg1xx_rs_clear_zs_region_strided(uint8_t *map, uint64_t map_size,
                                 const struct lg1xx_rs_resource_layout *layout,
                                 uint32_t format, uint32_t level,
                                 uint32_t first_layer, uint32_t last_layer,
                                 uint32_t clear_flags, double depth, uint32_t stencil,
                                 uint32_t dstx, uint32_t dsty,
                                 uint32_t width, uint32_t height,
                                 uint32_t stride_override,
                                 uint64_t layer_stride_override);

/* Read or write the texel at a byte offset of the caller's map as RGBA8. */
typedef void (*lg1xx_rs_texel_read)(void *data, uint64_t offset, uint8_t texel[4]);
typedef void (*lg1xx_rs_texel_write)(void *data, uint64_t offset, const uint8_t texel[4]);

/* Downscale one layer into the next mip level, mirroring the C
 * lg1xx_mip_generate_layer (lg1xx_surface.h:76), with byte offsets into one map,
 * for a format with a block of one pixel. read and write get data and the offset of
 * a texel whose block_size bytes end within map_size. Other texels are neither read
 * nor written. A NULL read or write does nothing. */
void
lg1xx_rs_mip_generate_layer(uint64_t map_size, uint32_t block_size,
                            uint64_t src_offset, uint32_t src_stride,
                            uint32_t sw, uint32_t sh,
                            uint64_t dst_offset, uint32_t dst_stride,
                            uint32_t dw, uint32_t dh,
                            lg1xx_rs_texel_read read, lg1xx_rs_texel_write write,
                            void *data);

/* format is an enum pipe_format value. */
bool lg1xx_rs_texture_format_mapped(uint32_t format);

/* Return a static string, never NULL. */
const char *lg1xx_rs_texture_format_spec_note(uint32_t format);

/* A format without a verified mapping, or a NULL pointer, writes neither value.
 * Each pointer is NULL or points to an initialized uint32_t. The two must not
 * overlap. */
void lg1xx_rs_texture_image_format(uint32_t format, uint32_t *data_format,
                                   uint32_t *num_format);
uint32_t lg1xx_rs_texture_srd_format(uint32_t format);
uint32_t lg1xx_rs_texture_wrap(uint32_t wrap);
uint32_t lg1xx_rs_texture_filter(uint32_t min_img_filter);

/* first and last are the levels of the view. resource_last is the last level of
 * its texture, or UINT8_MAX for a view without one. */
uint32_t lg1xx_rs_texture_last_level(uint8_t first, uint8_t last,
                                     uint8_t resource_last);
uint32_t lg1xx_rs_texture_mip_filter_word2(uint32_t mip_filter);
uint32_t lg1xx_rs_texture_xy_filter_word2(uint32_t mag, uint32_t min);
uint32_t lg1xx_rs_texture_pow2_pad(uint8_t resource_last);

/* The counts and the verdict of one readback scan. nsent and covered are 0
 * without a sentinel. */
struct lg1xx_rs_cb_scan {
   uint32_t nonzero;
   uint32_t nsent;
   uint32_t covered;
   bool settled;
};

/* The rule of the readback and draw packet options. option is NULL or a
 * NUL-terminated string. NULL is off. */
bool lg1xx_rs_cb_gate_on(const char *option);

/* Parse a decimal or 0x hexadecimal dword. An invalid text or a NULL pointer
 * returns false and leaves *value alone. *value may be uninitialized. */
bool lg1xx_rs_cb_read_parse_dw(const char *text, uint32_t *value);

/* Scan count dwords once. words is NULL or valid for count dwords. The GPU may
 * write them during the call, no CPU thread may. NULL returns zeros. */
struct lg1xx_rs_cb_scan lg1xx_rs_cb_scan(const uint32_t *words, uint32_t count,
                                         bool use_sentinel, uint32_t sentinel);

/* The arena entries write inside the first map_size bytes of map and skip a block
 * that does not fit. map is NULL or valid for map_size initialized bytes, which no
 * other CPU code accesses during the call. NULL writes nothing. Offsets are
 * multiples of 4. */

/* Copy code_size bytes, a multiple of 4, and return va + offset. A shader that does
 * not fit is not written, the address is still returned. code is NULL or valid for
 * code_size bytes. NULL copies nothing. */
uint64_t lg1xx_rs_arena_write_shader(uint32_t *map, uint64_t map_size, uint64_t va,
                                     uint64_t offset, const uint32_t *code,
                                     uint32_t code_size);
void lg1xx_rs_arena_write_shader_desc(uint32_t *map, uint64_t map_size, uint64_t offset,
                                      uint64_t target_va, uint32_t rsrc1, uint32_t rsrc2);

/* A va of 0 does nothing. */
void lg1xx_rs_arena_rebase_imported(uint32_t *map, uint64_t map_size, uint64_t va);

/* Each array is NULL or holds at least min(count, 8) initialized entries. NULL
 * writes nothing. allattr_chain comes from lg1xx_rs_vs_srd_allattr_chain. */
void lg1xx_rs_arena_write_vbo_descs(uint32_t *map, uint64_t map_size,
                                    const uint64_t *base_va, const uint32_t *stride,
                                    const uint32_t *num_records, const uint32_t *format,
                                    uint32_t count, bool allattr_chain);

/* The values of LG1XX_VS_SRD_SGPR_ALLATTR, LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY and
 * LG1XX_VS_SRD_ALLATTR_SGPR_ONLY, each NULL or a NUL-terminated string. */
bool lg1xx_rs_vs_srd_allattr_chain(const char *all, const char *chain_only,
                                   const char *sgpr_only);

/* The fields of struct lg1xx_draw1_params, with the base_va and the srd_format of
 * its zbuf in place of the pointer. A zbuf_va of 0 means no depth surface. */
struct lg1xx_rs_draw1_params {
   float clear_r;
   float clear_g;
   float clear_b;
   float clear_a;
   uint64_t cb_va;
   uint64_t vs_va;
   uint64_t fs_va;
   uint64_t arena_va;
   uint32_t cb_width;
   uint32_t cb_height;
   uint32_t cb_pitch;
   uint32_t is_offscreen;
   uint64_t zbuf_va;
   uint32_t zbuf_srd_format;
   uint16_t scissor_min_x;
   uint16_t scissor_max_x;
   uint16_t scissor_min_y;
   uint16_t scissor_max_y;
   uint8_t scissor_enable;
   uint32_t cb_srd_format;
};

/* The results of lg1xx_rb_swap_fix and lg1xx_pitch_unify_enabled, and the options
 * LG1XX_CLEAR_DBCTRL, LG1XX_PAD_256, LG1XX_PACK_WH_LEGACY, LG1XX_CB_GEOM_HW49 and
 * LG1XX_PITCH_MIN64. */
struct lg1xx_rs_draw1_gates {
   uint32_t rb_swap_fix;
   bool clear_dbctrl;
   bool pad_256;
   bool pack_wh_legacy;
   bool cb_geom_hw49;
   bool pitch_unify;
   bool pitch_min64;
};

/* slots, or draw2, is NULL or the 128 dwords of a struct lg1xx_draw_state. init,
 * build_draw1, set_draw1 and build_draw2_tex write all of them. The other entries
 * need them initialized. A NULL pointer writes nothing. */
void lg1xx_rs_draw_state_init(uint32_t *slots);

/* clear_ia_bit22 is the option LG1XX_TEST_CLEAR_IA_BIT22. It changes nothing. */
void lg1xx_rs_draw_state_set_initiator(uint32_t *slots, uint32_t prim,
                                       uint32_t num_attrs, uint32_t varying,
                                       bool clear_ia_bit22);
void lg1xx_rs_draw_state_set_vertex_count(uint32_t *slots, uint32_t n);

/* A lo_slot above 126 writes nothing. */
void lg1xx_rs_draw_state_set_va(uint32_t *slots, uint32_t lo_slot, uint64_t va);
void lg1xx_rs_draw_state_set_desc_table(uint32_t *slots, uint64_t arena_va);
void lg1xx_rs_draw_state_set_event_va(uint32_t *slots, uint64_t va1, uint64_t va2);
void lg1xx_rs_draw_state_set_x11_patches(uint32_t *slots, uint64_t cb_va);
void lg1xx_rs_draw_state_build_draw1(uint32_t *slots,
                                     const struct lg1xx_rs_draw1_params *params,
                                     const struct lg1xx_rs_draw1_gates *gates);
void lg1xx_rs_draw_state_set_draw1(uint32_t *slots, uint64_t arena_va,
                                   uint64_t event1_va, uint64_t event2_va,
                                   uint64_t cb_va,
                                   const struct lg1xx_rs_draw1_gates *gates);

/* rb_swap_fix is the result of lg1xx_rb_swap_fix. */
void lg1xx_rs_draw_state_build_draw2_tex(uint32_t *slots, uint64_t cb_va,
                                         uint64_t vs_va, uint64_t fs_va,
                                         uint64_t arena_va, uint32_t vertex_count,
                                         uint32_t rb_swap_fix);

/* The emit entries return the number of dwords they write, 130, 144, 272 and 272.
 * A smaller max_dw or a NULL pointer writes nothing and returns 0. out holds max_dw
 * dwords, which may be uninitialized and must not overlap an input. */
uint32_t lg1xx_rs_draw_state_emit(const uint32_t *slots, uint32_t *out, uint32_t max_dw);
uint32_t lg1xx_rs_draw_state_emit_ib(const uint32_t *slots, uint32_t *out,
                                     uint32_t max_dw);
uint32_t lg1xx_rs_draw_state_emit_ib_dual(const uint32_t *draw2, uint64_t arena_va,
                                          uint64_t event1_va, uint64_t event2_va,
                                          uint64_t cb_va, uint32_t *out,
                                          uint32_t max_dw,
                                          const struct lg1xx_rs_draw1_gates *gates);
uint32_t lg1xx_rs_draw_state_emit_ib_dual_tex(const uint32_t *draw2,
                                              const struct lg1xx_rs_draw1_params *draw1,
                                              uint32_t *out, uint32_t max_dw,
                                              const struct lg1xx_rs_draw1_gates *gates);

/* The structs of lg1xx_state_map.h that the state map entries read or write as they
 * are. */
struct lg1xx_map_input;
struct lg1xx_pipe_blend;
struct lg1xx_pipe_clear;
struct lg1xx_pipe_const;
struct lg1xx_pipe_depth_stencil;
struct lg1xx_pipe_fb_cbuf;
struct lg1xx_pipe_fb_zbuf;
struct lg1xx_pipe_rasterizer;
struct lg1xx_pipe_vbo;
struct lg1xx_pipe_viewport;

/* LG1XX_SRD_PITCH_POW2, LG1XX_PITCH_UNIFY, LG1XX_PITCH_MIN64, LG1XX_SRD_PITCH_ALIGN
 * and LG1XX_PAD_256. */
struct lg1xx_rs_pitch_gates {
   bool srd_pitch_pow2;
   bool pitch_unify;
   bool pitch_min64;
   bool srd_pitch_align;
   bool pad_256;
};

/* LG1XX_TILE_XY_SWAP, LG1XX_TILE_MACRO_SWAP and LG1XX_TILE_PERM_UNIFY. unify is 2
 * for "readback", 3 for "off" and 1 for the rest. */
struct lg1xx_rs_tile_gates {
   bool xy_swap;
   bool macro_swap;
   uint32_t unify;
};

/* The options of lg1xx_state_map_cb_surface and the result of lg1xx_rb_swap_fix. */
struct lg1xx_rs_cb_gates {
   bool pitch_unify;
   bool pitch_min64;
   bool size_derive;
   bool s23_const;
   bool slot_parity;
   bool stride_truth;
   bool pack_wh_legacy;
   bool cb_geom_hw49;
   bool pad_256;
   bool cb_geom_derive;
   bool viewport_derive;
   uint32_t rb_swap_fix;
};

/* The other options of lg1xx_state_map_apply. A test value counts only when its
 * has_ field is set. cb_display_linear is 0 for no value, 2 for a value that starts
 * with '2' and 1 for the rest. */
struct lg1xx_rs_apply_gates {
   bool slot86_reset;
   bool test_slot68_bit11;
   bool spi_input_map;
   bool fs_head_legacy;
   bool fs_head_raise_only;
   bool fs_head_from_carriers;
   bool slot96_from_attrs;
   bool slot32_legacy;
   bool cb_offscreen_surf;
   bool present_linear_cb;
   bool slot21_22_legacy;
   bool test_ia_s45_arena;
   bool rt_num_bits;
   bool clear_ia_bit22;
   bool rt_blend_slots;
   bool rt_cb_srd_slots;
   bool attr_table_on;
   bool attr_table_retired;
   bool has_test_s10;
   bool has_test_slot96_val;
   uint32_t test_s10;
   uint32_t test_slot96_val;
   uint32_t cb_display_linear;
};

/* The state map of lg1xx_state_map.c. The caller reads the options. A NULL output,
 * input or gate pointer writes nothing and returns 0 or false, unless the entry says
 * otherwise. slots is the 128 dwords of a struct lg1xx_draw_state. All entries but apply
 * and apply_clear need them initialized. */

/* base_mask is LG1XX_SRD_BASE_MASK. */
void lg1xx_rs_map_vbo_srd(const struct lg1xx_pipe_vbo *vbo, bool base_mask,
                          uint32_t out[4]);
void lg1xx_rs_map_cb_srd(const struct lg1xx_pipe_fb_cbuf *cb, uint32_t rb_swap_fix,
                         uint32_t out[2]);
void lg1xx_rs_map_zbuf_srd(const struct lg1xx_pipe_fb_zbuf *zb, uint32_t out[2]);
void lg1xx_rs_map_texbuf_srd(uint64_t base_va, uint32_t stride, uint32_t num_records,
                             uint32_t srd_format, bool base_mask, uint32_t out[4]);
void lg1xx_rs_map_sampler_srd(uint32_t wrap_s, uint32_t wrap_t, uint32_t wrap_r,
                              uint32_t filter, uint32_t mip_filter_bits,
                              uint32_t out[4]);
void lg1xx_rs_map_image_srd_ex(uint64_t base_va, uint32_t width, uint32_t height,
                               uint32_t pitch_el, uint32_t data_format,
                               uint32_t num_format, uint32_t last_level,
                               uint32_t dst_sel, uint32_t tiled,
                               const struct lg1xx_rs_pitch_gates *pitch,
                               uint32_t out[8]);
void lg1xx_rs_map_image_srd_pow2pad(uint32_t srd[8], uint32_t pad);

/* base_level is LG1XX_SRD_BASE_LEVEL. */
void lg1xx_rs_map_image_srd_level(uint32_t srd[8], uint32_t first_level,
                                  uint32_t last_level_abs, bool base_level);

uint32_t lg1xx_rs_map_wrap_closed(uint32_t pipe_wrap);
uint32_t lg1xx_rs_map_border_closed(float r, float g, float b, float a);
uint32_t lg1xx_rs_map_dst_sel_closed(uint32_t sel_x, uint32_t sel_y, uint32_t sel_z,
                                     uint32_t sel_w);
void lg1xx_rs_map_image_srd_closed(uint64_t base_va, uint32_t width, uint32_t height,
                                   uint32_t pitch_el, uint32_t dfmt, uint32_t nfmt,
                                   uint32_t closed_res11, uint32_t closed_res12,
                                   uint32_t closed_res0xbc, uint32_t base_level_in,
                                   uint32_t last_level_in, uint32_t sel_x,
                                   uint32_t sel_y, uint32_t sel_z, uint32_t sel_w,
                                   uint32_t mtype, uint32_t out[8]);
void lg1xx_rs_map_sampler_srd_closed(uint32_t wrap_s, uint32_t wrap_t, uint32_t wrap_r,
                                     uint32_t min_linear, uint32_t mag_linear,
                                     uint32_t mip_nonzero, uint32_t max_anisotropy,
                                     uint32_t depth_compare, float min_lod,
                                     float max_lod, float lod_bias, float border_r,
                                     float border_g, float border_b, float border_a,
                                     uint32_t out[4]);

uint32_t lg1xx_rs_map_image_srd_pitch(uint32_t width,
                                      const struct lg1xx_rs_pitch_gates *pitch);

/* pitch_min64 is LG1XX_PITCH_MIN64. */
uint32_t lg1xx_rs_map_pitch_uni_el(uint32_t width, uint32_t stride_bytes,
                                   bool pitch_min64);
uint32_t lg1xx_rs_map_tile_perm(uint32_t x, uint32_t y,
                                const struct lg1xx_rs_tile_gates *tile);
uint32_t lg1xx_rs_map_tile_perm_linear(uint32_t x, uint32_t y,
                                       const struct lg1xx_rs_tile_gates *tile);
uint64_t lg1xx_rs_map_tile_addr(uint32_t x, uint32_t y, uint32_t band_pitch,
                                bool linear_order,
                                const struct lg1xx_rs_tile_gates *tile);

/* Returns false and leaves dst alone when a pixel would come from past src_bytes. The
 * C reads there. src may be a live GPU mapping. dst holds w * h * 4 bytes, may be
 * uninitialized and does not overlap src. */
bool lg1xx_rs_map_detile_rgba8_pitch(const void *src, uint64_t src_bytes, uint32_t w,
                                     uint32_t h, uint32_t pitch_el, void *dst,
                                     const struct lg1xx_rs_tile_gates *tile);

void lg1xx_rs_map_viewport_floats(const struct lg1xx_pipe_viewport *vp,
                                  uint32_t out[4]);

/* A slot above 126 writes nothing. */
void lg1xx_rs_map_set_user_data(uint32_t *slots, uint32_t shader, uint32_t i,
                                uint64_t va);

/* Fills out and returns the number of bytes to copy, buffer_size up to 4096. */
uint32_t lg1xx_rs_map_const_record(struct lg1xx_pipe_const *out, uint64_t dst_va,
                                   uint32_t buffer_size, uint32_t shader);

/* Writes all of slots, which may be uninitialized. Every pointer of in but vbo, scissor
 * and clear, which are not read, is NULL or valid. rt_cbufs holds at least
 * min(rt_num, 8) elements and fs_inputs at least min(num_fs_inputs, 32). */
void lg1xx_rs_map_apply(uint32_t *slots, const struct lg1xx_map_input *in,
                        const struct lg1xx_rs_cb_gates *cb,
                        const struct lg1xx_rs_apply_gates *ap);

/* Writes all of slots, which may be uninitialized. The cbuf and clear of in are each
 * NULL or valid. The other pointers are not read. clear_ia_bit22 is
 * LG1XX_TEST_CLEAR_IA_BIT22. */
void lg1xx_rs_map_apply_clear(uint32_t *slots, const struct lg1xx_map_input *in,
                              const struct lg1xx_rs_cb_gates *cb, bool clear_ia_bit22);

/* A NULL dsa still writes the slots of zbuf. */
void lg1xx_rs_map_apply_dsa(uint32_t *slots, const struct lg1xx_pipe_depth_stencil *dsa,
                            const struct lg1xx_pipe_fb_zbuf *zbuf);
void lg1xx_rs_map_apply_rast(uint32_t *slots, const struct lg1xx_pipe_rasterizer *rast);
void lg1xx_rs_map_apply_blend(uint32_t *slots, const struct lg1xx_pipe_blend *blend);
void lg1xx_rs_map_set_clear_color(uint32_t *slots, const struct lg1xx_pipe_clear *clear);

/* A NULL blend is an identity. */
bool lg1xx_rs_map_blend_is_identity(const struct lg1xx_pipe_blend *blend);

/* legacy is LG1XX_PACK_WH_LEGACY and hw49 is LG1XX_CB_GEOM_HW49. */
uint32_t lg1xx_rs_map_pack_wh(uint32_t width, uint32_t height, bool legacy, bool hw49);
void lg1xx_rs_map_cb_surface(uint32_t *slots, const struct lg1xx_pipe_fb_cbuf *cbuf,
                             const struct lg1xx_rs_cb_gates *cb);
uint32_t lg1xx_rs_map_draw_segment_count(uint32_t num_draws, bool enabled);

#ifdef __cplusplus
}
#endif

#endif /* LG1XX_RS_H */
