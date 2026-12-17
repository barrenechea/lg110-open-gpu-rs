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
//! (`RUST_PORT.md` 6.4). Unit 16a migrates the env parsers to the lg1xx-knobs
//! crate, the single owner of the env rules, and adds the pin test that couples
//! the winsys env reads to the knobs table (`RUST_PORT.md` 6.5).
//! Unit 16d moves the winsys `env_knob_on` to the `lg1xx_knobs::read`
//! production read, adds the `LG1XX_MAP_RETRY` env test and relaxes the pin
//! test to a subset membership check as the table grows to the full matrix
//! (`RUST_PORT.md` 6.5). Unit 16f lands the log sink, the `lg1xx-log` crate the
//! workspace `print_stdout` deny and this crate's `print_stderr` deny route all
//! print output through, and moves the winsys `printf` and `fprintf` diagnostics
//! onto it, the T-WAIT-TRACE timing through the new `wait_trace` module and the
//! `LG1XX_VA_UNMAP_TRACE` unmap-failure trace, closing the P7 diagnostics
//! deferral (`RUST_PORT.md` 6.5).

// A workspace-wide `print_stderr` deny would break `xtask`, which prints build
// output with `eprintln!`, so the deny is crate-level here.
#![deny(clippy::print_stderr)]

pub mod bo;
pub mod cs;
pub mod ctx;
pub mod device;
pub mod fence;
mod ioctl;
pub mod submit;
pub mod vamgr;
mod wait_trace;

#[cfg(test)]
mod tests {
    use lg1xx_knobs::KNOBS;

    /// The winsys env reads are a subset of the knobs table, so a winsys read
    /// added or renamed to a name the table does not list fails here, the pin the
    /// shared-value rule asks for while the consumer migration is still ahead. A
    /// pure drop does not fail, the check is membership and a removed read leaves
    /// the subset intact. The table now lists the compiler-nir knobs too, so the
    /// winsys reads are a strict subset and the check is membership, not equality.
    /// The scan walks the top-level module sources under `src/` with `read_dir`,
    /// the winsys modules being flat, so a new top-level module is scanned
    /// automatically with no list to keep in step, and reads the
    /// env knob names the winsys passes to `env_knob_on` and `var_os`, the two
    /// forms the winsys reads env through. Negative control: adding a winsys read
    /// the table does not list (`env_knob_on("LG1XX_NEW_UNLISTED")`) makes the
    /// membership check fail, and renaming a table row the winsys reads away from
    /// the name the winsys passes fails the same check.
    #[test]
    fn the_winsys_env_reads_are_a_subset_of_the_knobs_table() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sources: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&src_dir).expect("read the winsys src directory") {
            let path = entry.expect("directory entry").path();
            if path.file_name().and_then(|n| n.to_str()) == Some("lib.rs") {
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            sources.push(std::fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!("read the winsys module {}: {error}", path.display())
            }));
        }
        let mut read: Vec<&str> = Vec::new();
        for src in sources.iter().map(String::as_str) {
            for prefix in ["env_knob_on(\"", "var_os(\""] {
                let mut from = 0;
                while let Some(rel) = src[from..].find(prefix) {
                    let start = from + rel + prefix.len();
                    if let Some(end) = src[start..].find('"') {
                        read.push(&src[start..start + end]);
                        from = start + end;
                    } else {
                        break;
                    }
                }
            }
        }
        read.sort_unstable();
        read.dedup();
        let table: Vec<&str> = KNOBS.iter().map(|k| k.name).collect();
        assert!(
            !read.is_empty(),
            "the scan collected no winsys env reads, the scan forms changed"
        );
        for name in &read {
            assert!(
                table.contains(name),
                "the winsys reads {name} but the knobs table does not list it"
            );
        }
    }
}
