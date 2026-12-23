# Mesa Rust probe

Checks that both Gallium builds link the Rust winsys through the C shim in `src/gallium/winsys/lg1xx/drm`. The probe also links a second Rust static library into the LoongArch driver and calls its functions from a standalone C program under QEMU.

Run it on the build host, after `build/recipes/dev-env/setup.sh`, once per Rust toolchain. It needs the prerequisites in [`rust/README.md`](../../../rust/README.md) Prerequisites. `setup.sh` checks the Rust part (rustup, the `mesa` toolchain and target, bindgen) through `check_rust_prereqs`, with rustup on `PATH` ahead of any distro `rustc`. That check finds bindgen only. Mesa's own `meson.build` checks its version: 26.3.1 accepts 0.71.1 or newer except 0.72.0, 0.73.0 and 0.73.1.

The preflight covers the dev-env toolchain. Add the target for each other toolchain the probe runs:

```bash
rustup target add loongarch64-unknown-linux-gnu --toolchain 1.100.1
bash build/recipes/mesa-rust-probe/probe.sh 1.85.0
bash build/recipes/mesa-rust-probe/probe.sh 1.100.1
```

Run the two toolchains one after the other, not at the same time: both rebuild the same scratch source tree.

What it does:

1. Copies `build/trees/mesa-lg1xx-src` to `build/trees/mesa-rust-probe-src`. The assembled tree already turns on Mesa's Rust support for lg1xx (`with_gallium_lg1xx` in `with_any_rust`, from `plumbing.patch`) and its `src/gallium/drivers/lg1xx/meson.build` already builds the capi chain (`lg1xx_uapi`, `lg1xx_knobs`, `lg1xx_hw`, `lg1xx_log`, `lg1xx_winsys`, `lg1xx_capi`).
2. Adds one Rust static library to `src/gallium/drivers/lg1xx/meson.build`, `lg1xx_rs` with `rust_std=2024` and Mesa's Rust lint arguments, two C functions over the existing `lg1xx_uapi` target. `liblg1xx` links it alongside `_liblg1xx_capi`, and `lg1xx_screen_create` calls the probe behind `LG1XX_RS_PROBE`, so the probe code lands in `libgallium`.
3. Cross-builds Mesa with the dev env options, substituting the rust toolchain in the cross file (`rust_ld` already set to the dev env gcc wrapper by `setup.sh`).
4. Checks rustc warnings, the Rust edition, the number of C API exports in the archive and the three local probe symbols. Both the dev and probe drivers must contain local definitions of `lg1xx_rs_device_new`, `lg1xx_rs_bo_create` and `lg1xx_rs_cs_flush`. Neither may define the C VA manager entry point `lg1xx_vamgr_init`.
5. Compares both drivers to [the C driver baseline](libgallium.abi) captured before the winsys switch. The first group lists the sorted `DT_NEEDED` names from `readelf -d`. The second lists the sorted symbol types and names from `nm -D --defined-only`. Both use the C locale. Review any changes against the previous driver before updating this file.
6. Runs the standalone probe under QEMU and compares the Rust ioctl number and struct size with Mesa's C `loonggpu_drm.h`.

Result on 2026-12-23 (meson 1.12.1, bindgen 0.73.2, Mesa 26.3.1, GCC 16.2):

| Check | rustc 1.85.0 | rustc 1.100.1 |
|---|---|---|
| meson setup with Rust on, bindgen accepted | yes | yes |
| rustc warnings | 0 | 0 |
| `--edition=2024` on all seven lg1xx Rust targets | yes | yes |
| capi exports defined in `liblg1xx_capi.a` | 135 of 135 | 135 of 135 |
| Local Rust winsys functions checked in each driver, C VA manager definitions | 3 and 0 | 3 and 0 |
| Probe symbols in `libgallium` | 3, all local (`t`) | 3, all local (`t`) |
| Exported symbol differences vs the C baseline | 0 | 0 |
| `NEEDED` differences vs the C baseline | 0 | 0 |
| `libgallium` size vs the dev env build (113547368 bytes) | +6928 bytes | +366728 bytes |
| Probe under QEMU | `ioctl=0xc0206440 size=32 MATCH` | same |
