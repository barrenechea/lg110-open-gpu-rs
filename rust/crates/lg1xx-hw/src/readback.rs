//! The LG110 colour-buffer readback scan logic.
//!
//! This module ports the pure scan logic of the D2 colour-buffer readback in
//! `lg1xx_readback.c`. The readback waits on the submission fence, runs a
//! `LoongArch` full barrier, `msync`s the mapped colour buffer and scans it for
//! the settle criterion, the legacy "all 65536 dwords non-zero" or the
//! clear-colour sentinel criterion. This module carries the pure parts: the
//! env gate parse, the dword offset parse for the region knob, the sentinel
//! convergence truth table and the one-pass scan that counts the nonzero and
//! sentinel dwords of the mapped buffer.
//!
//! The full readback (`lg1xx_cb_read_impl`, `lg1xx_cb_read`,
//! `lg1xx_cb_read_sentinel` and `lg1xx_cb_read_gated`) needs the winsys BO and
//! fence types, the `msync`, the `dbar`, the poll timing and the `[cb-read]`
//! diagnostic lines, so it lands with the winsys slice (P6), recorded in
//! `RUST_PORT.md` 6.3. The scan logic here is the pure core the winsys
//! readback drives.
//!
//! `forbid(unsafe_code)` holds for the whole crate.

/// The readback poll defaults. C `lg1xx_readback.h:41` `LG1XX_CB_DEADLINE_MS`
/// and `:42` `LG1XX_CB_POLL_MS`.
pub const CB_DEADLINE_MS: u32 = 15000;
pub const CB_POLL_MS: u32 = 200;

/// The render target is 256x256 BGRA8, 65536 dwords, 256 KiB.
/// C `lg1xx_readback.h:45` `LG1XX_CB_DWORDS` and `:46` `LG1XX_CB_BYTES`.
/// The C `msync` at `lg1xx_readback.c:222` reads `LG1XX_CB_BYTES` as the scan
/// buffer length, so the P6 winsys slice is the production consumer.
pub const CB_DWORDS: u32 = 65536;
pub const CB_BYTES: u32 = CB_DWORDS * 4;

/// The owned readback result. C `lg1xx_readback.h:49` to `:55`
/// `struct lg1xx_cb_read_result`. `fence_ok` and `elapsed_ms` are filled by
/// the full readback, which lands with the winsys slice.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CbReadResult {
    /// Dwords read back non-zero in the final scan.
    pub nonzero: u32,
    /// Dwords scanned, `CB_DWORDS`.
    pub total: u32,
    /// Milliseconds to convergence, or the deadline on timeout.
    pub elapsed_ms: u32,
    /// The `lg1xx_fence_wait` result for this submission.
    pub fence_ok: bool,
    /// Whether the frame settled.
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

/// Parse a decimal or `0x`-prefixed hex dword. C: `lg1xx_readback.c:30`
/// `lg1xx_cb_read_parse_dw`. Strict: the whole string must be consumed with no
/// trailing character and the value must fit a `u32`, else `None` and the
/// caller falls back to the default full-frame path. A `0x` or `0X` prefix
/// selects base 16, otherwise base 10, matching the C base selection at `:36`.
///
/// The C runs `strtoul`, which is lenient in two ways the port is not. It
/// skips leading whitespace, which the port rejects, and it reads `-0` as 0,
/// which the port rejects through `from_str_radix`. The hex arm rejects a sign
/// after the `0x` prefix, matching `strtoul`. The environment values this
/// parses are clean, so these arms are not reached.
#[must_use]
pub fn cb_read_parse_dw(s: &str) -> Option<u32> {
    let bytes = s.as_bytes();
    let hex = bytes.len() >= 2 && bytes[0] == b'0' && (bytes[1] == b'x' || bytes[1] == b'X');
    let (base, digits) = if hex { (16, &s[2..]) } else { (10, s) };
    // from_str_radix accepts a leading '+' that strtoul base 16 rejects after
    // the 0x prefix, so the hex arm rejects it to match the C.
    if hex && digits.starts_with('+') {
        return None;
    }
    u32::from_str_radix(digits, base).ok()
}

/// The sentinel convergence truth table. C: `lg1xx_readback.c:58`
/// `lg1xx_cb_sentinel_settled`. With `sentinel == 0`, a transparent-black
/// clear colour, the criterion degrades to "not all zero", because `nsent`
/// and `covered` are then indistinguishable. Otherwise the frame settled when
/// the clear colour is present and covered, or when it is fully covered and
/// the frame is not all zero. The difference from the legacy "all 65536 dwords
/// non-zero" is that it allows alpha=0 pixels as long as the clear base is
/// still present.
#[must_use]
pub fn cb_sentinel_settled(nsent: u32, covered: u32, nonzero: u32, sentinel: u32) -> bool {
    if sentinel == 0 {
        return nonzero > 0;
    }
    if nsent > 0 && covered > 0 {
        return true;
    }
    if covered == CB_DWORDS && nonzero > 0 {
        return true;
    }
    false
}

/// One pass of the colour-buffer scan. C: `lg1xx_readback.c:223` to `:232`.
///
/// Counts the nonzero dwords, and in sentinel mode the dwords equal to the
/// clear-colour sentinel (`nsent`) and the dwords covered by drawn content
/// (`covered`). The C loop bound is the constant `CB_DWORDS`, not the mapping
/// length, so the port scans the first `CB_DWORDS` dwords of the slice and the
/// caller supplies the full mapped colour buffer of `CB_DWORDS` dwords. The C
/// runs this inside its poll loop with an `msync` before each pass and a
/// `usleep` between passes. The `msync`, the `usleep` and the poll timing are
/// winsys and libc concerns and land with the winsys slice.
#[must_use]
pub fn cb_scan(p: &[u32], sentinel: u32, use_sentinel: bool) -> (u32, u32, u32) {
    let mut nonzero = 0u32;
    let mut nsent = 0u32;
    let mut covered = 0u32;
    // INFALLIBLE: every target this crate builds for has a 64-bit usize, so the
    // u32 CB_DWORDS always converts.
    let bound = usize::try_from(CB_DWORDS).unwrap_or(usize::MAX);
    for &word in p.iter().take(bound) {
        if word != 0 {
            nonzero += 1;
        }
        if use_sentinel {
            if word == sentinel {
                nsent += 1;
            } else {
                covered += 1;
            }
        }
    }
    (nonzero, nsent, covered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::multidraw_enabled;

    /// The four readback constants match the C macros `LG1XX_CB_DEADLINE_MS`,
    /// `LG1XX_CB_POLL_MS`, `LG1XX_CB_DWORDS` and `LG1XX_CB_BYTES`. C:
    /// `lg1xx_readback.h:41` to `:46`.
    #[test]
    fn constants_match_the_c_macros() {
        assert_eq!(CB_DEADLINE_MS, 15000);
        assert_eq!(CB_POLL_MS, 200);
        assert_eq!(CB_DWORDS, 65536);
        assert_eq!(CB_BYTES, 262_144);
    }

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
        assert_eq!(cb_read_parse_dw("0"), Some(0));
        assert_eq!(cb_read_parse_dw("10"), Some(10));
        assert_eq!(cb_read_parse_dw("161058"), Some(161_058));
        assert_eq!(cb_read_parse_dw("0x10"), Some(16));
        assert_eq!(cb_read_parse_dw("0X10"), Some(16));
        assert_eq!(cb_read_parse_dw("0x27522"), Some(0x27522));
        assert_eq!(cb_read_parse_dw("0xffffffff"), Some(0xffff_ffff));
        // "010" is decimal 10, not octal, the C base selection at readback.c:36.
        assert_eq!(cb_read_parse_dw("010"), Some(10));
        // A leading '+' agrees with strtoul, both sides read 5.
        assert_eq!(cb_read_parse_dw("+5"), Some(5));
    }

    /// `cb_read_parse_dw` rejects a trailing character, an overflow, an empty
    /// string, a sign after the `0x` prefix and the `0b` and `0o` prefixes. C:
    /// `lg1xx_readback.c:30` `lg1xx_cb_read_parse_dw`.
    #[test]
    fn cb_read_parse_dw_rejects_invalid_inputs() {
        assert_eq!(cb_read_parse_dw(""), None);
        assert_eq!(cb_read_parse_dw("10abc"), None);
        assert_eq!(cb_read_parse_dw("0x10g"), None);
        assert_eq!(cb_read_parse_dw("0abc"), None);
        assert_eq!(cb_read_parse_dw("4294967296"), None);
        assert_eq!(cb_read_parse_dw("0x100000000"), None);
        // A sign after the 0x prefix, strtoul base 16 rejects it.
        assert_eq!(cb_read_parse_dw("0x+5"), None);
        assert_eq!(cb_read_parse_dw("0X+5"), None);
        // 0b and 0o prefixes are neither decimal nor hex, both sides reject.
        assert_eq!(cb_read_parse_dw("0b101"), None);
        assert_eq!(cb_read_parse_dw("0o17"), None);
    }

    /// `cb_read_parse_dw` diverges from `strtoul` on leading whitespace and
    /// `-0`, which the port rejects and `strtoul` reads. C: `lg1xx_readback.c:30`
    /// `lg1xx_cb_read_parse_dw`.
    #[test]
    fn cb_read_parse_dw_diverges_on_whitespace_and_negative_zero() {
        // Leading whitespace diverges, strtoul skips it and reads 10.
        assert_eq!(cb_read_parse_dw(" 10"), None);
        // Negative zero diverges, strtoul reads it as 0.
        assert_eq!(cb_read_parse_dw("-0"), None);
    }

    /// `cb_sentinel_settled` returns true only when the sentinel count, covered
    /// count and nonzero count satisfy the C truth table. C: `lg1xx_readback.c:58`
    /// `lg1xx_cb_sentinel_settled`.
    #[test]
    fn cb_sentinel_settled_matches_the_truth_table() {
        assert!(!cb_sentinel_settled(0, 0, 0, 0));
        assert!(cb_sentinel_settled(0, 0, 1, 0));
        assert!(cb_sentinel_settled(1, 1, 2, 0x0033_6699));
        assert!(!cb_sentinel_settled(0, 5, 5, 0x0033_6699));
        assert!(!cb_sentinel_settled(5, 0, 5, 0x0033_6699));
        assert!(cb_sentinel_settled(0, CB_DWORDS, 1, 0x0033_6699));
        assert!(!cb_sentinel_settled(0, CB_DWORDS, 0, 0x0033_6699));
        assert!(!cb_sentinel_settled(1, 0, 1, 0x0033_6699));
    }

    /// `cb_scan` counts the nonzero dwords and, in sentinel mode, the sentinel
    /// and covered dwords. C: `lg1xx_readback.c:223` to `:232`, the inline scan
    /// loop of `lg1xx_cb_read_impl`.
    #[test]
    fn cb_scan_counts_legacy_and_sentinel_modes() {
        let buf = [0u32, 1, 0x0033_6699, 0x0033_6699, 2];
        assert_eq!(cb_scan(&buf, 0x0033_6699, false), (4, 0, 0));
        assert_eq!(cb_scan(&buf, 0x0033_6699, true), (4, 2, 3));
    }

    /// An all-sentinel clear frame has the sentinel present but nothing covered,
    /// so the sentinel criterion is not settled. C: `lg1xx_readback.c:223` to
    /// `:232`.
    #[test]
    fn cb_scan_on_an_all_sentinel_frame_is_not_settled() {
        let buf = [0x0033_6699u32; 4];
        let (nonzero, nsent, covered) = cb_scan(&buf, 0x0033_6699, true);
        assert_eq!((nonzero, nsent, covered), (4, 4, 0));
        assert!(!cb_sentinel_settled(nsent, covered, nonzero, 0x0033_6699));
    }

    /// `cb_scan` bounds the loop by the constant `CB_DWORDS`, counting the last
    /// in-bound dword and ignoring the first past-bound one. C: `lg1xx_readback.c:223`.
    #[expect(
        clippy::large_stack_arrays,
        reason = "no_std with no alloc, the buffer past CB_DWORDS is a stack array"
    )]
    #[test]
    fn cb_scan_ignores_dwords_past_the_c_bound() {
        // The C loop bound is the constant LG1XX_CB_DWORDS (readback.c:223), not the slice length.
        let bound = usize::try_from(CB_DWORDS).unwrap_or(usize::MAX);
        let mut buf = [0u32; 65_537];
        buf[bound - 1] = 1;
        buf[bound] = 1;
        assert_eq!(cb_scan(&buf, 0x0033_6699, false).0, 1);
    }
}
