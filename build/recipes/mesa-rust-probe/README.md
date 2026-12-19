# Mesa Rust probe

Checks that the lg1xx Gallium driver's meson build compiles the Rust capi chain from `rust/` and links its archive into libgallium through `liblg1xx`'s `link_with`, that a Rust probe linked the same way lands in libgallium for LoongArch, and that a Rust staticlib is callable from C under QEMU. No C code calls the capi yet, so the linker pulls none of it into libgallium. This is the P0 Mesa check of the Rust port.

Run it on the build host, after `build/recipes/dev-env/setup.sh`, once per Rust toolchain. It needs the prerequisites in [`rust/README.md`](../../../rust/README.md) Prerequisites. `setup.sh` checks the Rust part (rustup, the `mesa` toolchain and target, bindgen) through `check_rust_prereqs`, with rustup on `PATH` ahead of any distro `rustc`. That check finds bindgen only. Mesa's own `meson.build` checks its version: 26.3.1 accepts 0.71.1 or newer except 0.72.0, 0.73.0 and 0.73.1.

The preflight covers the dev-env toolchain. Add the target for each other toolchain the probe runs:

```bash
rustup target add loongarch64-unknown-linux-gnu --toolchain 1.100.1
bash build/recipes/mesa-rust-probe/probe.sh 1.85.0
bash build/recipes/mesa-rust-probe/probe.sh 1.100.1
```

Run the two toolchains one after the other, not at the same time: both rebuild the same scratch source tree.

What it does:

1. Copies `build/trees/mesa-lg1xx-src` to `build/trees/mesa-rust-probe-src`. The assembled tree already turns on Mesa's Rust support for lg1xx (`with_gallium_lg1xx` in `with_any_rust`, from `plumbing.patch`) and its `src/gallium/drivers/lg1xx/meson.build` already builds the capi chain (`lg1xx_uapi`, `lg1xx_knobs`, `lg1xx_log`, `lg1xx_winsys`, `lg1xx_capi`).
2. Adds one Rust static library to `src/gallium/drivers/lg1xx/meson.build`, `lg1xx_rs` with `rust_std=2024` and Mesa's Rust lint arguments, two C functions over the existing `lg1xx_uapi` target. `liblg1xx` links it alongside `_liblg1xx_capi`, and `lg1xx_screen_create` calls the probe behind `LG1XX_RS_PROBE`, so the probe code lands in `libgallium`.
3. Cross-builds Mesa with the dev env options, substituting the rust toolchain in the cross file (`rust_ld` already set to the dev env gcc wrapper by `setup.sh`).
4. Reports the `libgallium` size, and fails unless there are no rustc warnings, every lg1xx Rust target uses edition 2024, `liblg1xx_capi.a` defines every `#[unsafe(no_mangle)]` export of the capi crate, the dev env `libgallium` holds no global symbol of `liblg1xx_capi.a` (a libgcc helper the archive's compiler_builtins also defines counts too, since the link cannot show which archive supplied it) and the probe `libgallium` no capi export, the probe symbols are the 3 local (`t`) ones, and there are no exported symbol differences or new `NEEDED` libraries against `build/trees/mesa-lg1xx-build`. The dev env build already links the capi chain, so those last two checks measure only the probe's own change. Then it runs a probe binary under QEMU that compares the Rust ioctl number and struct size with Mesa's C `loonggpu_drm.h`, and fails on a mismatch.

Result on 2026-12-18 (meson 1.12.1, bindgen 0.73.2, Mesa 26.3.1, GCC 16.2):

| Check | rustc 1.85.0 | rustc 1.100.1 |
|---|---|---|
| meson setup with Rust on, bindgen accepted | yes | yes |
| rustc warnings | 0 | 0 |
| `--edition=2024` on all six lg1xx Rust targets | yes | yes |
| capi exports defined in `liblg1xx_capi.a` | 67 of 67 | 67 of 67 |
| `liblg1xx_capi.a` symbols in the dev env `libgallium` (a dev env fact, the same in both runs), capi exports in the probe `libgallium` | 0 and 0 | 0 and 0 |
| Probe symbols in `libgallium` | 3, all local (`t`) | 3, all local (`t`) |
| Exported symbol differences vs the dev env build | 0 | 0 |
| New `NEEDED` libraries | 0 | 0 |
| `libgallium` size vs the dev env build (105817072 bytes) | +5864 bytes | +14208 bytes |
| Probe under QEMU | `ioctl=0xc0206440 size=32 MATCH` | same |
