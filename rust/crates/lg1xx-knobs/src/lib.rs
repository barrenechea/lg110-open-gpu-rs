//! The LG110 env knob table.
//!
//! This crate is the one source of truth for the driver environment knobs
//! (`RUST_PORT.md` 5.1 and 6.5). The declarative `KNOBS` table lists each knob
//! and the `KnobRule` that parses its value, and each rule is a pure function
//! over the encoded env bytes, a faithful port of the distinct C helper that
//! reads it. The C side will read the same knobs through a generated header from
//! this list, so there is one definition, and `rust/KNOBS.md` will be generated
//! from it too.
//!
//! Unit 16a lands the crate skeleton, the five parse rules the driver and the
//! winsys use, and the declarative table for the winsys knobs the `lg1xx-winsys`
//! crate reads today. Units 16b and 16c migrate the driver env parsers onto
//! the crate rules they duplicate. The full 175-knob matrix, the generated C
//! header and `rust/KNOBS.md`, and the production read land across the rest of
//! the matrix unit.
//!
//! `forbid(unsafe_code)` holds for the whole crate. The parsers are pure
//! functions over the encoded env bytes, the env read itself stays with the
//! caller (`std::env::var_os`), matching the winsys `env_knob_on` pattern
//! (`lg1xx-winsys/src/device.rs`).

#![no_std]
#![forbid(unsafe_code)]

/// The distinct environment parsing rules the driver and the winsys use, one
/// per distinct C helper. Each rule is a pure function over the encoded env
/// bytes below. The winsys table today uses `TruthyWhole`, `RetryCount` and
/// `WaitMs`. `TruthyFirstChar` and `OffString` are the rules the C winsys
/// `LG1XX_WAIT_TRACE` and the driver `lg1xx_*_env_off` helpers use, and their
/// table entries and consumer migration land across the rest of unit 16. The
/// driver's default-on, leading-zero and flat-mode rules are free functions
/// today and their `KnobRule` variants and table rows land with the matrix unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobRule {
    /// On when the value is set, non-empty and the first byte is not `'0'`.
    /// The C `lg1xx_env_truthy` (`lg1xx_state_map.c:47`), which the hw crate
    /// gates and the C winsys `LG1XX_WAIT_TRACE` (`lg1xx_winsys.c:93`) follow.
    /// `"01"` is off here.
    TruthyFirstChar,
    /// On when the value is set, non-empty and not exactly `"0"`. The C
    /// `oracle_env_truthy` (`lg1xx_oracle.c:58`) and the winsys knob rule
    /// (`lg1xx_winsys.c:434`, `:799`, `:952`). `"01"` is on here.
    TruthyWhole,
    /// Off when the value is exactly `"0"`, `"off"`, `"no"` or `"false"`,
    /// case-folded, so the caller negates it for the enabled state. The C
    /// `lg1xx_fs_ubo_env_off` (`lg1xx_context.c:1875`) and
    /// `lg1xx_present_env_off` (`lg1xx_context.c:4356`). Unset, empty or any
    /// other value is not off, the knob stays on.
    OffString,
    /// An `atoi` count clamped to at least 1, default 3. The C
    /// `lg1xx_bo_map` map-retry self-check (`lg1xx_winsys.c:654`, `:668-672`).
    RetryCount,
    /// A `strtoul` base-0 millisecond count, default 3000. The C
    /// `lg1xx_read_wait_deadline_ns` (`lg1xx_winsys.c:103` to `:108`).
    WaitMs,
}

/// The C `lg1xx_env_truthy` (`lg1xx_state_map.c:47`): `v && v[0] && v[0] !=
/// '0'`. On when the value is set, non-empty and the first byte is not `'0'`.
#[must_use]
pub fn truthy_first_char(env: Option<&[u8]>) -> bool {
    matches!(env, Some(b) if !b.is_empty() && b[0] != b'0')
}

/// The C `oracle_env_truthy` (`lg1xx_oracle.c:58`) and the winsys knob rule
/// (`lg1xx_winsys.c:434`, `:799`, `:952`): `v && v[0] && strcmp(v, "0") != 0`.
/// On when the value is set, non-empty and not exactly `"0"`.
#[must_use]
pub fn truthy_whole(env: Option<&[u8]>) -> bool {
    matches!(env, Some(b) if !b.is_empty() && b != b"0")
}

/// The C `lg1xx_fs_ubo_env_off` (`lg1xx_context.c:1875`) and
/// `lg1xx_present_env_off` (`lg1xx_context.c:4356`): true when the value is
/// exactly `"0"`, `"off"`, `"no"` or `"false"` under the C `| 0x20` case fold,
/// so the knob is off. Unset, empty or any other value is false, the knob stays
/// on. The C returns the off state, the callers negate it for the enabled state
/// (`lg1xx_fs_ubo_fix` at `lg1xx_context.c:1887` is `!lg1xx_fs_ubo_env_off`).
#[must_use]
pub fn off_string(env: Option<&[u8]>) -> bool {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return false,
    };
    bytes == b"0" || ci_eq(bytes, b"off") || ci_eq(bytes, b"no") || ci_eq(bytes, b"false")
}

/// True when `bytes` equals `word` under the ASCII case fold, the
/// `lg1xx_fs_ubo_env_off` `| 0x20` comparison at `lg1xx_context.c:1879` to
/// `:1881`, with the lengths equal so the word is exact. `| 0x20` folds only
/// the ASCII letters, the same set `eq_ignore_ascii_case` folds.
fn ci_eq(bytes: &[u8], word: &[u8]) -> bool {
    bytes.len() == word.len()
        && bytes
            .iter()
            .zip(word)
            .all(|(b, w)| b.eq_ignore_ascii_case(w))
}

/// The C `lg1xx_bo_map` map-retry count (`lg1xx_winsys.c:654`, `:668-672`):
/// an `atoi` over the env bytes, an unset or empty value keeps the default 3,
/// and the result is clamped to at least 1. The `atoi` is `(int)strtol` over
/// the bytes: skip the C isspace set, read an optional sign and the digit run,
/// stop at the first non-digit, and truncate the accumulated value to int, so
/// the i32 wrapping accumulation is that low-32-bit truncation. A value past
/// `i32::MAX` wraps like the C cast. A value past `i64::MAX` diverges from the C
/// ERANGE saturation, an edge the debug knob never reaches.
#[must_use]
pub fn retry_count(env: Option<&[u8]>) -> i32 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return 3,
    };
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], 0x09..=0x0d | 0x20) {
        i += 1;
    }
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut acc: i32 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .wrapping_mul(10)
            .wrapping_add(i32::from(bytes[i] - b'0'));
        i += 1;
    }
    let value = if negative { acc.wrapping_neg() } else { acc };
    value.max(1)
}

/// The C `lg1xx_read_wait_deadline_ns` millisecond parse
/// (`lg1xx_winsys.c:103` to `:108`): a `strtoul` base-0 over the env bytes,
/// an unset or empty value keeps the default 3000. `strtoul` skips the isspace
/// set, reads an optional sign, detects the base on a `0x` or leading-`0`
/// prefix, and accumulates the digit run, then the C `(unsigned)` cast
/// truncates it to u32, so the u32 wrapping accumulation is that truncation for
/// the whole u64 range. A value past `u64::MAX` diverges from the glibc ERANGE
/// saturation, an edge the debug knob never reaches.
#[must_use]
pub fn wait_ms(env: Option<&[u8]>) -> u32 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return 3000,
    };
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], 0x09..=0x0d | 0x20) {
        i += 1;
    }
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    // The C base-0 detection: a `0x` or `0X` prefix is hex, a leading `0` is
    // octal, otherwise decimal (lg1xx_winsys.c:106, `strtoul` base 0).
    let mut base: u32 = 10;
    if i + 1 < bytes.len() && bytes[i] == b'0' && matches!(bytes[i + 1], b'x' | b'X') {
        base = 16;
        i += 2;
    } else if i < bytes.len() && bytes[i] == b'0' {
        base = 8;
        i += 1;
    }
    let mut acc: u32 = 0;
    while i < bytes.len() {
        let Some(digit) = digit_value(bytes[i], base) else {
            break;
        };
        acc = acc.wrapping_mul(base).wrapping_add(digit);
        i += 1;
    }
    if negative { acc.wrapping_neg() } else { acc }
}

/// The digit value of one byte in the given base, None past the digit run, the
/// `strtoul` stop rule (`lg1xx_winsys.c:106`).
fn digit_value(byte: u8, base: u32) -> Option<u32> {
    let value = match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' => u32::from(byte - b'a') + 10,
        b'A'..=b'F' => u32::from(byte - b'A') + 10,
        _ => return None,
    };
    if value < base { Some(value) } else { None }
}

/// The C `lg1xx_vs_srd_sgpr` (`lg1xx_aco_isel.cpp:3673`) and
/// `lg1xx_uniform_off_fix` (`:1363`): `!(v && v[0] && strcmp(v, "0") == 0)`,
/// the default-on shape (RECON-SRC-DEFAULTS frozen #27), unset, empty and any
/// value other than `"0"` are on and only the exact `"0"` is off.
#[must_use]
pub fn default_on_off_if_zero(env: Option<&[u8]>) -> bool {
    !matches!(env, Some(b) if !b.is_empty() && b == b"0")
}

/// The C `lg1xx_vs_srd_allattr_sgpr` `on_a` inner (`lg1xx_aco_isel.cpp:3710`)
/// reads `a && a[0] && a[0] == '0'`, its non-NUL guard redundant, and the WQM
/// prologue gate (`:3797`) reads `wqm_ev && wqm_ev[0] == '0'`, both reducing to
/// `v && v[0] == '0'`, true when the value is set and its first byte is the
/// character `'0'`. The `on_a` arm negates it, only a leading `'0'` turns that
/// knob off.
#[must_use]
pub fn first_byte_zero(env: Option<&[u8]>) -> bool {
    env.is_some_and(|b| b.first() == Some(&b'0'))
}

/// The FS flat-varying dispatch modes, the C `enum lg1xx_fs_flat_mode`
/// (`lg1xx_aco_isel.cpp:850`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatMode {
    /// The old vertex-fetch behavior, an explicit leading `'0'`.
    Legacy,
    /// The `v_interp_p1`/`p2` interpolation, the default.
    Interp,
    /// An explicit reject, the whole string `"reject"`.
    Reject,
}

/// The C `lg1xx_fs_flat_mode` (`lg1xx_aco_isel.cpp:856`): `Interp` for unset or
/// empty (RECON-SRC-DEFAULTS frozen #27 T-FS-FLAT-INTERP-DEFAULT), `Legacy` for
/// a leading `'0'`, `Reject` for the whole string `"reject"`, and `Interp` for
/// any other value. The two checks are mutually exclusive, a value cannot both
/// start with `'0'` and equal `"reject"`, so the port keeps the C++ order.
#[must_use]
pub fn flat_mode(env: Option<&[u8]>) -> FlatMode {
    let Some(v) = env.filter(|v| !v.is_empty()) else {
        return FlatMode::Interp;
    };
    if v.first() == Some(&b'0') {
        return FlatMode::Legacy;
    }
    if v == b"reject" {
        return FlatMode::Reject;
    }
    FlatMode::Interp
}

/// One declarative knob: its environment name and the rule that parses its
/// value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Knob {
    /// The environment variable name, the C `getenv` or `os_get_option` key.
    pub name: &'static str,
    /// The parsing rule, the distinct C helper that reads the value.
    pub rule: KnobRule,
}

/// The declarative knob table, the one source of truth (`RUST_PORT.md` 6.5).
/// Unit 16a lists the five winsys knobs the `lg1xx-winsys` crate reads today,
/// the C `getenv` sites at `lg1xx_winsys.c:433`, `:668`, `:798`, `:951` and
/// `:105`. The C winsys `LG1XX_WAIT_TRACE` (`:93`, first-char) and
/// `LG1XX_VA_UNMAP_TRACE` (`:784`, whole) are C-only diagnostics whose Rust
/// consumers land with the log sink, and the full driver knob matrix lands
/// across the rest of unit 16.
pub const KNOBS: &[Knob] = &[
    Knob {
        name: "LG1XX_VA_MGR_SHARED",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_VA_FREE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_IMPORT_MAP_CHK",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_MAP_RETRY",
        rule: KnobRule::RetryCount,
    },
    Knob {
        name: "LG1XX_READ_WAIT_MS",
        rule: KnobRule::WaitMs,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The driver truthy rule: on when set, non-empty and the first byte is not
    /// `'0'`, so `"1"`, `"abc"` and `" 1"` are on and `"0"`, `"00"`, `"01"`,
    /// empty and unset are off. Negative control: replacing the first-byte test
    /// with a whole-value test makes `"01"` on, failing its assert, and dropping
    /// the empty check makes the empty value on, failing its assert.
    #[test]
    fn truthy_first_char_follows_the_driver_rule() {
        assert!(truthy_first_char(Some(b"1")));
        assert!(truthy_first_char(Some(b"abc")));
        assert!(truthy_first_char(Some(b" 1")));
        assert!(!truthy_first_char(Some(b"0")));
        assert!(!truthy_first_char(Some(b"00")));
        assert!(!truthy_first_char(Some(b"01")));
        assert!(!truthy_first_char(Some(b"")));
        assert!(!truthy_first_char(None));
    }

    /// The winsys and oracle truthy rule: on when set, non-empty and not exactly
    /// `"0"`, so `"1"`, `"abc"`, `"01"`, `"00"` and `" 0"` are on and `"0"`,
    /// empty and unset are off. The raw bytes compare to `"0"` with no
    /// whitespace trim, the C `strcmp` at `lg1xx_winsys.c:434`. Negative
    /// control: replacing the `b != b"0"` check with a first-byte test makes
    /// `"00"` off, failing its assert, dropping the empty check makes the
    /// empty value on, failing its assert, and trimming before the compare
    /// makes `" 0"` off, failing its assert.
    #[test]
    fn truthy_whole_follows_the_winsys_rule() {
        assert!(truthy_whole(Some(b"1")));
        assert!(truthy_whole(Some(b"abc")));
        assert!(truthy_whole(Some(b"01")));
        assert!(truthy_whole(Some(b"00")));
        assert!(truthy_whole(Some(b" 0")));
        assert!(!truthy_whole(Some(b"0")));
        assert!(!truthy_whole(Some(b"")));
        assert!(!truthy_whole(None));
    }

    /// The two truthy rules differ exactly on a leading-zero multi-char value,
    /// the distinction the winsys `env_knob_on` doc records. Negative control:
    /// making the two rules identical fails one of the two asserts per value.
    #[test]
    fn truthy_rules_diverge_on_leading_zero_values() {
        for value in ["01", "00", "09"] {
            let bytes = value.as_bytes();
            assert!(truthy_whole(Some(bytes)), "{value} is on for truthy_whole");
            assert!(
                !truthy_first_char(Some(bytes)),
                "{value} is off for truthy_first_char"
            );
        }
    }

    /// The off-string rule: off for `"0"`, `"off"`, `"no"` and `"false"` under
    /// the case fold, false for unset, empty and any other value, the C
    /// `lg1xx_fs_ubo_env_off` polarity the callers negate. Negative control: a
    /// case-sensitive compare makes `"OFF"` not off, failing its assert, and
    /// dropping the `"0"` arm makes `"0"` not off, failing its assert.
    #[test]
    fn off_string_marks_the_c_off_words() {
        assert!(off_string(Some(b"0")));
        assert!(off_string(Some(b"off")));
        assert!(off_string(Some(b"OFF")));
        assert!(off_string(Some(b"Off")));
        assert!(off_string(Some(b"no")));
        assert!(off_string(Some(b"NO")));
        assert!(off_string(Some(b"false")));
        assert!(off_string(Some(b"FALSE")));
        assert!(off_string(Some(b"False")));
        assert!(!off_string(None));
        assert!(!off_string(Some(b"")));
        assert!(!off_string(Some(b"1")));
        assert!(!off_string(Some(b"01")));
        assert!(!off_string(Some(b"offx")));
        assert!(!off_string(Some(b"off ")));
    }

    /// The map-retry count: default 3 for unset and empty, `atoi` over the bytes,
    /// clamp to at least 1. `"0"`, `"-5"` and `"abc"` clamp to 1, `" 7 "` and
    /// `"\t5"` parse to 7 and 5 (the C isspace set skips the space and the tab),
    /// `"3abc"` gives 3 (atoi stops at the first non-digit) and `"4294967298"`
    /// gives 2 (the C `(int)strtol` truncates the low 32 bits). Negative control:
    /// dropping the `.max(1)` clamp makes the `"0"`, `"-5"` and `"abc"` arms
    /// return 0, -5 and 0, replacing the `atoi` clone with a strict
    /// `parse::<i32>` makes the `"3abc"` and `"4294967298"` arms diverge, and
    /// narrowing the isspace set to the space only makes the `"\t5"` arm return 1.
    #[test]
    fn retry_count_defaults_and_clamps_like_the_c() {
        assert_eq!(retry_count(None), 3);
        assert_eq!(retry_count(Some(b"")), 3);
        assert_eq!(retry_count(Some(b"5")), 5);
        assert_eq!(retry_count(Some(b" 7 ")), 7);
        assert_eq!(retry_count(Some(b"\t5")), 5);
        assert_eq!(retry_count(Some(b"0")), 1);
        assert_eq!(retry_count(Some(b"-5")), 1);
        assert_eq!(retry_count(Some(b"abc")), 1);
        assert_eq!(retry_count(Some(b"3abc")), 3);
        assert_eq!(retry_count(Some(b"4294967298")), 2);
        // A non-UTF-8 first byte gives 1, atoi reading no digit.
        assert_eq!(retry_count(Some(b"\x803")), 1);
    }

    /// The wait-millisecond parse: default 3000 for unset and empty, `strtoul`
    /// base-0 over the bytes, u32 truncation. A leading zero is octal, a `0x`
    /// prefix is hex, a negative wraps in u32, a non-digit run stops the parse
    /// and a value past u32 wraps to zero. `"  3000"` and `"\t3000"` parse to
    /// 3000 (the C isspace set skips the space and the tab). Negative control:
    /// dropping the base-0 detection, the sign or the wrapping accumulation fails
    /// its row, and narrowing the isspace set to the space only makes the
    /// `"\t3000"` arm return 0.
    #[test]
    fn wait_ms_parses_strtoul_base_zero_like_the_c() {
        assert_eq!(wait_ms(None), 3000);
        assert_eq!(wait_ms(Some(b"")), 3000);
        assert_eq!(wait_ms(Some(b"3000")), 3000);
        assert_eq!(wait_ms(Some(b"  3000")), 3000);
        assert_eq!(wait_ms(Some(b"\t3000")), 3000);
        assert_eq!(wait_ms(Some(b"+5")), 5);
        assert_eq!(wait_ms(Some(b"010")), 8);
        assert_eq!(wait_ms(Some(b"0")), 0);
        assert_eq!(wait_ms(Some(b"0x10")), 16);
        assert_eq!(wait_ms(Some(b"0X10")), 16);
        assert_eq!(wait_ms(Some(b"-3")), 0xFFFF_FFFD);
        assert_eq!(wait_ms(Some(b"abc")), 0);
        assert_eq!(wait_ms(Some(b"12abc")), 12);
        assert_eq!(wait_ms(Some(b"4294967296")), 0);
    }

    /// The declarative table pins the five winsys knobs to their C rules, the
    /// `getenv` sites at `lg1xx_winsys.c:433`, `:668`, `:798`, `:951` and
    /// `:105`. Negative control: a wrong rule on any row fails its assert, and
    /// dropping a row fails the count.
    #[test]
    fn the_table_lists_the_winsys_knobs_with_their_rules() {
        let find = |name: &str| KNOBS.iter().find(|k| k.name == name).map(|k| k.rule);
        assert_eq!(find("LG1XX_VA_MGR_SHARED"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_VA_FREE"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_IMPORT_MAP_CHK"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_MAP_RETRY"), Some(KnobRule::RetryCount));
        assert_eq!(find("LG1XX_READ_WAIT_MS"), Some(KnobRule::WaitMs));
        assert_eq!(KNOBS.len(), 5);
    }

    /// The default-on zero rule: unset, empty and any value other than `"0"`
    /// are on and only the exact `"0"` is off, the C
    /// `!(v && v[0] && strcmp(v, "0") == 0)`. Negative
    /// control: replacing the `b == b"0"` compare with a first-byte test makes
    /// `"01"` off, failing its assert, and inverting the default makes `"1"`
    /// off, failing its assert.
    #[test]
    fn default_on_off_if_zero_marks_only_the_exact_zero() {
        assert!(default_on_off_if_zero(None));
        assert!(default_on_off_if_zero(Some(b"")));
        assert!(default_on_off_if_zero(Some(b"1")));
        assert!(default_on_off_if_zero(Some(b"01")));
        assert!(default_on_off_if_zero(Some(b"00")));
        assert!(default_on_off_if_zero(Some(b" 0")));
        assert!(!default_on_off_if_zero(Some(b"0")));
    }

    /// The leading-zero rule: true when the value is set and its first byte is
    /// `'0'`, the C `v && v[0] == '0'`. Negative control: replacing the
    /// first-byte test with a whole-value test makes `"01"` false, failing its
    /// assert, and using the truthy polarity makes `"1"` true, failing its
    /// assert.
    #[test]
    fn first_byte_zero_marks_the_leading_zero() {
        assert!(first_byte_zero(Some(b"0")));
        assert!(first_byte_zero(Some(b"01")));
        assert!(first_byte_zero(Some(b"0reject")));
        assert!(!first_byte_zero(Some(b"")));
        assert!(!first_byte_zero(Some(b"1")));
        assert!(!first_byte_zero(Some(b"reject")));
        assert!(!first_byte_zero(None));
    }

    /// The flat-mode enum parse: Interp for unset and empty, Legacy for a
    /// leading `'0'`, Reject for the whole string `"reject"`, Interp otherwise,
    /// the C `lg1xx_fs_flat_mode`. Negative control: swapping Legacy and Interp
    /// fails the `"0"` and `None` asserts, and a case-insensitive `"reject"`
    /// compare makes `"REJECT"` Reject instead of Interp, failing its assert.
    #[test]
    fn flat_mode_parses_the_c_enum() {
        assert_eq!(flat_mode(None), FlatMode::Interp);
        assert_eq!(flat_mode(Some(b"")), FlatMode::Interp);
        assert_eq!(flat_mode(Some(b"0")), FlatMode::Legacy);
        assert_eq!(flat_mode(Some(b"01")), FlatMode::Legacy);
        assert_eq!(flat_mode(Some(b"0reject")), FlatMode::Legacy);
        assert_eq!(flat_mode(Some(b"reject")), FlatMode::Reject);
        assert_eq!(flat_mode(Some(b"1")), FlatMode::Interp);
        assert_eq!(flat_mode(Some(b"REJECT")), FlatMode::Interp);
        assert_eq!(flat_mode(Some(b"x")), FlatMode::Interp);
    }
}
