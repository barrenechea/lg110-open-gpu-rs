//! The LG110 descriptor and constant arena.
//!
//! This module ports the write functions of `lg1xx_arena.c`: shader code, shader
//! resource descriptors, VBO vertex-fetch SRDs and the rebase of an imported
//! snapshot. `arena_shim_rs.c` in the driver keeps the creation, destruction and
//! accessors, reads the env options, prints the clamp warning and calls these
//! functions through `lg1xx-capi`.
//!
//! The C trusts the caller for the map size. Here a block that does not fit in the
//! map is skipped, the memory safety rule of `RUST_PORT.md` 4.3. In the driver only
//! a shader can be that large. The byte offsets are multiples of 4, as in the C.

use lg1xx_knobs::{first_byte_zero, truthy_first_char};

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
pub const ARENA_VBO_DESC_MAX: u32 = 8;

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

/// The CPU mapping and the GPU VA base of the C `struct lg1xx_arena`
/// (`lg1xx_arena.h:42`).
#[derive(Debug)]
pub struct Arena<'a> {
    /// The whole mapping, the `uint32_t` view every C arena function casts it to.
    pub map: &'a mut [u32],
    /// The GPU VA base.
    pub va: u64,
}

/// Return whether the attribute descriptor chain is written past attribute 2. C:
/// `lg1xx_arena.c:183` `lg1xx_vs_srd_allattr_chain`.
///
/// The arguments are the values of `LG1XX_VS_SRD_SGPR_ALLATTR` (default on, only a
/// leading `0` turns it off), `LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY` and
/// `LG1XX_VS_SRD_ALLATTR_SGPR_ONLY` (both default off).
#[must_use]
pub fn vs_srd_allattr_chain(
    all: Option<&[u8]>,
    chain_only: Option<&[u8]>,
    sgpr_only: Option<&[u8]>,
) -> bool {
    (!first_byte_zero(all) && !truthy_first_char(sgpr_only)) || truthy_first_char(chain_only)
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
    /// Copy `words` to a byte offset, or nothing when they do not fit.
    fn write(&mut self, offset: u64, words: &[u32]) {
        let dst = self
            .map
            .get_mut(dword(offset)..)
            .and_then(|tail| tail.get_mut(..words.len()));
        if let Some(dst) = dst {
            dst.copy_from_slice(words);
        }
    }

    /// Copy a shader's `.text` to a byte offset and return its GPU VA. C:
    /// `lg1xx_arena.c:101` `lg1xx_arena_write_shader`.
    ///
    /// A shader that does not fit is not written at all, because a cut shader would
    /// run into whatever follows it. The C writes past the mapping.
    #[must_use]
    pub fn write_shader(&mut self, offset: u64, code: &[u32]) -> u64 {
        self.write(offset, code);
        self.va.wrapping_add(offset)
    }

    /// Write the 4-dword shader resource descriptor, the `.text` base VA then the
    /// two RSRC words. C: `lg1xx_arena.c:112` `lg1xx_arena_write_shader_desc`.
    pub fn write_shader_desc(&mut self, offset: u64, target_va: u64, rsrc1: u32, rsrc2: u32) {
        // INFALLIBLE: the mask clears the high word, so try_from holds.
        let low = u32::try_from(target_va & 0xffff_ffff).unwrap_or(u32::MAX);
        // INFALLIBLE: a u64 shifted right by 32 is below 2^32, so try_from holds.
        let high = u32::try_from(target_va >> 32).unwrap_or(u32::MAX);
        self.write(offset, &[low, high, rsrc1, rsrc2]);
    }

    /// Rebase the arena-internal absolute VAs of an imported closed-source
    /// snapshot. C: `lg1xx_arena.c:132` `lg1xx_arena_rebase_imported`.
    ///
    /// Scans every `(lo, hi)` dword pair whose `base_hi` byte equals 1 and whose
    /// base VA falls inside the closed 16 MB window, and rewrites the low word to
    /// this arena's base plus the same offset. Like the C it leaves the high word
    /// alone, so the result is wrong for an arena whose high word is not 1. The
    /// VBO fetch SRD base (`0x102110000`, a separate BO) is outside the window.
    pub fn rebase_imported(&mut self) {
        if self.va == 0 {
            return;
        }
        for high in 1..self.map.len() {
            let Some([lo, hi]) = self.map.get_mut(high - 1..=high) else {
                return;
            };
            let base = (u64::from(*hi & 0xff) << 32) | u64::from(*lo);
            if (CLOSED_ARENA_BASE..CLOSED_ARENA_END).contains(&base) {
                let rebased = self.va.wrapping_add(base - CLOSED_ARENA_BASE);
                // INFALLIBLE: the mask clears the high word, so try_from holds.
                *lo = u32::try_from(rebased & 0xffff_ffff).unwrap_or(u32::MAX);
            }
        }
    }

    /// Write one 4-dword buffer SRD per attribute. C: `lg1xx_arena.c:196`
    /// `lg1xx_arena_write_vbo_descs`.
    ///
    /// Attribute 0 goes to the `DESC_C` locations `0x1700`, `0x1900` and `0x2b00`
    /// (slot 84/85 to VS `s[8:9]`). Attribute `a` above 0 goes to `0x1700` and
    /// `0x2b00` plus `0x10 * a`. The `DESC_B` locations `0x1800` and `0x2c00` (slot
    /// 82/83 to `s[6:7]`) get attribute 0 for `count == 1` and zeros for more, the
    /// closed driver leaves them unused then. `allattr_chain` is the result of
    /// [`vs_srd_allattr_chain`]: off stops after attribute 2, on after attribute
    /// `ARENA_VBO_DESC_MAX - 1`. An attribute that a slice does not hold is skipped.
    pub fn write_vbo_descs(
        &mut self,
        attr_base_va: &[u64],
        attr_stride: &[u32],
        attr_num_records: &[u32],
        attr_format: &[u32],
        count: u32,
        allattr_chain: bool,
    ) {
        let written = count.min(if allattr_chain { ARENA_VBO_DESC_MAX } else { 3 });
        let attributes = attr_base_va
            .iter()
            .zip(attr_stride)
            .zip(attr_num_records)
            .zip(attr_format);
        for (attribute, (((&base, &stride), &records), &format)) in (0..written).zip(attributes) {
            let srd = build_srd(base, stride, records, format);
            for offset in [ARENA_VBO_DESC_OFFSET, ARENA_VBO_DESC_OFFSET4] {
                self.write(u64::from(offset + 0x10 * attribute), &srd);
            }
            if attribute == 0 {
                self.write(ARENA_VBO_DESC_OFFSET2.into(), &srd);
                let unused = if count == 1 { srd } else { [0; 4] };
                for offset in [ARENA_VBO_DESC_OFFSET3, ARENA_VBO_DESC_OFFSET5] {
                    self.write(offset.into(), &unused);
                }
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
    fn write_shader_copies_the_code_and_returns_the_va() {
        let mut buf = [0u32; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0x1_0000_0000,
        };
        let va = arena.write_shader(0x100, &[0xdead_beef, 0x1234_5678]);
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
        };
        arena.write_shader_desc(0xe0, 0x1_0000_3c00, 0x2222_2222, 0x4444_4444);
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
        };
        arena.map[0] = 0x010c_3c00;
        arena.map[1] = 0x0000_0001;
        arena.rebase_imported();
        assert_eq!(arena.map[0], 0x010c_3c00);
    }

    #[test]
    fn write_vbo_descs_count_zero_writes_nothing() {
        let mut buf = [0u32; TEST_DWORDS];
        buf.fill(0xdead_beef);
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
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
        };
        assert_eq!(arena.write_shader(0x100, &[0xdead_beef]), 0x0000_00ff);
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
        };
        // In-window base 0x1_010c_3c00, off 0x3c00.
        arena.map[0] = 0x010c_3c00;
        arena.map[1] = 0x0000_0001;
        arena.rebase_imported();
        // u64::MAX + 0x3c00 wraps to 0x3bff, masked to 0x00003bff.
        assert_eq!(arena.map[0], 0x0000_3bff);
    }

    /// Negative control: slicing in place of `get_mut` panics here.
    #[test]
    fn a_block_that_does_not_fit_is_skipped_whole() {
        let mut buf = [7; 0x2c0c / 4];
        let mut arena = Arena {
            map: &mut buf,
            va: 0x1000,
        };
        assert_eq!(arena.write_shader(0x2c04, &[1, 2, 3]), 0x3c04);
        assert_eq!(arena.write_shader(0x1_0000, &[1]), 0x1_1000);
        arena.write_shader_desc(0x2c00, 1, 2, 3);
        assert!(arena.map.iter().all(|&word| word == 7));
        assert_eq!(arena.write_shader(0x2c04, &[1, 2]), 0x3c04);
        assert_eq!(arena.map[0x2c00 / 4..], [7, 1, 2]);
        arena.write_vbo_descs(&[5], &[0], &[0], &[0], 1, true);
        assert_eq!(arena.map[0x2b00 / 4], 5);
        assert_eq!(arena.map[0x2c00 / 4..], [7, 1, 2]);
    }

    #[test]
    fn an_attribute_without_an_entry_is_skipped() {
        let mut buf = [7; TEST_DWORDS];
        let mut arena = Arena {
            map: &mut buf,
            va: 0,
        };
        arena.write_vbo_descs(&[5, 6], &[0], &[0, 0], &[0, 0], 2, true);
        assert_eq!(arena.map[0x1700 / 4..][..5], [5, 0, 0, 0, 7]);
    }

    #[test]
    fn the_chain_gate_follows_the_c_truth_table() {
        let gate = |all: Option<&str>, chain: Option<&str>, sgpr: Option<&str>| {
            vs_srd_allattr_chain(
                all.map(str::as_bytes),
                chain.map(str::as_bytes),
                sgpr.map(str::as_bytes),
            )
        };
        assert!(gate(None, None, None));
        assert!(gate(Some(""), Some(""), Some("")));
        assert!(gate(Some("no"), Some("0"), Some("0")));
        assert!(!gate(Some("0off"), None, None));
        assert!(!gate(None, None, Some("1")));
        assert!(gate(Some("0"), Some("1"), None));
        assert!(gate(None, Some("1"), Some("1")));
    }
}
