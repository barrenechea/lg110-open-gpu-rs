//! The LG110 colour-buffer readback scan logic.
//!
//! This module decides whether a colour buffer has settled, the pure part of
//! `lg1xx_readback.c`: the env gate parse, the dword parse of the region knobs,
//! the sentinel convergence truth table and the one-pass scan with its verdict,
//! the legacy "every dword non-zero" or the clear-colour sentinel criterion.
//!
//! The driver calls it through `readback_shim_rs.c`. That shim waits on the
//! fence, maps the buffer, runs the barrier and the `msync`, sleeps between the
//! passes, prints the `[cb-read]` lines and keeps the scan inside the buffer.
//!
//! `forbid(unsafe_code)` holds for the whole crate.

/// The counts and the verdict of one scan pass. The C API passes it by value as
/// `struct lg1xx_rs_cb_scan`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CbScan {
    /// Dwords that are not zero.
    pub nonzero: u32,
    /// Dwords equal to the clear-colour sentinel, 0 without a sentinel.
    pub nsent: u32,
    /// Dwords that differ from the sentinel, 0 without a sentinel.
    pub covered: u32,
    /// Whether the scanned dwords meet the settle criterion.
    pub settled: bool,
}

/// Resolve a readback gate option to a bool. C: `lg1xx_readback.c:47`
/// `lg1xx_cb_gate_on`, true when the option is non-empty and its first
/// character is not `0`. `lg1xx_cb_read_gated` runs it for both the
/// `LG1XX_CB_READ` and `LG1XX_CB_SENTINEL` gates, and `None` mirrors the C
/// NULL that `os_get_option` returns when unset.
///
/// The C rule has one source, `lg1xx_env_truthy` (C `lg1xx_state_map.c:47`),
/// which `lg1xx_multidraw_enabled` calls. The C `cb_gate_on` is in another file
/// and cannot reach that static helper, so it repeats the rule inline. The Rust
/// port routes both through the single owner `lg1xx_knobs::truthy_first_char`,
/// the same `v && v[0] && v[0] != '0'` rule, and a test pins them to the same
/// truthy values. The option arrives as the encoded bytes the C `const char *`
/// reads.
#[must_use]
pub fn cb_gate_on(opt: Option<&[u8]>) -> bool {
    lg1xx_knobs::truthy_first_char(opt)
}

/// Parse a readback offset or count using the same rule as the region knobs.
#[must_use]
pub fn cb_read_parse_dw(text: &[u8]) -> Option<u32> {
    lg1xx_knobs::parse_dword(text)
}

/// The sentinel convergence truth table. C: `lg1xx_readback.c:58`
/// `lg1xx_cb_sentinel_settled`, whose full coverage test compares with the
/// constant `LG1XX_CB_DWORDS` instead of the `count` of scanned dwords. With
/// `sentinel == 0`, a transparent-black clear colour, the criterion degrades to
/// "not all zero", because `nsent` and `covered` are then indistinguishable.
/// Otherwise the frame settled when the clear colour is present and covered, or
/// when it is fully covered and the frame is not all zero. The difference from
/// the legacy criterion is that it allows alpha=0 pixels as long as the clear
/// base is still present.
#[must_use]
pub fn cb_sentinel_settled(
    nsent: u32,
    covered: u32,
    nonzero: u32,
    sentinel: u32,
    count: u32,
) -> bool {
    if sentinel == 0 {
        return nonzero > 0;
    }
    (nsent > 0 && covered > 0) || (covered == count && nonzero > 0)
}

/// Run one pass of the colour-buffer scan over `count` dwords. C:
/// `lg1xx_readback.c:223` to `:238`, and `:173` to `:176` for a region.
///
/// Calls `read` once for each index from 0, in order. The C reads a dword twice
/// in sentinel mode, which matters only if the dword changes in between.
#[must_use]
pub fn cb_scan(count: u32, sentinel: Option<u32>, mut read: impl FnMut(u32) -> u32) -> CbScan {
    let mut scan = CbScan::default();
    for index in 0..count {
        let word = read(index);
        if word != 0 {
            scan.nonzero += 1;
        }
        if let Some(sentinel) = sentinel {
            if word == sentinel {
                scan.nsent += 1;
            } else {
                scan.covered += 1;
            }
        }
    }
    scan.settled = match sentinel {
        Some(sentinel) => {
            cb_sentinel_settled(scan.nsent, scan.covered, scan.nonzero, sentinel, count)
        }
        None => scan.nonzero == count,
    };
    scan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::multidraw_enabled;

    /// `cb_gate_on` and `multidraw_enabled` both route through the single owner
    /// `lg1xx_knobs::truthy_first_char`, true when the option is non-empty and
    /// its first byte is not `0`. C: `lg1xx_readback.c:47` `lg1xx_cb_gate_on`
    /// and `lg1xx_state_map.c:2288` `lg1xx_multidraw_enabled`.
    #[test]
    fn cb_gate_on_mirrors_the_env_truthy_parse() {
        // Pin the Rust cb_gate_on and multidraw_enabled routes through the
        // lg1xx_knobs::truthy_first_char rule to the same truthy values.
        // Negative control: replacing the truthy_first_char call in cb_gate_on
        // with truthy_whole makes "00" read on, failing the !cb_gate_on assert.
        let off: [Option<&[u8]>; 6] = [
            None,
            Some(b""),
            Some(b"0"),
            Some(b"00"),
            Some(b"0x0"),
            Some(b"0abc"),
        ];
        for opt in off {
            assert!(!cb_gate_on(opt));
            assert_eq!(cb_gate_on(opt), multidraw_enabled(opt));
        }
        let on: [Option<&[u8]>; 4] = [Some(b"1"), Some(b"2"), Some(b"9"), Some(b"abc")];
        for opt in on {
            assert!(cb_gate_on(opt));
            assert_eq!(cb_gate_on(opt), multidraw_enabled(opt));
        }
    }

    /// `cb_read_parse_dw` parses a decimal or `0x`-prefixed hex dword, the base
    /// selection matching the C. C: `lg1xx_readback.c:30` `lg1xx_cb_read_parse_dw`
    /// and `:36`.
    #[test]
    fn cb_read_parse_dw_parses_decimal_and_hex() {
        assert_eq!(cb_read_parse_dw(b"0"), Some(0));
        assert_eq!(cb_read_parse_dw(b"10"), Some(10));
        assert_eq!(cb_read_parse_dw(b"161058"), Some(161_058));
        assert_eq!(cb_read_parse_dw(b"0x10"), Some(16));
        assert_eq!(cb_read_parse_dw(b"0X10"), Some(16));
        assert_eq!(cb_read_parse_dw(b"0x27522"), Some(0x27522));
        assert_eq!(cb_read_parse_dw(b"0xffffffff"), Some(0xffff_ffff));
        // "010" is decimal 10, not octal, the C base selection at readback.c:36.
        assert_eq!(cb_read_parse_dw(b"010"), Some(10));
        // A leading '+' agrees with strtoul, both sides read 5.
        assert_eq!(cb_read_parse_dw(b"+5"), Some(5));
    }

    /// `cb_read_parse_dw` rejects a trailing character, an overflow, an empty
    /// string, a sign after the `0x` prefix and the `0b` and `0o` prefixes. C:
    /// `lg1xx_readback.c:30` `lg1xx_cb_read_parse_dw`.
    #[test]
    fn cb_read_parse_dw_rejects_invalid_inputs() {
        assert_eq!(cb_read_parse_dw(b""), None);
        assert_eq!(cb_read_parse_dw(b"10abc"), None);
        assert_eq!(cb_read_parse_dw(b"0x10g"), None);
        assert_eq!(cb_read_parse_dw(b"0abc"), None);
        assert_eq!(cb_read_parse_dw(b"4294967296"), None);
        assert_eq!(cb_read_parse_dw(b"0x100000000"), None);
        // A sign after the 0x prefix, strtoul base 16 rejects it.
        assert_eq!(cb_read_parse_dw(b"0x+5"), None);
        assert_eq!(cb_read_parse_dw(b"0X+5"), None);
        // 0b and 0o prefixes are neither decimal nor hex, both sides reject.
        assert_eq!(cb_read_parse_dw(b"0b101"), None);
        assert_eq!(cb_read_parse_dw(b"0o17"), None);
    }

    #[test]
    fn cb_read_parse_dw_matches_unsigned_decimal_conversion() {
        assert_eq!(cb_read_parse_dw(b" 10"), Some(10));
        assert_eq!(cb_read_parse_dw(b"\t+5"), Some(5));
        assert_eq!(cb_read_parse_dw(b"-0"), Some(0));
        assert_eq!(cb_read_parse_dw(b"-18446744073709551615"), Some(1));
        assert_eq!(cb_read_parse_dw(b" 0xF"), None);
        assert_eq!(cb_read_parse_dw(b"18446744073709551616"), None);
    }

    const CLEAR: u32 = 0x0033_6699;

    /// `cb_sentinel_settled` returns true only when the sentinel count, covered
    /// count and nonzero count satisfy the C truth table. C: `lg1xx_readback.c:58`
    /// `lg1xx_cb_sentinel_settled`.
    #[test]
    fn cb_sentinel_settled_matches_the_truth_table() {
        for count in [16, 65_536] {
            assert!(!cb_sentinel_settled(0, 0, 0, 0, count));
            assert!(cb_sentinel_settled(0, 0, 1, 0, count));
            assert!(cb_sentinel_settled(1, 1, 2, CLEAR, count));
            assert!(!cb_sentinel_settled(0, 5, 5, CLEAR, count));
            assert!(!cb_sentinel_settled(5, 0, 5, CLEAR, count));
            assert!(cb_sentinel_settled(0, count, 1, CLEAR, count));
            assert!(!cb_sentinel_settled(0, count, 0, CLEAR, count));
            assert!(!cb_sentinel_settled(1, 0, 1, CLEAR, count));
        }
    }

    fn scan(words: &[u32], sentinel: Option<u32>) -> CbScan {
        let mut next = 0;
        let scan = cb_scan(
            u32::try_from(words.len()).unwrap(),
            sentinel,
            |index: u32| {
                let index = usize::try_from(index).unwrap();
                assert_eq!(index, next);
                next += 1;
                words[index]
            },
        );
        assert_eq!(next, words.len());
        scan
    }

    fn counts(nonzero: u32, nsent: u32, covered: u32, settled: bool) -> CbScan {
        CbScan {
            nonzero,
            nsent,
            covered,
            settled,
        }
    }

    #[test]
    fn cb_scan_reads_each_dword_once_and_settles_when_none_is_zero() {
        assert_eq!(scan(&[0, 1, CLEAR, CLEAR, 2], None), counts(4, 0, 0, false));
        assert_eq!(scan(&[3, 1, CLEAR, CLEAR, 2], None), counts(5, 0, 0, true));
    }

    /// Negative control: comparing `covered` with 65536 instead of `count` fails
    /// the fully covered case.
    #[test]
    fn cb_scan_applies_the_sentinel_criterion_to_the_scanned_dwords() {
        let clear = Some(CLEAR);
        assert_eq!(scan(&[0, 1, CLEAR, CLEAR, 2], clear), counts(4, 2, 3, true));
        assert_eq!(scan(&[CLEAR; 4], clear), counts(4, 4, 0, false));
        assert_eq!(scan(&[0, 1, 0], clear), counts(1, 0, 3, true));
        assert_eq!(scan(&[0; 3], clear), counts(0, 0, 3, false));
        assert_eq!(scan(&[0, 1, 0], Some(0)), counts(1, 2, 1, true));
        assert_eq!(scan(&[0; 3], Some(0)), counts(0, 3, 0, false));
    }
}
