# Rust workspace

The Rust port of the LG110 stack lives here. The C code in the rest of the repository is the reference it is checked against.

| Crate | What it is | Profile |
|---|---|---|
| `lg1xx-compiler-core` | The compiler core: the semantic SSA IR (blocks, instructions, typed operands), its structural validator, the identity-order scheduler with mul+add into mad fusion, the register allocator (linear-scan liveness with a CFG-liveness colouring fallback), the assembler, and the non-NIR pipeline that ties them together, `no_std` | `mesa` (see Rules) |
| `lg1xx-isa` | The LG110 ISA: opcode enums, typed operands, the encoder, the decoder and disassembler, tables generated from `truth/isa`, `no_std`. The generated `McOpcode` and `INSTBITS` tables are checked in. The rest is still to come | `mesa` (see Rules) |
| `lg1xx-uapi` | The gsgpu kernel uAPI (`gsgpu_drm.h`): ioctl numbers, argument structs and constants, `no_std` | `mesa` (see Rules) |
| `lg1xx-nir-bindings` | Generated Rust bindings for the Mesa NIR C surface (bindgen over the NIR headers), with the intrinsic index map and the ALU op names, checked in, not hand-edited | `mesa` (see Rules) |
| `lg1xx-compiler-nir` | LG110 NIR instruction selection and the NIR compile pipeline (`compile_nir`) over the bindings crate, the `.LoongGPU.config` fill that encodes the register-allocation peaks, plus the `extern "C"` `lg1xx_aco_compile_nir` bridge the Gallium driver calls. In progress: unit 13d walks NIR into LG110 instructions. The isel foundation, the register-file bounds, the virtual temp allocation, constant materialization, the VS vertex fetch and the FS barycentric interpolation have landed. The texture, export and control-flow routes, the regular ALU single-op mappings and the lowering sequences for fmax, fmin, fsat, fabs, fdiv, flrp, fsign, isign, fdot3, fpow, fmod and frem have landed. The C reference B2 stub and the B3 non-ACO legacy walker, emitting dwords directly through lg1xx-isa, have landed. Unit 16b migrates the FS UBO env off parse to the lg1xx-knobs off_string rule. Unit 16c migrates the isel env parsers and the pipeline RA_UNDEF_TEMP gate to the lg1xx-knobs rules | `mesa` (see Rules) |
| `lg1xx-hw` | The LG110 hardware state layer: the Gallium pipe state to slot map, the SRD encoders, the tiling and detiling and the readback scan, `no_std`. In progress: unit 14a lands the slot index constants and the state type mirrors, 14b lands the buffer, surface, sampler and image SRD encoders, and 14c lands the tiling permutation family and the detile buffer functions, each with a differential harness against the C reference. Unit 16b migrates the cb-gate and multidraw env parses to the lg1xx-knobs truthy_first_char rule. Unit 36a makes the Mesa driver call the two mip layout helpers through `lg1xx-capi`, unit 36b the depth-stencil region clear, unit 36c the mip downscale with the texel conversion of Mesa, unit 37 the ten texture and sampler mapping functions, unit 38 the color-buffer readback scan, unit 39 the arena writers, and unit 40 the draw packet builders | `mesa` (see Rules) |
| `lg1xx-knobs` | The LG110 env knob table: the declarative list of the driver environment knobs and the pure parsers that read them, the one source of truth shared by the userspace crates, `no_std`. In progress: unit 16a lands the crate skeleton, the five parse rules and the declarative table for the winsys knobs, unit 16c adds the default-on, leading-zero and flat-mode rules for the driver knobs, unit 16d lands the full matrix, every distinct driver environment knob the C reads with the rule of its primary C reader, the extended rule set for the driver's default-on, leading-zero, first-byte-one, set, debug-bool, equals, numeric, mode and path shapes and the `read` production read, and unit 16e lands the `gen-knobs` generator that projects the table into the generated C header `crates/lg1xx-knobs/generated/lg1xx_knobs.h` and `rust/KNOBS.md`, the ci check that both match a fresh regeneration, that the C read sites agree, and that the header compiles as C, the full table pin over every row, and the faithful signed `LG1XX_TEST_SRD_ATTR` rule | `mesa` (see Rules) |
| `lg1xx-log` | The LG110 log sink: the sanctioned stdout and stderr emission the winsys and compiler diagnostics write through and the other driver diagnostics will write through at the P7 driver port, the crate the workspace `print_stdout` deny and the `print_stderr` denies of `lg1xx-winsys` and `lg1xx-compiler-nir` route all driver and winsys print output through, so the C `printf` and `fprintf` diagnostics port through it instead of the print macros. Unit 16f lands it | `mesa` (see Rules) |
| `lg1xx-winsys` | The LG110 winsys: the DRM ioctl layer and the buffer object, VA manager, context, submit, fence and syncobj objects over the gsgpu kernel driver, the boundary crate that uses rustix. In progress: unit 15a lands the crate skeleton and the ioctl retry layer, unit 15b lands the device object and the device info query, unit 15c lands the buffer object core, unit 15d lands the buffer object CPU mapping, unit 15e lands the buffer object GPU VA mapping, unit 15f lands the VA manager, unit 15g lands the winsys object slice: the device VA-manager seeding, the shared-manager registry and the T-VA-FREE path in `va_unmap`, unit 15h lands the device VA and VMID accessors, unit 15i lands the buffer object destroy, the `Drop` release path of `lg1xx_bo_destroy` with the core `DRM_IOCTL_GEM_CLOSE`, unit 15j lands the context core, the `Ctx` object that builds the shared fence and ring BOs and frees them, mirroring the C `struct lg1xx_ctx` create, destroy and accessors, unit 15k lands the context bo-list group, the shared bo-list set, the residency entry build and the `BO_LIST` create and destroy ioctls, with the update branch staged for the submit unit, mirroring the C `lg1xx_ctx_bo_list_*` functions, unit 15l lands the command stream, the `Cs` object that borrows the context ring and fence BOs and builds the index buffer, mirroring the C `struct lg1xx_cs` create, destroy and accessor functions, unit 15m lands the fence, the `Fence` object that wraps a submission sequence and waits on it with WAIT_CS, mirroring the C `struct lg1xx_fence` create, set-ip-type, wait and get-seq functions, unit 15n lands the submit path, the `Submit` container, the shared submit core and the device last-submit fence readback, unit 15o lands the syncobj objects, unit 15p lands the bo wait-idle, the set-metadata full and alias, the prime export and import, the reference moves and the read-wait deadline, and unit 16a migrates the env parsers to the lg1xx-knobs crate and adds the pin test coupling the winsys env reads to the knobs table, and unit 16d moves the winsys `env_knob_on` to the `lg1xx_knobs::read` production read and relaxes that pin test to a subset check as the table grows to the full matrix, and unit 16f lands the log sink and moves the winsys `printf` and `fprintf` diagnostics onto it, the T-WAIT-TRACE timing through the new `wait_trace` module and the `LG1XX_VA_UNMAP_TRACE` unmap-failure trace | `mesa` (see Rules) |
| `lg1xx-capi` | The LG110 C API: the narrow hand-written C surface the C Gallium frontend calls over the Rust crates, NAK style, the hand-written header `crates/lg1xx-capi/include/lg1xx_rs.h` declares it and the frontend links the Rust static libraries through it. In progress: unit 17 opens the crate with the winsys device surface, the `extern "C"` `lg1xx_rs_device_new`, `lg1xx_rs_device_fd`, `lg1xx_rs_device_info` and `lg1xx_rs_device_destroy` mirroring the C `lg1xx_winsys_create`, `lg1xx_winsys_fd`, `lg1xx_winsys_get_device_info` and `lg1xx_winsys_destroy`, the `lg1xx_device_info` struct mirror (unit 27a renames it `lg1xx_rs_device_info`) and the layout check that compiles the header and pins it against the Rust `DeviceInfo`, and unit 18 adds the device VA and VM surface, the `extern "C"` `lg1xx_rs_device_reserve_vmid`, `lg1xx_rs_device_unreserve_vmid`, `lg1xx_rs_device_va_alloc` and `lg1xx_rs_device_va_reserve` mirroring the C `lg1xx_winsys_reserve_vmid`, `lg1xx_winsys_unreserve_vmid`, `lg1xx_winsys_va_alloc` and `lg1xx_winsys_va_reserve`, and unit 19 opens the buffer object surface, the `extern "C"` `lg1xx_rs_bo_create`, `lg1xx_rs_bo_destroy`, `lg1xx_rs_bo_reference`, `lg1xx_rs_bo_from_handle`, `lg1xx_rs_bo_handle`, `lg1xx_rs_bo_size`, `lg1xx_rs_bo_winsys` and `lg1xx_rs_bo_va` mirroring the C `lg1xx_bo_create`, `lg1xx_bo_destroy`, `lg1xx_bo_reference`, `lg1xx_bo_from_handle`, `lg1xx_bo_handle`, `lg1xx_bo_size`, `lg1xx_bo_winsys` and `lg1xx_bo_va`, the device becoming an `Arc<Device>` so a BO shares it, the C `bo->ws` pointer, and the BO refcount becoming the `Arc` strong count, and unit 20 opens the context surface, the `extern "C"` `lg1xx_rs_ctx_create`, `lg1xx_rs_ctx_destroy`, `lg1xx_rs_ctx_id`, `lg1xx_rs_ctx_winsys`, `lg1xx_rs_ctx_bo_list_add` and `lg1xx_rs_ctx_bo_list_create` mirroring the C `lg1xx_ctx_create`, `lg1xx_ctx_destroy`, `lg1xx_ctx_id`, `lg1xx_ctx_winsys`, `lg1xx_ctx_bo_list_add` and `lg1xx_ctx_bo_list_create`, the context handle a `Box<Ctx>` single owner, the C ctx single-owner, the cs and submit borrow it, and unit 21 opens the fence surface, the `extern "C"` `lg1xx_rs_fence_create`, `lg1xx_rs_fence_destroy`, `lg1xx_rs_fence_reference`, `lg1xx_rs_fence_set_ip_type`, `lg1xx_rs_fence_wait` and `lg1xx_rs_fence_get_seq` mirroring the C `lg1xx_fence_create`, `lg1xx_fence_destroy`, `lg1xx_fence_reference`, `lg1xx_fence_set_ip_type`, `lg1xx_fence_wait` and `lg1xx_fence_get_seq`, the fence handle an `Arc<Fence>` like the BO, the C refcnt the `Arc` strong count, and unit 22 opens the sync-object surface, the `extern "C"` `lg1xx_rs_device_last_submit_fence`, `lg1xx_rs_device_export_signalled_sync_file`, `lg1xx_rs_device_syncobj_create`, `lg1xx_rs_device_syncobj_destroy`, `lg1xx_rs_device_syncobj_import_sync_file`, `lg1xx_rs_device_syncobj_export_sync_file`, `lg1xx_rs_fence_export_sync_file`, `lg1xx_rs_fence_export_syncobj` and `lg1xx_rs_fence_export_syncobj_fd` mirroring the C `lg1xx_winsys_last_submit_fence`, `lg1xx_winsys_export_signalled_sync_file`, `lg1xx_syncobj_create`, `lg1xx_syncobj_destroy`, `lg1xx_syncobj_import_sync_file`, `lg1xx_syncobj_export_sync_file`, `lg1xx_fence_export_sync_file`, `lg1xx_fence_export_syncobj` and `lg1xx_fence_export_syncobj_fd`, the device functions a `const` device handle and the fence exports a `const` fence handle, the last-submit fence sharing the device Arc so the returned fence owns it, and unit 23 opens the command-stream surface, the `extern "C"` `lg1xx_rs_cs_create`, `lg1xx_rs_cs_destroy`, `lg1xx_rs_cs_add_dword`, `lg1xx_rs_cs_add_bo`, `lg1xx_rs_cs_set_ip_type`, `lg1xx_rs_cs_set_fence_offset`, `lg1xx_rs_cs_set_ib_flags`, `lg1xx_rs_cs_flush`, `lg1xx_rs_cs_used_dw` and `lg1xx_rs_cs_read_fence` mirroring the C `lg1xx_cs_create`, `lg1xx_cs_destroy`, `lg1xx_cs_add_dword`, `lg1xx_cs_add_bo`, `lg1xx_cs_set_ip_type`, `lg1xx_cs_set_fence_offset`, `lg1xx_cs_set_ib_flags`, `lg1xx_cs_flush`, `lg1xx_cs_used_dw` and `lg1xx_cs_read_fence`, the context handle superseded from a `Box<Ctx>` to an `Arc<Ctx>` to feed `Cs::create` and `Submit::create`, the cs handle a `Box<Cs>` single owner, the C cs single-owner, and unit 24 opens the submit surface, the `extern "C"` `lg1xx_rs_submit_create`, `lg1xx_rs_submit_destroy`, `lg1xx_rs_submit_gfx`, `lg1xx_rs_submit_gfx_sync`, `lg1xx_rs_submit_xdma`, `lg1xx_rs_submit_read_fence` and `lg1xx_rs_submit_last_seq` mirroring the C `lg1xx_submit_create`, `lg1xx_submit_destroy`, `lg1xx_submit_gfx`, `lg1xx_submit_gfx_sync`, `lg1xx_submit_xdma`, `lg1xx_submit_read_fence` and `lg1xx_submit_last_seq`, the `lg1xx_rs_submit_sync` struct mirror and its layout check, the opaque submit handle a single-owner `Box<Option<Submit>>` that also represents a NULL context, the C submit single-owner, and unit 25 closes the buffer object surface, the `extern "C"` `lg1xx_rs_bo_map`, `lg1xx_rs_bo_map_fresh`, `lg1xx_rs_bo_unmap`, `lg1xx_rs_bo_va_map`, `lg1xx_rs_bo_va_unmap`, `lg1xx_rs_bo_wait_idle`, `lg1xx_rs_bo_set_metadata_full`, `lg1xx_rs_bo_set_metadata`, `lg1xx_rs_bo_export_fd`, `lg1xx_rs_bo_import_fd`, `lg1xx_rs_bo_query_info` and `lg1xx_rs_bo_get_tiling` mirroring the C `lg1xx_bo_map`, `lg1xx_bo_map_fresh`, `lg1xx_bo_unmap`, `lg1xx_bo_va_map`, `lg1xx_bo_va_unmap`, `lg1xx_bo_wait_idle`, `lg1xx_bo_set_metadata_full`, `lg1xx_bo_set_metadata`, `lg1xx_bo_export_fd`, `lg1xx_bo_import_fd`, `lg1xx_bo_query_info` and `lg1xx_bo_get_tiling`, plus `lg1xx_rs_read_wait_deadline_ns` mirroring the C `lg1xx_read_wait_deadline_ns`, the `lg1xx_rs_bo_info` struct mirror and its layout check pinning the C `lg1xx_bo_info` against the Rust `BoInfo`, the fresh CPU mapping entry `lg1xx_rs_bo_map_fresh` handing the owned `CpuMap` pointer to the C caller which `munmap`s it so the `CpuMap` `Drop` is prevented to avoid a double `munmap`, and the bo accessors `const` and the mutators `mut`. Unit 36a adds the mip layout surface, `lg1xx_rs_resource_level_offset` and `lg1xx_rs_resource_level_layer_stride` mirroring the C `lg1xx_resource_level_offset` and `lg1xx_resource_level_layer_stride`, over the `lg1xx_rs_resource_layout` struct that a layout check pins against the Rust `ResourceLayout`. Unit 36b adds `lg1xx_rs_clear_zs_region_strided` mirroring the C `lg1xx_clear_zs_region_strided`, with the map size as an extra parameter. Unit 36c adds `lg1xx_rs_mip_generate_layer` mirroring the C `lg1xx_mip_generate_layer`, with byte offsets into one map, the map size and two functions that convert one texel. Unit 37 adds the ten `lg1xx_rs_texture_*` functions mirroring `lg1xx_texture.c`, over plain values. Unit 38 adds `lg1xx_rs_cb_gate_on`, `lg1xx_rs_cb_read_parse_dw` and `lg1xx_rs_cb_scan` mirroring the gate, the dword parser and the scan of `lg1xx_readback.c`, over the `lg1xx_rs_cb_scan` struct that a layout check pins against the Rust `CbScan`. Unit 39 adds `lg1xx_rs_arena_write_shader`, `lg1xx_rs_arena_write_shader_desc`, `lg1xx_rs_arena_rebase_imported`, `lg1xx_rs_arena_write_vbo_descs` and `lg1xx_rs_vs_srd_allattr_chain` mirroring the writers and the descriptor chain gate of `lg1xx_arena.c`, over plain values and the map with its size. Unit 40 adds the 14 `lg1xx_rs_draw_state_*` functions mirroring the setters, the state builders and the emitters of `lg1xx_state.c`, over the 128 state dwords, plain values and the `lg1xx_rs_draw1_params` and `lg1xx_rs_draw1_gates` structs that a layout check pins against the Rust `Draw1ParamsC` and `Draw1GatesC`. Unit 41a adds the 32 `lg1xx_rs_map_*` functions mirroring `lg1xx_state_map.c`, over plain values, the Gallium state structs of the driver headers and four `lg1xx_rs_*_gates` structs, each pinned by a layout check | `mesa` (see Rules) |
| `drm-gsgpu` | The Rust port of `bridge/libdrm-gsgpu/gsgpu/`, a `cdylib` with the C ABI and soname of `libdrm_gsgpu.so.1`. In progress: `prototypes!` in `crates/xtask/src/libdrm_abi.rs` lists the ported functions | out of tree: Rust 1.100 |
| `demo-egl` | The surfaceless EGL setup, the OpenGL ES 2.0 calls, and the library loader and output helpers the demo ports share. It opens the libraries at run time. Its `print_line` writes to stdout itself, because the demos print environment values that may not be UTF-8 | out of tree: Rust 1.100 |
| `corner` | The port of [`demos/CORNER.c`](../demos/CORNER.c), which checks if the Y mirror is specific to the default framebuffer | out of tree: Rust 1.100 |
| `show` | The port of [`demos/SHOW.c`](../demos/SHOW.c), which renders off screen and shows the picture in an X window for 20 s. It opens `libX11.so.6` at run time | out of tree: Rust 1.100 |
| `glshim` | The port of [`demos/GLSHIM.c`](../demos/GLSHIM.c), an `LD_PRELOAD` library that renders an X11 EGL program on the LG110 and copies the frames into its window. A `cdylib` that hooks `dlsym` with a function per architecture, and exports the symbols of the C library and no others | out of tree: Rust 1.100 |
| `xtask` | Build, lint and ABI checks | out of tree: Rust 1.100 |
| `lg1xx-parity` | The Rust half of the parity corpus gate: deserializes a serialized NIR blob and compiles it through the `lg1xx-compiler-nir` pipeline, printing the dwords and register counts, or the reject, that the xtask diffs against the C++ replay. A standalone workspace root, so the workspace build does not link it | out of tree: Rust 1.100 |
| `lg1xx-hw-fuzz` | cargo-fuzz targets for the `lg1xx-hw` tiling and detile functions: arbitrary geometry and gates exercised against the C contract. A standalone workspace root outside `crates/*`, so the workspace build does not link it. `ci` runs a fmt, clippy and build step on it on the host | out of tree: Rust 1.100 |

## Prerequisites

- `rustup`. It installs the toolchain pinned in `rust-toolchain.toml`, with clippy, rustfmt and the `loongarch64-unknown-linux-gnu` target.
- The `mesa` profile toolchain (see Rules), with the `loongarch64-unknown-linux-gnu` target. `ci` tests the profile crates on the host and type-checks them for LoongArch on that toolchain. `build/recipes/dev-env/setup.sh` builds the capi chain for LoongArch on it under meson. `build/recipes/mesa-rust-probe/probe.sh` is run once on that toolchain and once on the one `rust-toolchain.toml` pins. Today the `mesa` toolchain is 1.85.0: `rustup toolchain install 1.85.0 --target loongarch64-unknown-linux-gnu`.
- The dated nightly with Miri and `rust-src` for host CI. See [Miri](#miri) for setup.
- `bindgen` on `PATH` (`cargo install bindgen-cli --version 0.73.2 --locked`) with `libclang-dev`. Mesa needs it whenever Rust is on, and `gen-nir` needs this release.
- `qemu-user`, for `qemu-loongarch64`.
- A host C compiler named `cc` with pthreads and support for ThreadSanitizer and the UndefinedBehaviorSanitizer null check. Both sanitizers must report source file names.
- A host `nm` (binutils), which `winsys-difftest` uses, and `readelf` (binutils), which `libdrm-abi` and `demo-difftest` use.
- `file`, which gate D3 in `verify-core` uses.
- Python 3 on `PATH` for splitting the quoted compiler commands in `winsys-difftest`, `gen-nir` and `parity-corpus`, for the format table of the C libdrm in `libdrm-difftest`, for gate B3 in `verify-core` and for the gate script that `verify-core-difftest` runs.
- `git` and `sha256sum` to check the files used to build the Mesa archive. Gate C1 in `verify-core` uses `sha256sum` too, and gates G1, G8 and G9 and `verify-core-difftest` use `git`. G9 needs git 2.39 or newer, and `verify-core-difftest` needs 2.44.
- `build/recipes/dev-env/setup.sh`, run once. It provides the LoongArch cross compiler, the `nm` wrappers and `llvm-tblgen` in `build/env/bin`, the sysroot in `build/env/sysroot`, libdrm's `drm.h` in that sysroot, and the Mesa source and build trees in `build/trees`.

## Commands

Run them on the build host from this directory:

```bash
cargo xtask ci                  # fmt, clippy, tests, Miri, docs, profile toolchain tests and LoongArch checks, LoongArch clippy and tests under QEMU, gen-isa, gen-knobs and gen-nir regeneration checks, uapi-layout, libdrm-abi, libdrm differential test (host and LoongArch), verify-core differential test, encoder differential test, SRD differential test, tile differential test, detile differential test, CB surface differential test, apply differential test, texture differential test, surface differential test, mip generation differential test, depth-stencil clear differential test, arena differential test, readback, draw packet, state map, winsys and demo differential tests (host and LoongArch), fuzz crate fmt clippy and build, parity corpus
cargo xtask uapi-layout         # check the Rust uAPI against both C copies of gsgpu_drm.h
cargo xtask libdrm-abi          # check the structs, constants, functions and soname of the Rust libdrm_gsgpu against the C one
cargo xtask libdrm-difftest     # compare the Rust libdrm_gsgpu against the C one over a fake kernel, on the host and LoongArch
cargo xtask verify-core         # run the gates of truth/rules/verify-core.py in Rust. Gate IDs as arguments limit the exit code to them
cargo xtask verify-core-difftest # compare verify-core with the Python script over edited copies of the files the gates read
cargo xtask encoder-difftest    # compare the Rust lg1xx-isa family encoders against the C lg1xx_encoder.c, word for word, on the host
cargo xtask srd-difftest        # compare the Rust SRD encoders against the C lg1xx_state_map.c SRD encoders, word for word, on the host
cargo xtask tile-difftest       # compare the Rust tiling permutation family against the C lg1xx_state_map.c tiling functions, word for word, on the host
cargo xtask detile-difftest     # compare the Rust detile buffer functions against the C lg1xx_state_map.c detile functions, return value and dst bytes, on the host
cargo xtask cb-surface-difftest # compare the Rust cb_surface slot writer against the C lg1xx_state_map.c cb_surface, slot for slot, on the host
cargo xtask apply-difftest      # compare the Rust apply slot writer against the C lg1xx_state_map.c apply, slot for slot, on the host
cargo xtask texture-difftest    # compare ten texture and sampler helpers against lg1xx_texture.c on the host, and the driver shim on LoongArch under QEMU
cargo xtask surface-difftest    # compare the two surface mip layout helpers and the driver shim against lg1xx_surface.h on LoongArch under QEMU
cargo xtask mipgen-difftest     # compare the surface mip generation helper and the driver shim against lg1xx_surface.h on LoongArch under QEMU
cargo xtask clear-zs-difftest   # compare the two depth-stencil clear helpers and the driver shim against lg1xx_surface.h on LoongArch under QEMU
cargo xtask arena-difftest      # compare the arena writers against lg1xx_arena.c on the host, and the driver shim on LoongArch under QEMU
cargo xtask readback-difftest   # compare the readback helpers on the host and LoongArch, and the driver shim on LoongArch under QEMU
cargo xtask state-difftest      # compare the draw packet builders behind the driver shim against lg1xx_state.c on the host and on LoongArch under QEMU
cargo xtask state-map-difftest  # compare the state map behind its shim against lg1xx_state_map.c on the host and on LoongArch under QEMU
cargo xtask winsys-difftest     # compare C and Rust winsys records and output on the host and LoongArch under QEMU, plus a threaded VA test on the host
cargo xtask demo-difftest       # compare the demo ports against demos/ over stub EGL, GL and X11 libraries on the host and on LoongArch under QEMU
cargo xtask parity-corpus       # compile the Rust and C++ compilers over the same serialized NIR blobs and compare the dwords, register counts, rejects and stderr, whose text each fixture pins
cargo xtask corpus-capture      # regenerate rust/corpus/ blobs and manifest.json from the seed fixtures
cargo xtask gen-isa             # regenerate the lg1xx-isa tables from truth/isa/instbits.tsv. Add --check to verify without writing
cargo xtask gen-nir             # regenerate the checked-in NIR bindings, intrinsic metadata and ALU op names from the Mesa trees, after comparing their layout with the driver build. Add --check to verify without writing
```

`ci` reads `cargo metadata`. Every crate must set `rust-version`. A crate whose `rust-version` differs from the workspace one is in a profile: `ci` tests it on that toolchain on the host and type-checks it on that toolchain for LoongArch, both with rustc warnings denied (`RUSTFLAGS=-D warnings`, which does not cover cargo's own warnings). It fails if it breaks a `mesa` profile rule (see Rules).

The layout check of `gen-nir` does not cover functions, statics, function
pointer types, bitfield positions, or the offsets and sizes of unnamed
members and types.

`texture-difftest` compiles the overlay's `lg1xx_texture.c` with the Mesa source
and generated headers from `setup.sh`. It checks the mirrored format and sampler
constants, compares every Mesa format including the exact diagnostic text, and
tests the filter and wrap modes. It checks every combination of the view's first
and last levels and the resource's last level, including absent resources.
The same program then runs with the driver's `texture_shim_rs.c` in place of
`lg1xx_texture.c`, on LoongArch under QEMU, and must print the same results. It
links the Mesa build's `liblg1xx_capi.a`, so the harness needs a `setup.sh` rerun
after a change to the driver crates.
The harness compares function results. It does not check Gallium struct layouts
or rendering on hardware.

`surface-difftest` compiles the overlay's `lg1xx_surface.h` with the Mesa source and
generated headers from `setup.sh`. It cross-compiles for LoongArch, links the real
`libmesa_util.a` and `libmesa_util_c11.a` and runs under QEMU, because the host
compiler cannot link the LoongArch thin archive. It pins the 26 mirrored format
constants against the C enum. It compares the byte offset and layer stride of both
mip layout helpers over 26 formats, nine geometries and six levels, including
level 0, odd sizes, shrinking 3D depth, cube and array faces. It then walks every
Mesa format over the same geometries and levels, and compares the driver's
`surface_shim_rs.c` with the C helpers. The program links the Mesa build's
`liblg1xx_capi.a`, so the harness needs a `setup.sh` rerun after a change to the
driver crates. It checks function results only. It does not check Gallium struct
layouts, the other three surface helpers or rendering on hardware.

`mipgen-difftest` compiles the overlay's `lg1xx_surface.h` with the Mesa source and
generated headers from `setup.sh`. It cross-compiles for LoongArch, links the real
`libmesa_util.a` and `libmesa_util_c11.a` and runs under QEMU, because the host
compiler cannot link the LoongArch thin archive. It pins the 17 color format
constants against the C enum. It compares the child-layer bytes of the mip
generation helper over 17 color formats and nine layer geometries, reaching every
valid-texel count of the 2x2 window, the all-invalid skip and a thin narrow
parent. The driver skips depth/stencil and compressed formats for mip generation,
and the util unpack is only defined for non-block non-depth-stencil formats, so the nine
depth/stencil formats are not in the matrix. The driver's `surface_shim_rs.c`, linked
with the Mesa build's `liblg1xx_capi.a`, then runs all 190 formats the driver
accepts over the same geometries, with both layers in one map, and must leave the same
map as the C helper. So the harness needs a `setup.sh` rerun after a change to the
driver crates. A last case writes past the end of a 79-byte map: C writes the last
texel, the shim skips it. It checks function results only. It does not check Gallium
struct layouts, the two depth/stencil clear helpers or rendering on hardware.

`clear-zs-difftest` compiles the overlay's `lg1xx_surface.h` with the Mesa source
and generated headers from `setup.sh`. It cross-compiles for LoongArch, links the
real `libmesa_util.a` and `libmesa_util_c11.a`, plus `-lm` for `lrint` and `llrint`,
and runs under QEMU, because the host compiler cannot link the LoongArch thin
archive. It pins the nine depth-stencil format constants, the clear flags and the
texture target against the C enums and macros. It compares the whole buffer after
the strided depth-stencil clear. Every case without stride overrides also runs
through the thin `lg1xx_clear_zs_region` wrapper. The matrix crosses the nine
whitelisted formats with six geometries and seven flag values. It then sweeps seven
depths from -0.5 to 1.5 per format, and adds a no-op control, a level one texel
wide, two views whose format differs from the resource format and a color bit alone.
Every case also runs through the driver's `surface_shim_rs.c`, linked with the Mesa
build's `liblg1xx_capi.a`, so the harness needs a `setup.sh` rerun after a change to
the driver crates. A last case clears past the end of a 31-byte map: C writes the last
row, the shim skips it. It checks function results only. It does not check Gallium struct layouts or
rendering on hardware.

`arena-difftest` checks the mirrored arena and texture constants against the
overlay headers. It compares returned GPU addresses and the full 64 KiB map
after shader and descriptor writes, imported address rebasing and VBO writes.
The expected bytes come from the Rust core. The same program runs with
`lg1xx_arena.c` on the host and with the driver's `arena_shim_rs.c` on LoongArch
under QEMU, and both must print those bytes. Each run leaves the clamp warning of
its nine-attribute cases on stderr.

A second program runs on LoongArch only, once with `lg1xx_arena.c` and once with the
shim, and both must print the same 227 cases: creation, its three winsys failures and
destruction, every combination of six values in the three options of the descriptor
chain, the clamp warning, and the largest shader that fits at each shader offset.
Stand-ins print each winsys call with its arguments. Two more cases write a shader one
dword too large, in front of an inaccessible page. The C must die of SIGSEGV in each,
and the shim must leave the map untouched and still return the address. The shim
builds link the Mesa build's `liblg1xx_capi.a`, so rerun `setup.sh` after a change to
the driver crates. The harness does not touch a GPU.

`readback-difftest` has two passes. The first checks the constants in
`lg1xx_readback.h` against the defaults in the knob table. It compares the gate, dword
parser and sentinel predicate with `lg1xx_readback.c`, and one full-frame scan per
case, including the C diagnostic lines, with the counts and verdict from Rust.

The second pass runs on LoongArch under QEMU only. It builds one program with
`lg1xx_readback.c` and again with `readback_shim_rs.c`, and both must print the same
114 cases: the gate, full frames, the sentinel, the gated entry, regions and every
parser input as an offset and as a count. Stand-ins print each fence wait, barrier,
map, `msync` and sleep, so their order and arguments are compared too. Eight more cases
use a buffer smaller than the C scan, in front of an inaccessible page. The C must die
of SIGSEGV in each, and the shim must print a fixed text. The second pass never sleeps
or runs the barrier, and neither pass touches a GPU. The second pass links the Mesa
build's `liblg1xx_capi.a`, so rerun `setup.sh` after a change to the driver crates.

`state-difftest` builds one program with `lg1xx_state.c` and again with the driver's
`state_shim_rs.c`, and both must print the same 2331 cases. Both builds hold the real
`lg1xx_state_map.c`, over a stub of Mesa's `util/u_debug.h`. The first pass runs on the
host with the library that Cargo builds and needs no Mesa build. The second runs on
LoongArch under QEMU and links the Mesa build's `liblg1xx_capi.a`, so it needs a
`setup.sh` rerun after a change to the driver crates.

Each case starts from a buffer of `0xa5` bytes and prints the result with four guard
dwords on each side, so a missed or an extra write shows. The cases are the start values
and each setter (232), the clear draw with one field changed at a time (43), every
combination of its six on and off options with three red and blue swap values (1920), six
texts for each of those options (36), each emitter with an output of no length, one dword
short, exact and one dword more (16), and the clear, dual and textured quad packets with
zero and nonzero addresses and four vertex counts (84). The six texts of an option must
give exactly two different states. The program supplies the red and blue swap value
itself, so the parsing of `LG1XX_RB_SWAP_FIX` is not compared.
`LG1XX_TEST_CLEAR_IA_BIT22` changes nothing in C, so its cases can only show that it
changes nothing in Rust. The harness does not touch a GPU.

`state-map-difftest` builds one program with `lg1xx_state_map.c` and again with
`state_map_shim_rs.c`, over a stub of Mesa's `util/u_debug.h`. Both must print the same
11124 cases. The first pass runs on the host with the library that Cargo builds and
needs no Mesa build. `cargo xtask state-map-difftest host` runs that pass alone. The
second runs on LoongArch under QEMU and links the Mesa build's `liblg1xx_capi.a`, so it
needs a `setup.sh` rerun after a change to the driver crates.

The cases use edge values and seeded random inputs, with guard words or bytes around
each state, SRD and pixel output. `vbo`, `scissor` and `clear` of an apply, and all but
`cbuf` and `clear` of a clear, point at an unmapped page. Each of the 64 pairs of an
option and a function that reads it runs with several texts and must give a fixed number
of different results. The harness also checks:

- 20 runs that compare the lines printed to stderr, one process each.
- Five detile calls whose source ends at an unmapped page. The C must die of SIGSEGV, and
  the shim must return false and write nothing.
- The bytes of the seven shader arrays.

`LG1XX_TEST_CLEAR_IA_BIT22` and `LG1XX_SLOT86_RESET` change nothing in C, so their cases
can only show that they change nothing in Rust. The program supplies the red and blue swap
value itself, so the parsing of `LG1XX_RB_SWAP_FIX` is not compared. A user data slot past
the state is not compared either, because C writes past the state there. A
`lg1xx-capi` test covers it. The harness does not touch a GPU.

`winsys-difftest` checks the device info field lists before building the harness. It compares names, order and types in the winsys header, C API header and Rust `DeviceInfo`. The harness and the C API layout probe must list the same names in order. This catches new fields that fit inside padding. The C shim checks layout between the headers on both targets. The C API tests check the header against Rust on the host.

Gallium uses the Rust winsys through `winsys_shim_rs.c`, and the Rust mip layout helpers, mip downscale and depth-stencil clear through `surface_shim_rs.c` in the driver folder. `texture_shim_rs.c` there replaces `lg1xx_texture.c`, which stays as the C reference. In the same way, `readback_shim_rs.c` replaces `lg1xx_readback.c`, `arena_shim_rs.c` replaces `lg1xx_arena.c`, `state_shim_rs.c` replaces `lg1xx_state.c` and `state_map_shim_rs.c` replaces `lg1xx_state_map.c`. `winsys-difftest` compiles the winsys shim and the C reference with the shim's flags from Mesa's `compile_commands.json`. The shim must be the only object in the winsys target. Run `setup.sh` again if a shim, the winsys build file, a driver source on the harness list or a header differs from the generated Mesa tree. Both targets use the recorded include order. The host drops LoongArch sysroot directories. Test helpers replace Mesa's warning flags and add their own test defines as needed. The host thread test adds sanitizer flags and uses `-O1` for its instrumented C build.

On LoongArch, each `winsys-difftest` scenario runs against the C reference and two separate Rust executables. One links the Cargo static library. The other links Mesa's `liblg1xx_capi.a`. Both must match the same expected records and output. Before linking the Mesa archive, the harness checks the setup completion marker and compares the driver crate file list and contents with the `.crates` stamp. Rerun `build/recipes/dev-env/setup.sh` after changes to those crates.

Two additional LoongArch cases call Gallium's clear callback directly with
`LG1XX_NO_SUBMIT=1`. Rebuild with `setup.sh` after overlay changes. Both cases
link the same lg1xx Gallium driver archive against each winsys in turn. The C side
links C definitions of the driver shim functions in front of that archive. No
framebuffer is bound, so the driver uses its fallback color buffer. The fake
kernel supplies the device and the test reports no optional DRM capabilities. Each
clear must produce the same indirect buffer (IB) and kernel records on both sides
without submitting work. Changing red must change only its designated word.

Thirty-two more LoongArch runs call Gallium callbacks that use the mip layout, the
texture mapping, the readback, the arena, the draw packets or the state map: sixteen
check the switched layout and mapping calls, six check CPU access to mip levels, two
check the readback, four check the arena, two check draws with two packets in one IB,
and two check the state map. The sixteen are seven textured draws, six depth clears, a
mipmap generation for the middle two of four layers in two calls of one level with an
sRGB view, and one each with an integer and a 2x1 block view, which the driver must
refuse. The depth clears are the second layer of a mip level, a padded pitch
(`LG1XX_PAD_256=1`), and with `LG1XX_DEPTH_CLEAR_TILED=1` a second layer, a depth-only
clear, a view with a pitch equal to the width and a pitch below the width. The padded
clear and the view use a `Z24X8_UNORM` view of the `Z24_UNORM_S8_UINT` buffer. For each
layout, clear and downscale helper, the calls and their values must equal a fixed list
in call order. The order between the helpers is not checked.

The textured draws use the default options, `LG1XX_CLOSED_SRD=1`,
`LG1XX_SAMP_FILTER=0`, `LG1XX_DRAW1_TEX=1` with `LG1XX_TRACE=1`,
`LG1XX_DRAW1_TEX_MUBUF=1`, a `Z16_UNORM` texture, and a `Z24X8_UNORM` texture without
a sampler (`LG1XX_TRACE=1`, `LG1XX_SAMP_FILTER=0`). Together they reach every call of
the texture mapping in `lg1xx_context.c`. Each call is one record of its argument and
result, and the records are compared in sorted order. Each run also compares a hash of
the arena, which holds the descriptors, and of each textured quad shader buffer that the
driver filled, with fixed values.

The depth clears also compare one word and a hash of the whole buffer with fixed
values, and the mipmap runs the result and the hash. The six access runs upload to a
mip level, map three levels and a buffer, copy between levels and between two
textures, copy a level from and to a buffer, blit the same way with and without
scaling, and try blits the driver must skip: a format without conversion functions, a
depth mismatch, a source mirrored in x, and a 2x1 block that is scaled or not at x 0.
They compare the transfer strides, how often the driver waits for the GPU data, and a
hash of each written buffer with fixed values. The C reference runs the same routes
with C definitions of the shim functions. Mesa's `surface_shim_rs.c`,
`texture_shim_rs.c`, `readback_shim_rs.c`, `arena_shim_rs.c`, `state_shim_rs.c` and
`state_map_shim_rs.c` objects must also call their Rust helpers, and the Mesa build must
not hold an object of `lg1xx_arena.c`, `lg1xx_state.c` or `lg1xx_state_map.c`.

The two readback runs clear and then draw without a texture, once with
`LG1XX_CLEAR_READBACK=1` and once with `LG1XX_CB_READ=1`. They set `LG1XX_NO_SUBMIT=0`,
so the driver submits to the fake kernel. For these runs the fake kernel answers 32 for
the IB size alignment, because its default answer is not a power of two and stops the
submit. The harness fills the color buffer except one word, and sets that word in the
first `usleep`, so each scan must settle on its second pass. The runs compare the counts,
the elapsed time, the fence result and the verdict with fixed values. The draw of the
first run has the gate off and scans nothing. The fake kernel fails the second fence
wait, so that draw reports a failed wait on both sides.

The four arena runs compare 14 pairs of dwords, the GPU address and a hash of the whole
64 KiB arena after one draw with fixed values. Two runs draw four attributes from one
vertex buffer with two bound test shaders, once with the default options and once with
`LG1XX_VS_SRD_SGPR_ALLATTR=0`, which leaves the fourth descriptor at zero. The import
run writes a snapshot to a memory file, names it in `LG1XX_ARENA_IMPORT` and repeats the
first draw, so the driver rebases the snapshot and skips its own shader writes. The last
run is a textured draw with `LG1XX_DRAW2_TEX=1`, which writes a single vertex buffer
descriptor. It also compares the mip offset and texture mapping calls.

The two state map runs compare what the driver writes through the state map with fixed
values. The first is a textured draw whose view swaps red and blue and sets alpha to 1,
with `LG1XX_DRAW2_TEX=1`, `LG1XX_DRAW2_VS_FIXED=1`, `LG1XX_CAP_TEXTURE_SWIZZLE=1`,
`LG1XX_SRD_BASE_LEVEL=1` and `LG1XX_SRD_POW2PAD=0`. It hashes the arena and the shader
buffers. The second binds a 100 by 64 color target and a depth target, blend, depth,
rasterizer and viewport state and constants for both stages, and draws twice in one call
with `LG1XX_MULTIDRAW=1` and `LG1XX_WITH_X11=1`. It hashes the arena and the IB of the
second draw. Then it maps the target for reading twice, once with its stride and once
without, flushes, compares the stride of both maps, and hashes both detiled maps and the
target after the present detile. `cb_srd` of the warm-up path and `pitch_uni_el` with
`LG1XX_PITCH_UNIFY=0` or `LG1XX_STRIDE_KERNEL_ALIGN` are not reached, and the bound
viewport replaces the one that `cb_surface` derives from the target.

Eight of the 32 runs also dump their IB, and the dumps of the C and the Mesa program
must be equal byte for byte. Six have 144 dwords: the textured draws with
`LG1XX_DRAW1_TEX=1` and with `LG1XX_DRAW1_TEX_MUBUF=1`, the textured arena run, the
arena run with the default options and the two state map runs. The two with two packets
have 272 dwords: a textured draw with `LG1XX_DRAW2_TEX=1` and `LG1XX_DRAW2_DUAL=1`,
which also compares the hashes of the arena and the shader buffers, and the draw of four
attributes with `LG1XX_WITH_DUAL=1`, which also compares the same arena values as the
arena runs. The other layout runs do not compare the IB.

A separate LoongArch case runs the 256 by 256 framebuffer sequence from
[`CORNER.c`](../demos/CORNER.c) through Mesa's OpenGL ES 2.0 state tracker.
It clears the full texture red and then clears its upper half blue with
`LG1XX_SCISSOR_CLEAR=1`. For each clear the harness compares the IB and the
six CPU-backed buffers, including the arena and both shaders. It also compares
the fake kernel records and checks the framebuffer address, colors and scissor.
The attached texture and the four command rings have no CPU backing in this
case. Submission stays off, so the test stops before pixel readback.

`winsys-difftest` also checks the VA manager on the host. The harness compares a C run with a lock around VA operations to a concurrent Rust run. It sorts the ioctl records within each map or unmap phase to allow different thread schedules. ThreadSanitizer must report the known race when C workers allocate without the lock. They take turns through a relaxed atomic, so the race cannot corrupt the C lists and crash before the report. Only the C reference build for this test uses ThreadSanitizer.

A separate `winsys-difftest` check calls `lg1xx_winsys_get_fd(NULL)`. The host C reference must report a null member access under UBSan. The Rust shim must return `-1` on the host and with both archives on LoongArch.

`winsys-difftest` also compares the fake kernel's CS, WAIT_CS and FENCE_EXPORT records to the values used to construct each request. It checks both engines, all supported sync counts and all three export modes on the host and LoongArch. The test calls the fake handlers directly with valid requests backed by local buffers.

For additional generated cases, build the same record checks with Clang and libFuzzer on the host from `rust/` after CI.

```bash
clang -std=c11 -D_GNU_SOURCE -pthread -DWINSYS_LIBFUZZER \
  -I../src/userspace/mesa-lg1xx/include -I../build/trees/mesa-lg1xx-src/include/drm-uapi \
  -fsanitize=fuzzer crates/xtask/src/winsys_records.c -o target/winsys-records
```

Keep runs in a separate process group with a memory cap and a timeout that kills the group.

`demo-difftest` builds each ported demo in `demos/` and runs it next to its port, on the
host and on LoongArch under QEMU. `cargo xtask demo-difftest host` runs the host half
alone. Both halves need the sysroot from `setup.sh`, for the X11 headers, and the
LoongArch half needs its cross compiler too. Neither half needs a Mesa build. A stub
`libEGL.so.1` and `libGLESv2.so.2` paint into memory, a stub `libX11.so.6` hashes the
picture it is given, and a preloaded stub replaces the sleep of 20 s. Each logs its
calls to the pipe the program prints to. The bytes in that pipe and the exit code must
be equal, so the order of calls and lines is compared too. The Xlib functions that are
macros in C are not logged, but for `XDestroyImage`, and neither is
`XVisualIDFromVisual`. Their results show in the arguments of later calls or in the
printed lines. The GL calls for the pack state, which C does not make, are logged only
when the context refuses them or none is current. The harness does not touch a GPU or an
X server.

The cases cover each library that cannot be opened, each missing symbol and entry point,
each failing call, GL errors, an incomplete framebuffer, a mirrored default framebuffer,
no X server and environment values that are not UTF-8. A case that sets a stub switch must
change the result, and so must a missing library or symbol, unless the program does not
need it. These kinds of case expect a difference:

- An entry point that C calls without a check is missing. C must fault on the NULL call,
  and the port must print `GL_ENTRY=FAIL` and exit 2.
- `glReadPixels` writes nothing. C prints uninitialized bytes, so only the port runs, and
  it must print zeros.
- `XPutImage` reads 4 bytes for each pixel. `SHOW.c` allocates 3, so the stub hashes only
  those for both, and the port alone must show zeros in the rest.
- `libX11.so.6` cannot be opened. The loader stops C before `main`, so only the port runs,
  and it must print `XOPEN=FAIL` and exit 3.
- `XCreateImage` returns NULL. C passes it on, so only the port runs, and it must print
  `XIMAGE=FAIL` and exit 3.
- The reader of the pipe is gone. C must die of SIGPIPE, and the port must exit 0.

`GLSHIM.c` is a library, so its half of `demo-difftest` runs one X11 and EGL program
(`demo_app_glshim.c`) under the C shim and under the Rust shim, which is built for debug
and for release. The lines of the program, the stubs and the shim go to one pipe. Both
shims must export the same symbols. The C corner demo runs under both too, as a program
without libX11. These cases expect a difference. The port must be right, and C must show
the defect where its result is stable:

- The config list has a `SURFACE_TYPE`, `EGL_NONE` as a value, or more than 130 values. C
  passes on a list without an end, or one that is cut. The runs that compare a list with a
  `SURFACE_TYPE` log only its first pairs, and the port must pass on all of it.
- A library looks up a symbol before the shim has started. On x86_64 C answers NULL.
- A library calls the `eglGetConfigAttrib` of the shim that early. C calls NULL.
- The mask of a visual template does not name its ID. C logs the field, the port logs 0.
- There is no memory for the frame, where C writes through NULL.
- The program uses XCB. C takes its connection as an Xlib display, and reads 8 bytes
  through the pointer to its window, which has 4.
- An Xlib call of the copy swaps again. The port skips the inner copy.
- libX11 lacks a function, where C dies at the first call.
- `glReadPixels` writes nothing. The port must show a black frame.
- The program has set a pack state (row length, skips, alignment or a pack buffer). C writes
  past its buffer or shows another picture. The port must show the picture of a program
  without that state, and leave the state as it was. The port stops the copies when GL
  lacks a function for that.

`uapi-layout` has two parts:

1. Completeness. It reads both C copies of `gsgpu_drm.h`: the kernel header `src/kernel/tree-stride2/kernel-staging/include/uapi/drm/gsgpu_drm.h` and the libdrm copy `bridge/libdrm-gsgpu/include/drm/gsgpu_drm.h`.
   - Each copy is preprocessed by `cc` and by the cross `gcc`. The two reads must give the same defines, enum constants, types and members, so code under `#ifdef __loongarch__` cannot hide.
   - Defines come from `-dM`, minus the macros of the `drm.h` the copy includes (the sysroot libdrm `drm.h` for the kernel copy, the sibling `bridge/libdrm-gsgpu/include/drm/drm.h` for the libdrm copy).
   - Types come from the struct, union and enum definitions in the copy itself, including members of anonymous structs and unions. The gate fails if the copy includes a file outside the include chain of that `drm.h`.
   - The scanner skips `__attribute__((...))`, `[[...]]`, `__extension__` and an enum's fixed type. It fails on syntax it does not understand: a `{` at file scope outside a struct, union or enum definition, a `{` inside a member, a `struct`, `union` or `enum` keyword not followed by a tag, `{` or an attribute, a struct or union definition without a tag at file scope, an unnamed bit-field, or a parenthesis before the member name (such as a function pointer member).
   - The gate fails if either copy has a define, enum constant, struct, union or member with no Rust mirror. Function-like macros must be on an allowlist. For the kernel header it also fails if Rust lists a type or member the header lacks.
2. Layout. Rust prints a `_Static_assert` for every constant, type size, alignment, field offset and field type. The host facts come from the host build. The LoongArch facts come from xtask built for LoongArch and run under QEMU. Each set is compiled with its own compiler (`cc`, then the cross `gcc`) against both copies.

The kernel header is the ABI the driver implements, so it wins. The libdrm copy differs from it, and `crates/xtask/src/uapi_layout.rs` lists each known difference:

- `LIBDRM_LACKS`: constants the libdrm copy does not define. The gate fails once the copy defines one.
- `LIBDRM_DIFFERS`: constants the libdrm copy defines with another value (`GSGPU_HW_IP_NUM` is 8 there and 9 in the kernel). Each entry stores the libdrm value, and the gate fails once the copy drops the constant or changes that value.
- `LIBDRM_ONLY`: defines, types and members only the libdrm copy has. The gate fails once one leaves the copy or Rust mirrors it.

Any difference not on these lists fails. Mesa's `loonggpu_drm.h` is another copy, not checked here.

`libdrm-abi` checks the Rust `libdrm_gsgpu` against the C library in `bridge/libdrm-gsgpu/gsgpu/`, on the host and for LoongArch:

- Completeness and layout of `gsgpu.h`, with the scanner and the `_Static_assert` method of `uapi-layout`. Every struct, member, enum constant and define must be on both sides. A Rust field missing from the gate's list does not compile, and a test finds a public constant or struct missing from it.
- Exports. The defined dynamic symbols of the Rust library must be the ported functions, and `gsgpu-symbols.txt` must hold each of them. The C compilers compare the type of each one with its prototype in `gsgpu.h`.
- Soname. It must be the one meson derives from the `library()` name and version in the C `meson.build`.

`libdrm-difftest` builds the C library and the Rust one, links the scenarios (`libdrm_scenarios.c`, `libdrm_bo_scenarios.c` for buffers, `libdrm_va_scenarios.c` for GPU addresses and `libdrm_cs_scenarios.c` for contexts, submits, fences and semaphores) and their fake kernel to each, and compares what the two programs print: results, errno, outputs, messages, every ioctl with the decoded request of those the fake kernel answers, the `dup`, `close` and `mmap` of device descriptors with the matching `munmap`, the `lseek` and `close` of dma-bufs, any `close` that fails, any `munmap` of no live map, and the memory left after repeated use. While two threads run, the fake kernel prints nothing. The scenario then prints how many maps are left or the results of the calls. The buffer scenarios also print how many calls the fake kernel refused, a `munmap` of no live map included. Every ported function needs a call that does not fail. `INTENDED_DIFFERENCES` in `libdrm_difftest.rs` holds the text of both sides where the Rust library differs on purpose, and `PARITY.tsv` says why.

`verify-core` prints the lines and gives the exit code of `truth/rules/verify-core.py`, which stays the gate. `verify-core-difftest` runs both on the same files: the real tables, firmware files, `setup.sh` and `mesa-options.txt` with small stand-ins for the sources, the tools and the Mesa trees, then copies with one edit each. A case names the gates that must not pass in Python, and an edit that changes nothing is an error. G2 and G5 must be skipped unless a case says otherwise. The cases of G8 and the cases named "fixed records" hold the real `bridge/libdrm-gsgpu`, whose tree ID is pinned. In every other case G8 must fail with an error on both sides. Each copy with stand-ins is a git repository of its own with the firmware, the Mesa overlay, and `bridge/libdrm-gsgpu` if present, in its index. Its Mesa source is a second repository, with one small commit, the overlay copies and a small patch, made as `setup.sh` makes the real one. Python runs in the copy, and the comparison stops when a variable such as `GIT_DIR` is set. One case gives gate A2 the real closed library, and both sides must fail there without it. Every other case uses an ELF built from the tables. One case links the real `src`, `firmware`, `bridge`, `build/env`, `build/trees`, `build/recipes`, `vendor/kernel-gpl` and `rust/crates`, and a gate must fail there on both sides when the file or the git repository it needs is missing. Git only reads in the linked folders. G9 and G10 must end there as they do on the repository itself, which depends on when `setup.sh` last ran. The name of the closed library comes from `truth/rules/closed-files.tsv`, since gate H2 allows none in a Rust file.

## Reading parity results

`encoder-difftest` compares emitted words and checks the `enc-` rows in
[`PARITY.tsv`](PARITY.tsv). Each family needs at least one successful encoding.
The evidence hash covers the pass and total counts in
`target/encoder-parity-summary.tsv`. The instruction words are checked during
the run. When changing coverage, review the new counts before updating the
digest printed by the gate. The harness removes the previous summary at
startup and publishes a new one only after the checks pass.
Run one encoder check at a time per workspace when collecting evidence.
Concurrent runs share the summary path. Use the exit status of each run
to determine whether it passed.

`parity-corpus` checks fresh captures against the committed blobs. It runs
both compilers with the fixture's knobs and compares complete, well-formed
word and register records, and stderr, which must equal the text the fixture
pins. A fixture that both compilers must reject names the exact reason of the
Rust one, except for a failed register allocation, which is `Ra` alone since
its details are in stderr. A crash or a nonzero exit is a mismatch, and the run
still covers the other fixtures. The winsys gate uses a fake kernel. Neither
result establishes parity for a full application on the GPU.

On a mismatch the gate writes the raw C++ stderr to
`rust/target/parity/<name>.stderr` on the build host. Pull and review that file.
For long expected texts, follow the fixture's `include_str!` path in
[`parity.rs`](crates/xtask/src/parity.rs) to the file under `rust/corpus/`.
Several fixtures can share a file. Check each one before updating it.
If a fixture needs a new file, create it empty before building the tool.

## Miri

From `rust/` on the build host, install the Miri toolchain and prepare its sysroot once.

```bash
rustup toolchain install nightly-2026-12-19 --profile minimal --component miri,rust-src
cargo +nightly-2026-12-19 miri setup
```

`cargo xtask ci` runs the following command on the host.

```bash
MIRIFLAGS=-Zmiri-strict-provenance cargo +nightly-2026-12-19 miri test --locked --lib \
  -p lg1xx-isa -p lg1xx-compiler-core -p lg1xx-hw \
  -p lg1xx-winsys -p lg1xx-capi -p drm-gsgpu -- --test-threads=1
```

Miri keeps isolation on. The `lg1xx-*` device tests duplicate standard input without reading it.
Under Miri the winsys ioctl wrapper returns `ENOTTY`, as on `/dev/null`.
Run one test at a time to keep independent devices out of the Linux file comparison path.
The `lg1xx-capi` context test wraps buffer handles to check that the borrowed
device survives a fence lookup with its reference count unchanged.

Native CI still runs the Linux file identity, shared VA, ioctl and post-unmap checks,
the source scan, the C layout probes and the `drm-gsgpu` test of ids read with `strtol`.
Miri skips these tests because they require system calls, files, a C library function
that Miri lacks or a compiler outside the isolated test environment.

Three compiler stress tests take minutes each under Miri. They cover the 32,768-word
branch offset and register pressure with 103 and 104 live values. CI runs them on
the host, the Mesa minimum and LoongArch under QEMU. To run just those tests under
Miri, use the command above with only `-p lg1xx-compiler-core` and add `--ignored`
after `--test-threads=1`.

## Rules

- The toolchain is pinned in `rust-toolchain.toml`. A test keeps its major.minor equal to the workspace `rust-version`. Workspace lints deny every clippy `all`, `pedantic` and `cargo` warning.
- Crates in the `mesa` profile set the `rust-version` that `MESA_RUST_VERSION` in `crates/xtask/src/ci.rs` names. They must build and pass their tests on that toolchain for the host, and type-check on it for LoongArch. They use edition 2024 for the package and every target, and have no build script, no normal dependency except crates of the profile and crates on the `MESA_VENDED` list in `crates/xtask/src/ci.rs`, and no `[features]`. `ci` enforces each of those four rules. `build/recipes/dev-env/setup.sh` brings the capi chain under Mesa's meson up to date on every run (delete `build/trees/mesa-lg1xx-build/.crates` after a hand-run ninja), and `build/recipes/mesa-rust-probe/probe.sh` checks the result by hand. `ci` runs the archive comparison described above and checks the capi `rust_abi` in the driver `meson.build` (`src/userspace/mesa-lg1xx/src/gallium/drivers/lg1xx/meson.build`), the `mesa_rust_toolchain` and `mesa_rust_target` pins in `setup.sh`, and that the `link_with` and `dependencies` lists of each chain crate in that `meson.build` equal its normal cargo dependencies.
- No `#[allow]`. Use `#[expect(lint, reason = "...")]` on the smallest item.
- The one exception is a generated-bindings crate. `lg1xx-nir-bindings` holds bindgen output, so it does not inherit the workspace lints and carries a crate-level `#![allow]` for the lints bindgen output trips, listed in `src/lib.rs`. Its `Cargo.toml` carries an empty `[lints]` table, cargo's marker for a deliberate opt-out, and no ci gate decides which crates may opt out, so that stays a convention: keep generated crates out of the strict set and hand-written crates in it.
- `lg1xx-parity` is a standalone workspace root outside `crates/*` with an empty `[workspace]`, so it cannot inherit the workspace lints at all. `ci` runs a default clippy and fmt step on it on the host. The workspace restriction lints (unwrap_used, expect_used, print_stdout) do not apply, and its replay bin prints to stdout by design.
