//! The LG110 descriptor and constant arena.
//!
//! This module ports the `lg1xx_arena.c` accessors and write functions block
//! for block, C `:89` to `:316`, the descriptor and constant arena the context
//! writes shader code, shader resource descriptors, VBO vertex-fetch SRDs and
//! rebased imported VAs into. The create (`:36` to `:70`), destroy (`:72` to
//! `:87`) and bo (`:95` to `:99`) functions need the winsys and land with the
//! winsys slice (P6). The declarations are at `lg1xx_arena.h:50` to `:105`. The
//! functions are called from `lg1xx_context.c` at the arena create (`:238`), the
//! rebase of an imported snapshot (`:258`), the shader and descriptor writes
//! (`:275`, `:277`, `:281`, `:283`), the VBO SRD writes (`:3194`, `:3885`) and
//! the arena destroy (`:7252`).
//!
//! # Mirror design
//!
//! `lg1xx-hw` is `no_std` with `forbid(unsafe_code)` and depends only on the
//! workspace parse crate `lg1xx-knobs`, so it cannot link the winsys.
//! The C `struct lg1xx_arena` (C: `lg1xx_arena.h:42`) carries a
//! `struct lg1xx_winsys *ws`, a `struct lg1xx_bo *bo`, a `void *map`,
//! a `uint64_t va` and a `uint64_t size`. The write functions read only `map`,
//! `va` and `size`, so [`Arena`] is the subset mirror of those three fields, with
//! the CPU mapping carried as a `&mut [u32]` slice, the view every C arena
//! function casts the map to (`(uint32_t *)((uint8_t *)arena->map + offset)`).
//! The `ws` and `bo` fields and the `create`, `destroy` and `bo` functions need
//! the winsys BO type, so they land with the winsys slice (P6), recorded in
//! `RUST_PORT.md`.
//!
//! The C `struct lg1xx_shader` (C: `lg1xx_shader.h:37`) is a large CSO. The
//! arena functions read only `code`, `code_size` and `config`, so [`Shader`] is
//! the subset mirror of those fields, `code` the `const uint32_t *` as `&[u32]`.
//!
//! The C `static` `lg1xx_vs_srd_allattr_chain` (C: `lg1xx_arena.c:183`) reads
//! three env knobs and is not ported here. The crate cannot read env, so
//! [`Arena::write_vbo_descs`] takes the resolved `allattr_chain` bool as a
//! parameter, the gate-as-parameter shape of the SRD and apply slices, and the
//! caller resolves the knob, the context slice (P7) or the knob table. The C
//! truth table is recorded in the [`Arena::write_vbo_descs`] doc. The C
//! `static bool warned` plus `fprintf` one-shot warning has no `no_std` stderr
//! sink, so the warning is dropped and the clamp it guards stays, the
//! `lg1xx-compiler-core` precedent for a diagnostic without a sink.
//!
//! The five `_Static_assert` at C `lg1xx_arena.c:22` to `:34` become the
//! `const _: () = assert!(...)` checks below the `LG1XX_TEX_UNIT_*` constants,
//! which pin the arena offsets against those values at `lg1xx_state.h:109` to
//! `:112` and `:117`.
//!
//! The C trusts the caller for the map size, the offset alignment and the
//! attribute array lengths. The port documents the same trusts. A map-size or
//! array-length violation panics on the slice index instead of reading out of
//! bounds like the C, the fix-UB policy in `RUST_PORT.md` 4.3, matching the
//! detile and `emit` precedents. The alignment trust is exact, not a panic: the
//! `dword` helper divides the offset by 4, and every call site offset is a
//! multiple of `0x10`, so the division is exact.

/// The shader `.text` area offset. C: `lg1xx_arena.h:23`
/// `LG1XX_ARENA_SHADER_CODE_OFFSET 0x2800`.
pub const ARENA_SHADER_CODE_OFFSET: u32 = 0x2800;

/// The FS constant colour offset, the first frame writes it here. C:
/// `lg1xx_arena.h:24` `LG1XX_ARENA_FS_OFFSET 0x2800`.
pub const ARENA_FS_OFFSET: u32 = 0x2800;

/// The VS passthrough offset, FS plus 0x400. C: `lg1xx_arena.h:25`
/// `LG1XX_ARENA_VS_OFFSET 0x2c00`.
pub const ARENA_VS_OFFSET: u32 = 0x2c00;

/// The descriptor-table entry offset, the single secondary descriptor of the
/// first frame. C: `lg1xx_arena.h:26` `LG1XX_ARENA_DESC_OFFSET 0x00e0`.
pub const ARENA_DESC_OFFSET: u32 = 0x00e0;

/// The VBO vertex-fetch buffer SRD offset, slot 84/85 target. C:
/// `lg1xx_arena.h:27` `LG1XX_ARENA_VBO_DESC_OFFSET 0x1700`.
pub const ARENA_VBO_DESC_OFFSET: u32 = 0x1700;

/// The alternate VBO SRD location, headless plus 0x200. C:
/// `lg1xx_arena.h:28` `LG1XX_ARENA_VBO_DESC_OFFSET2 0x1900`.
pub const ARENA_VBO_DESC_OFFSET2: u32 = 0x1900;

/// The closed slot 82/B target offset, the belt. C: `lg1xx_arena.h:31`
/// `LG1XX_ARENA_VBO_DESC_OFFSET3 0x1800`.
pub const ARENA_VBO_DESC_OFFSET3: u32 = 0x1800;

/// The closed slot 84/C actual offset. C: `lg1xx_arena.h:32`
/// `LG1XX_ARENA_VBO_DESC_OFFSET4 0x2b00`.
pub const ARENA_VBO_DESC_OFFSET4: u32 = 0x2b00;

/// The closed slot 82/B actual offset. C: `lg1xx_arena.h:33`
/// `LG1XX_ARENA_VBO_DESC_OFFSET5 0x2c00`.
pub const ARENA_VBO_DESC_OFFSET5: u32 = 0x2c00;

/// The FS MIMG image SRD offset, 8 dwords. C: `lg1xx_arena.h:39`
/// `LG1XX_ARENA_IMG_SRD_OFFSET 0x3400`.
pub const ARENA_IMG_SRD_OFFSET: u32 = 0x3400;

/// The FS MIMG sampler SRD offset, 4 dwords, image SRD plus 0x30. C:
/// `lg1xx_arena.h:40` `LG1XX_ARENA_SAMP_SRD_OFFSET 0x3430`.
pub const ARENA_SAMP_SRD_OFFSET: u32 = 0x3430;

/// The attribute descriptor chain slot cap, the T-VS-SRD-SGPR-ALLATTR clamp. C:
/// `lg1xx_arena.c:172` `LG1XX_ARENA_VBO_DESC_MAX 8u`. The C comment records 8 is
/// a margin over the 4-attribute floor the shader expectation implies.
const ARENA_VBO_DESC_MAX: u32 = 8;

/// The closed-source arena VA base, the imported snapshot base. C:
/// `lg1xx_arena.c:135` `closed_base 0x1010c0000ull`.
const CLOSED_ARENA_BASE: u64 = 0x1_010c_0000;

/// The closed-source arena end, the base plus 16 MB. C: `lg1xx_arena.c:136`
/// `closed_end = closed_base + (16ull << 20)`.
const CLOSED_ARENA_END: u64 = 0x1_020c_0000;

/// The `LG1XX_TEX_UNIT_*` image and sampler SRD offsets and sizes the arena
/// static asserts compare against. C: `lg1xx_state.h:109` to `:112` and `:117`,
/// public header defines, mirrored here so the compile-time asserts below pin
/// the two headers against each other.
pub const TEX_UNIT_IMG_SRD_OFF: u32 = 0x3400;
pub const TEX_UNIT_SAMP_SRD_OFF: u32 = 0x3430;
pub const TEX_UNIT_IMG_SRD_DWORDS: u32 = 8;
pub const TEX_UNIT_SAMP_SRD_DWORDS: u32 = 4;
pub const TEX_UNIT_SRD_STRIDE: u32 = 0x40;

// The five C _Static_assert at lg1xx_arena.c:22 to :34, compile-time here.
const _: () = assert!(ARENA_IMG_SRD_OFFSET == TEX_UNIT_IMG_SRD_OFF);
const _: () = assert!(ARENA_SAMP_SRD_OFFSET == TEX_UNIT_SAMP_SRD_OFF);
const _: () = assert!(TEX_UNIT_IMG_SRD_DWORDS * 4 == 0x20);
const _: () = assert!(TEX_UNIT_SAMP_SRD_DWORDS * 4 == 0x10);
const _: () = assert!(
    TEX_UNIT_SAMP_SRD_OFF - TEX_UNIT_IMG_SRD_OFF + TEX_UNIT_SAMP_SRD_DWORDS * 4
        <= TEX_UNIT_SRD_STRIDE
);

/// Mirror of the C `struct lg1xx_arena` subset, the three fields the write
/// functions read. C: `lg1xx_arena.h:42`. The `ws` and `bo` fields land with the
/// winsys slice (P6). `map` is the CPU mapping, carried as the `uint32_t` view
/// every C arena function casts it to. `va` is the GPU VA base and `size` the
/// byte size, both `uint64_t`.
#[derive(Debug)]
pub struct Arena<'a> {
    /// The `void *map` CPU mapping, the `uint32_t` view. C: `lg1xx_arena.h:45`.
    pub map: &'a mut [u32],
    /// The `uint64_t va` GPU VA base. C: `lg1xx_arena.h:46`.
    pub va: u64,
    /// The `uint64_t size` byte size. C: `lg1xx_arena.h:47`.
    pub size: u64,
}

/// Mirror of the C `struct lg1xx_shader` subset, the three fields the arena
/// functions read. C: `lg1xx_shader.h:37`. `code` is the `const uint32_t *`
/// `.text` dwords, `code_size` the `unsigned` byte size and `config` the
/// `uint32_t config[10]` `.LoongGPU.config`. The other CSO fields land with the
/// context slice (P7).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shader<'a> {
    /// The `const uint32_t *code` `.text` dwords, little-endian. C:
    /// `lg1xx_shader.h:38`.
    pub code: &'a [u32],
    /// The `unsigned code_size` byte size. C: `lg1xx_shader.h:41`. The compile
    /// product sets it to `num_dwords * 4` (`lg1xx_compiler.h:159`,
    /// `lg1xx_oracle.h:45`), so a whole number of dwords.
    pub code_size: u32,
    /// The `uint32_t config[10]` `.LoongGPU.config`. C: `lg1xx_shader.h:57`.
    pub config: [u32; 10],
}

/// The C `(uint32_t *)((uint8_t *)map + offset)` cast, the dword index of a byte
/// offset. The C arena offsets are 4-aligned, so the division is exact, and a
/// non-aligned offset would be a misaligned `uint32_t *` in the C too.
fn dword(off: u64) -> usize {
    // INFALLIBLE: every target this crate builds for has a 64-bit usize, and a
    // u64 byte offset divided by 4 stays below 2^62, so try_from holds.
    usize::try_from(off / 4).unwrap_or(usize::MAX)
}

/// The C `BUILD_SRD` macro at `lg1xx_arena.c:214`, the four-word buffer SRD
/// `{base_lo, base_hi | stride<<16, num_records, format}`. The C writes a shared
/// `srd[4]` and memcpy's it, the port returns the four words per call, the same
/// behavior. The `base_hi` word is masked to 8 bits (T-INDEXED-DRAW (a), C
/// `:217`), and `stride << 16` wraps like the C `uint32_t` shift.
fn build_srd(base: u64, stride: u32, nrec: u32, fmt: u32) -> [u32; 4] {
    [
        // INFALLIBLE: the mask clears the high word, so try_from holds.
        u32::try_from(base & 0xffff_ffff).unwrap_or(u32::MAX),
        // INFALLIBLE: a u64 shifted right by 32 is below 2^32, so try_from holds.
        (u32::try_from(base >> 32).unwrap_or(u32::MAX) & 0xff) | (stride << 16),
        nrec,
        fmt,
    ]
}

impl Arena<'_> {
    /// C: `lg1xx_arena.c:89` `lg1xx_arena_va`, declared `lg1xx_arena.h:53`. The
    /// GPU VA base of the arena.
    #[must_use]
    pub fn va(&self) -> u64 {
        self.va
    }

    /// C: `lg1xx_arena.c:101` `lg1xx_arena_write_shader`, declared
    /// `lg1xx_arena.h:57`. Copy a shader's `.text` at `(va_base + offset)` and
    /// return the shader's GPU VA. The C `memcpy` copies `code_size` bytes, and
    /// the compile product sets `code_size` to `num_dwords * 4`
    /// (`lg1xx_compiler.h:159`, `lg1xx_oracle.h:45`), so the copy is
    /// `code_size / 4` whole dwords, byte-identical under that invariant. The C
    /// trusts the caller for the map size and the offset alignment, the port
    /// documents the same trusts.
    #[must_use]
    pub fn write_shader(&mut self, offset: u64, sh: &Shader) -> u64 {
        let dst = &mut self.map[dword(offset)..];
        // INFALLIBLE: every target this crate builds for has a 64-bit usize, and
        // a u32 code size divided by 4 stays below 2^30, so try_from holds.
        let n = usize::try_from(sh.code_size / 4).unwrap_or(usize::MAX);
        dst[..n].copy_from_slice(&sh.code[..n]);
        self.va.wrapping_add(offset)
    }

    /// C: `lg1xx_arena.c:112` `lg1xx_arena_write_shader_desc`, declared
    /// `lg1xx_arena.h:68`. Write the 4-dword shader resource descriptor at
    /// `(va_base + offset)`: the `.text` base VA low and high words, then RSRC1
    /// `config[1]` and RSRC2 `config[3]`. The C comment at `:119` to `:125` names
    /// the GCN `SPI_SHADER_PGM_*` register order and the config source.
    pub fn write_shader_desc(&mut self, offset: u64, target_va: u64, sh: &Shader) {
        let dst = &mut self.map[dword(offset)..];
        // INFALLIBLE: the mask clears the high word, so try_from holds.
        dst[0] = u32::try_from(target_va & 0xffff_ffff).unwrap_or(u32::MAX);
        // INFALLIBLE: a u64 shifted right by 32 is below 2^32, so try_from holds.
        dst[1] = u32::try_from(target_va >> 32).unwrap_or(u32::MAX);
        dst[2] = sh.config[1];
        dst[3] = sh.config[3];
    }

    /// C: `lg1xx_arena.c:132` `lg1xx_arena_rebase_imported`, declared
    /// `lg1xx_arena.h:105`. After an imported closed-source snapshot (16 MB, VA
    /// base `0x1010c0000`) is loaded byte for byte, rebase the arena-internal
    /// absolute VAs it carries. Scan every `(lo, hi)` dword pair whose `base_hi`
    /// byte equals 1 and whose base VA falls inside the closed 16 MB window, and
    /// rewrite the low word to this arena's base plus the same offset. The VBO
    /// fetch SRD base (`0x102110000`, a separate BO) is outside the window and
    /// stays untouched, patched by [`Arena::write_vbo_desc`] in the draw path.
    ///
    /// The C guard `!arena || !arena->map || arena->map == MAP_FAILED ||
    /// !arena->va` collapses to the `va` check: the arena is a reference, the map
    /// is a slice, never null and never `MAP_FAILED`, and `va` is a `u64`. The C
    /// trusts the caller for the map size, `size / 4` dwords, the port documents
    /// the same trust.
    pub fn rebase_imported(&mut self) {
        if self.va == 0 {
            return;
        }
        let num = self.size / 4;
        for i in 0..num.saturating_sub(1) {
            // INFALLIBLE: every target this crate builds for has a 64-bit usize,
            // and the loop index stays below 2^62, so try_from holds.
            let idx = usize::try_from(i).unwrap_or(usize::MAX);
            let hi = self.map[idx + 1];
            let base = (u64::from(hi & 0xff) << 32) | u64::from(self.map[idx]);
            if (hi & 0xff) == 1 && (CLOSED_ARENA_BASE..CLOSED_ARENA_END).contains(&base) {
                let off = base - CLOSED_ARENA_BASE;
                // INFALLIBLE: the mask clears the high word, so try_from holds.
                self.map[idx] =
                    u32::try_from((self.va.wrapping_add(off)) & 0xffff_ffff).unwrap_or(u32::MAX);
            }
        }
    }

    /// C: `lg1xx_arena.c:160` `lg1xx_arena_write_vbo_desc`, declared
    /// `lg1xx_arena.h:75`. The single-attribute VBO SRD wrapper, forwards to
    /// [`Arena::write_vbo_descs`] with `count == 1`. The C signature has no gate
    /// parameter because the C reads the env inside `write_vbo_descs`, so the
    /// port adds `allattr_chain` here and there, the gate-as-parameter shape, a
    /// recorded divergence from the C signature. With `count == 1` the gate is
    /// dead (the early return runs before the C reads it), so the value does not
    /// change the write.
    pub fn write_vbo_desc(
        &mut self,
        vbo_va: u64,
        stride: u32,
        num_records: u32,
        format: u32,
        allattr_chain: bool,
    ) {
        self.write_vbo_descs(
            &[vbo_va],
            &[stride],
            &[num_records],
            &[format],
            1,
            allattr_chain,
        );
    }

    /// C: `lg1xx_arena.c:196` `lg1xx_arena_write_vbo_descs`, declared
    /// `lg1xx_arena.h:89`. The multi-attribute VBO SRD writer, one 4-dword buffer
    /// SRD per attribute, each with its own base and `num_records`. The landing:
    /// attr0 to the `DESC_C` locations `0x1700`, `0x1900` and `0x2b00` (slot
    /// 84/85 to VS `s[8:9]`), attr1 to the single-chain C+0x10 `0x1710` and
    /// `0x2b10`, and the `DESC_B` locations `0x1800` and `0x2c00` (slot 82/83 to
    /// `s[6:7]`) stay all-zero for `count >= 2` (the closed 2attr semantics, that
    /// area is unused). `count == 1` writes attr0 to all five legacy offsets, the
    /// byte-identical single-attr path. `count > 2` writes attr2 to C+0x20
    /// `0x1720` and `0x2b20`.
    ///
    /// The `allattr_chain` parameter is the resolved C `lg1xx_vs_srd_allattr_chain`
    /// (`lg1xx_arena.c:183`), which ORs three env knobs: `on_a` from
    /// `LG1XX_VS_SRD_SGPR_ALLATTR` (default on, only an explicit leading `0`
    /// turns it off), `on_c` from `LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY` (default off)
    /// and `on_g` from `LG1XX_VS_SRD_ALLATTR_SGPR_ONLY` (default off), with
    /// `chain = (on_a && !on_g) || on_c`. All unset gives `true`, the shipped
    /// default. When the chain is on and `count > 2`, attributes 2 to `count - 1`
    /// are written to the single-chain C+0x10*a locations, clamped to
    /// `ARENA_VBO_DESC_MAX` 8 with the C one-shot warning dropped (no `no_std`
    /// stderr sink). The C trusts the caller for the attribute array lengths, the
    /// port documents the same trust and a violation panics on the slice index.
    pub fn write_vbo_descs(
        &mut self,
        attr_base_va: &[u64],
        attr_stride: &[u32],
        attr_num_records: &[u32],
        attr_format: &[u32],
        count: u32,
        allattr_chain: bool,
    ) {
        if count == 0 {
            return;
        }

        let offs_c = [
            ARENA_VBO_DESC_OFFSET,
            ARENA_VBO_DESC_OFFSET2,
            ARENA_VBO_DESC_OFFSET4,
        ];
        let offs_b = [ARENA_VBO_DESC_OFFSET3, ARENA_VBO_DESC_OFFSET5];
        let offs_c1 = [ARENA_VBO_DESC_OFFSET + 0x10, ARENA_VBO_DESC_OFFSET4 + 0x10];

        // attr0 to the DESC_C locations. C: `lg1xx_arena.c:246` to `:250`.
        let srd = build_srd(
            attr_base_va[0],
            attr_stride[0],
            attr_num_records[0],
            attr_format[0],
        );
        for i in 0..3 {
            let dst = &mut self.map[dword(u64::from(offs_c[i]))..];
            dst[..4].copy_from_slice(&srd);
        }

        // count == 1 also covers the DESC_B locations with the single SRD, the
        // legacy byte-identical path. C: `lg1xx_arena.c:251` to `:258`.
        if count == 1 {
            for i in 0..2 {
                let dst = &mut self.map[dword(u64::from(offs_b[i]))..];
                dst[..4].copy_from_slice(&srd);
            }
            return;
        }

        // DESC_B stays all-zero for count >= 2, the closed 2attr semantics. C:
        // `lg1xx_arena.c:260` to `:267`.
        for i in 0..2 {
            let dst = &mut self.map[dword(u64::from(offs_b[i]))..];
            dst[..4].copy_from_slice(&[0, 0, 0, 0]);
        }

        // attr1 to the single-chain C+0x10 locations. C: `lg1xx_arena.c:269` to
        // `:274`.
        let srd = build_srd(
            attr_base_va[1],
            attr_stride[1],
            attr_num_records[1],
            attr_format[1],
        );
        for i in 0..2 {
            let dst = &mut self.map[dword(u64::from(offs_c1[i]))..];
            dst[..4].copy_from_slice(&srd);
        }

        // attr2 to C+0x20. C: `lg1xx_arena.c:276` to `:283`.
        if count > 2 {
            let srd = build_srd(
                attr_base_va[2],
                attr_stride[2],
                attr_num_records[2],
                attr_format[2],
            );
            let dst = &mut self.map[dword(u64::from(ARENA_VBO_DESC_OFFSET + 0x20))..];
            dst[..4].copy_from_slice(&srd);
            let dst = &mut self.map[dword(u64::from(ARENA_VBO_DESC_OFFSET4 + 0x20))..];
            dst[..4].copy_from_slice(&srd);
        }

        // T-VS-SRD-SGPR-ALLATTR: generalize attr2 to attr2..count-1 when the
        // chain gate is on. C: `lg1xx_arena.c:285` to `:313`.
        if allattr_chain && count > 2 {
            let mut n = count;
            if n > ARENA_VBO_DESC_MAX {
                n = ARENA_VBO_DESC_MAX;
            }
            for a in 2..n {
                // INFALLIBLE: every target this crate builds for has a usize of at
                // least 32 bits, so a u32 index fits, try_from holds.
                let idx = usize::try_from(a).unwrap_or(usize::MAX);
                let srd = build_srd(
                    attr_base_va[idx],
                    attr_stride[idx],
                    attr_num_records[idx],
                    attr_format[idx],
                );
                let dst = &mut self.map[dword(u64::from(ARENA_VBO_DESC_OFFSET + 0x10 * a))..];
                dst[..4].copy_from_slice(&srd);
                let dst = &mut self.map[dword(u64::from(ARENA_VBO_DESC_OFFSET4 + 0x10 * a))..];
                dst[..4].copy_from_slice(&srd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test mapping size, 0xc00 dwords, covers every byte offset the arena
    /// functions write, up to 0x2c0c.
    const TEST_DWORDS: usize = 0xc00;

    #[test]
    fn arena_offsets_match_the_c_header() {
        assert_eq!(ARENA_SHADER_CODE_OFFSET, 0x2800);
        assert_eq!(ARENA_FS_OFFSET, 0x2800);
        assert_eq!(ARENA_VS_OFFSET, 0x2c00);
        assert_eq!(ARENA_DESC_OFFSET, 0x00e0);
        assert_eq!(ARENA_VBO_DESC_OFFSET, 0x1700);
        assert_eq!(ARENA_VBO_DESC_OFFSET2, 0x1900);
        assert_eq!(ARENA_VBO_DESC_OFFSET3, 0x1800);
        assert_eq!(ARENA_VBO_DESC_OFFSET4, 0x2b00);
        assert_eq!(ARENA_VBO_DESC_OFFSET5, 0x2c00);
        assert_eq!(ARENA_IMG_SRD_OFFSET, 0x3400);
        assert_eq!(ARENA_SAMP_SRD_OFFSET, 0x3430);
        assert_eq!(ARENA_VBO_DESC_MAX, 8);
        assert_eq!(CLOSED_ARENA_BASE, 0x1_010c_0000);
        assert_eq!(CLOSED_ARENA_END, 0x1_020c_0000);
    }

    #[test]
    fn va_returns_the_base() {
        let mut buf = [0u32; TEST_DWORDS];
        let arena = Arena {
            map: &mut buf,
            va: 0x1_0000_0000,
            size: 64,
        };
        assert_eq!(arena.va(), 0x1_0000_0000);
    }

    #[test]
    fn write_shader_copies_the_code_and_returns_the_va() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0x1_0000_0000,
            size: 64,
        };
        let sh = Shader {
            code: &[0xdead_beef, 0x1234_5678],
            code_size: 8,
            config: [0; 10],
        };
        let va = arena.write_shader(0x100, &sh);
        assert_eq!(va, 0x1_0000_0000 + 0x100);
        assert_eq!(arena.map[0x100 / 4], 0xdead_beef);
        assert_eq!(arena.map[0x100 / 4 + 1], 0x1234_5678);
    }

    #[test]
    fn write_shader_desc_writes_the_four_words() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        let sh = Shader {
            code: &[],
            code_size: 0,
            config: [
                0x1111_1111,
                0x2222_2222,
                0x3333_3333,
                0x4444_4444,
                0x5555_5555,
                0x6666_6666,
                0x7777_7777,
                0x8888_8888,
                0x9999_9999,
                0xaaaa_aaaa,
            ],
        };
        arena.write_shader_desc(0xe0, 0x1_0000_3c00, &sh);
        assert_eq!(arena.map[0xe0 / 4], 0x0000_3c00);
        assert_eq!(arena.map[0xe0 / 4 + 1], 0x0000_0001);
        assert_eq!(arena.map[0xe0 / 4 + 2], 0x2222_2222);
        assert_eq!(arena.map[0xe0 / 4 + 3], 0x4444_4444);
    }

    #[test]
    fn rebase_imported_rebases_the_window_and_skips_outside() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0x2_0000_0000,
            size: 64,
        };
        // Inside the closed window: base 0x1_010c_3c00, hi byte 1.
        arena.map[0] = 0x010c_3c00;
        arena.map[1] = 0x0000_0001;
        // Outside the window: base 0x1_0211_0000, a separate BO, untouched.
        arena.map[2] = 0x0211_0000;
        arena.map[3] = 0x0000_0001;
        arena.rebase_imported();
        assert_eq!(arena.map[0], 0x0000_3c00);
        assert_eq!(arena.map[1], 0x0000_0001);
        assert_eq!(arena.map[2], 0x0211_0000);
        assert_eq!(arena.map[3], 0x0000_0001);
    }

    #[test]
    fn rebase_imported_skips_when_va_is_zero() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.map[0] = 0x010c_3c00;
        arena.map[1] = 0x0000_0001;
        arena.rebase_imported();
        assert_eq!(arena.map[0], 0x010c_3c00);
    }

    #[test]
    fn write_vbo_desc_forwards_the_single_attribute() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_desc(0x1_0000_1000, 8, 0x1000, 0x1234, true);
        // attr0 lands at all five legacy offsets.
        for &off in &[
            ARENA_VBO_DESC_OFFSET,
            ARENA_VBO_DESC_OFFSET2,
            ARENA_VBO_DESC_OFFSET3,
            ARENA_VBO_DESC_OFFSET4,
            ARENA_VBO_DESC_OFFSET5,
        ] {
            let i = usize::try_from(off / 4).unwrap_or(usize::MAX);
            assert_eq!(arena.map[i], 0x0000_1000, "off {off:#x} lo");
            assert_eq!(arena.map[i + 1], 0x0008_0001, "off {off:#x} hi");
            assert_eq!(arena.map[i + 2], 0x0000_1000, "off {off:#x} nrec");
            assert_eq!(arena.map[i + 3], 0x0000_1234, "off {off:#x} fmt");
        }
    }

    #[test]
    fn write_vbo_descs_count_zero_writes_nothing() {
        let mut buf = [0u32; TEST_DWORDS];
        buf.fill(0xdead_beef);
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_descs(
            &[0x1_0000_1000, 0x1_0000_2000],
            &[8, 12],
            &[0x1000, 0x800],
            &[0x1234, 0x5678],
            0,
            true,
        );
        let i = usize::try_from(ARENA_VBO_DESC_OFFSET / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[i], 0xdead_beef);
    }

    #[test]
    fn write_vbo_descs_count_one_writes_attr0_to_all_five() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_descs(&[0x1_0000_1000], &[8], &[0x1000], &[0x1234], 1, true);
        for &off in &[
            ARENA_VBO_DESC_OFFSET,
            ARENA_VBO_DESC_OFFSET2,
            ARENA_VBO_DESC_OFFSET3,
            ARENA_VBO_DESC_OFFSET4,
            ARENA_VBO_DESC_OFFSET5,
        ] {
            let i = usize::try_from(off / 4).unwrap_or(usize::MAX);
            assert_eq!(arena.map[i], 0x0000_1000, "off {off:#x} lo");
            assert_eq!(arena.map[i + 1], 0x0008_0001, "off {off:#x} hi");
            assert_eq!(arena.map[i + 2], 0x0000_1000, "off {off:#x} nrec");
            assert_eq!(arena.map[i + 3], 0x0000_1234, "off {off:#x} fmt");
        }
    }

    #[test]
    fn write_vbo_descs_count_two_writes_attr0_attr1_and_zeros_desc_b() {
        let mut buf = [0u32; TEST_DWORDS];
        // Sentinel so the DESC_B zeroing is observable, the count_zero test idiom.
        buf.fill(0xdead_beef);
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_descs(
            &[0x1_0000_1000, 0x1_0000_2000],
            &[8, 12],
            &[0x1000, 0x800],
            &[0x1234, 0x5678],
            2,
            true,
        );
        // attr0 at the DESC_C locations.
        let c = usize::try_from(ARENA_VBO_DESC_OFFSET / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c], 0x0000_1000);
        assert_eq!(arena.map[c + 1], 0x0008_0001);
        assert_eq!(arena.map[c + 2], 0x0000_1000);
        assert_eq!(arena.map[c + 3], 0x0000_1234);
        // DESC_B stays all-zero at both locations.
        let b = usize::try_from(ARENA_VBO_DESC_OFFSET3 / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[b], 0);
        assert_eq!(arena.map[b + 1], 0);
        assert_eq!(arena.map[b + 2], 0);
        assert_eq!(arena.map[b + 3], 0);
        let b2 = usize::try_from(ARENA_VBO_DESC_OFFSET5 / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[b2], 0);
        assert_eq!(arena.map[b2 + 1], 0);
        assert_eq!(arena.map[b2 + 2], 0);
        assert_eq!(arena.map[b2 + 3], 0);
        // attr1 at the single-chain C+0x10 locations, both.
        let c1 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x10) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c1], 0x0000_2000);
        assert_eq!(arena.map[c1 + 1], 0x000c_0001);
        assert_eq!(arena.map[c1 + 2], 0x0000_0800);
        assert_eq!(arena.map[c1 + 3], 0x0000_5678);
        let c1b = usize::try_from((ARENA_VBO_DESC_OFFSET4 + 0x10) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c1b], 0x0000_2000);
        assert_eq!(arena.map[c1b + 1], 0x000c_0001);
        assert_eq!(arena.map[c1b + 2], 0x0000_0800);
        assert_eq!(arena.map[c1b + 3], 0x0000_5678);
    }

    #[test]
    fn write_vbo_descs_count_three_writes_attr2() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_descs(
            &[0x1_0000_1000, 0x1_0000_2000, 0x1_0000_3000],
            &[8, 12, 16],
            &[0x1000, 0x800, 0x400],
            &[0x1234, 0x5678, 0x9abc],
            3,
            false,
        );
        // attr2 at C+0x20.
        let c2 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x20) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c2], 0x0000_3000);
        assert_eq!(arena.map[c2 + 1], 0x0010_0001);
        assert_eq!(arena.map[c2 + 2], 0x0000_0400);
        assert_eq!(arena.map[c2 + 3], 0x0000_9abc);
        let c2b = usize::try_from((ARENA_VBO_DESC_OFFSET4 + 0x20) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c2b], 0x0000_3000);
    }

    #[test]
    fn write_vbo_descs_gate_off_at_count_four_leaves_attr3_unwritten() {
        let mut buf = [0u32; TEST_DWORDS];
        // Sentinel fill so the gate-skipped attr3 slot stays observable.
        buf.fill(0xdead_beef);
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        arena.write_vbo_descs(
            &[0x1_0000_1000, 0x1_0000_2000, 0x1_0000_3000, 0x1_0000_4000],
            &[8, 12, 16, 20],
            &[0x1000, 0x800, 0x400, 0x200],
            &[0x1234, 0x5678, 0x9abc, 0xdef0],
            4,
            false,
        );
        // attr0, attr1 and attr2 land, the count>2 block writes attr2.
        let c = usize::try_from(ARENA_VBO_DESC_OFFSET / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c], 0x0000_1000);
        let c1 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x10) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c1], 0x0000_2000);
        let c2 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x20) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[c2], 0x0000_3000);
        // The gate is off, so attr3 at C+0x30 stays unwritten on both sides.
        let a3 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x30) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[a3], 0xdead_beef);
        let a3b = usize::try_from((ARENA_VBO_DESC_OFFSET4 + 0x30) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[a3b], 0xdead_beef);
    }

    #[test]
    fn write_vbo_descs_allattr_chain_clamps_to_eight() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        let base: [u64; 10] = [
            0x1_0000_1000,
            0x1_0000_2000,
            0x1_0000_3000,
            0x1_0000_4000,
            0x1_0000_5000,
            0x1_0000_6000,
            0x1_0000_7000,
            0x1_0000_8000,
            0x1_0000_9000,
            0x1_0000_a000,
        ];
        let stride = [8u32; 10];
        let nrec = [0x1000u32; 10];
        let fmt = [0x1234u32; 10];
        arena.write_vbo_descs(&base, &stride, &nrec, &fmt, 10, true);
        // The clamp stops at a=7, so C+0x10*7 = 0x1770 carries attr7, base
        // 0x1_0000_8000.
        let a7 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x10 * 7) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[a7], 0x0000_8000);
        // The X11 side carries attr7 too.
        let a7b = usize::try_from((ARENA_VBO_DESC_OFFSET4 + 0x10 * 7) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[a7b], 0x0000_8000);
        // a=8 is clamped away, so C+0x10*8 = 0x1780 stays zero.
        let a8 = usize::try_from((ARENA_VBO_DESC_OFFSET + 0x10 * 8) / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[a8], 0);
    }

    #[test]
    fn build_srd_masks_the_dirty_base_high_bits() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
            size: 64,
        };
        // A base with a dirty bit above bit 39 (bit 40 set) must not leak into
        // srd[1]'s address byte. C: lg1xx_arena.c:217-219, T-INDEXED-DRAW (a).
        arena.write_vbo_descs(&[0x0100_0001_0000], &[8], &[0x1000], &[0x1234], 1, true);
        let i = usize::try_from(ARENA_VBO_DESC_OFFSET / 4).unwrap_or(usize::MAX);
        assert_eq!(arena.map[i], 0x0001_0000);
        assert_eq!(arena.map[i + 1], 0x0008_0000);
    }

    #[test]
    fn rebase_imported_probes_the_window_edges() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0x2_0000_1000,
            size: 64,
        };
        // closed_base inclusive: 0x1_010c_0000, off 0, rebases to va & 0xffffffff.
        arena.map[0] = 0x010c_0000;
        arena.map[1] = 0x0000_0001;
        // closed_end exclusive: 0x1_020c_0000, not rebased.
        arena.map[2] = 0x020c_0000;
        arena.map[3] = 0x0000_0001;
        // Below closed_base: 0x1_010b_0000, not rebased.
        arena.map[4] = 0x010b_0000;
        arena.map[5] = 0x0000_0001;
        arena.rebase_imported();
        assert_eq!(arena.map[0], 0x0000_1000);
        assert_eq!(arena.map[2], 0x020c_0000);
        assert_eq!(arena.map[4], 0x010b_0000);
    }

    /// `write_shader` wraps the arena VA like the C `uint64_t` addition, so an
    /// arena VA near `u64::MAX` wraps instead of panicking in a debug build.
    /// C anchor: `u64::MAX` with offset 0x100 wraps to 0x000000ff.
    #[test]
    fn write_shader_wraps_the_arena_va() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: u64::MAX,
            size: 64,
        };
        let sh = Shader {
            code: &[0xdead_beef],
            code_size: 4,
            config: [0; 10],
        };
        assert_eq!(arena.write_shader(0x100, &sh), 0x0000_00ff);
    }

    /// `rebase_imported` wraps the arena VA like the C `uint64_t` addition, so
    /// an arena VA near `u64::MAX` wraps instead of panicking in a debug build.
    /// C anchor: `u64::MAX` with off 0x3c00 wraps to 0x00003bff.
    #[test]
    fn rebase_imported_wraps_the_arena_va() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: u64::MAX,
            size: 64,
        };
        // In-window base 0x1_010c_3c00, off 0x3c00.
        arena.map[0] = 0x010c_3c00;
        arena.map[1] = 0x0000_0001;
        arena.rebase_imported();
        // u64::MAX + 0x3c00 wraps to 0x3bff, masked to 0x00003bff.
        assert_eq!(arena.map[0], 0x0000_3bff);
    }
}
