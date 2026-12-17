//! The LG110 env knob table.
//!
//! This crate is the one source of truth for the driver environment knobs
//! (`RUST_PORT.md` 5.1 and 6.5). The declarative `KNOBS` table lists each knob
//! and the `KnobRule` that parses its value, and each rule is a pure function
//! over the encoded env bytes, a faithful port of the distinct C helper that
//! reads it. The generated C header and `rust/KNOBS.md` project this list, so
//! there is one definition. The C side reads the knobs through the header once a
//! C consumer lands.
//!
//! Unit 16a landed the crate skeleton, the five parse rules the driver and the
//! winsys use, and the declarative table for the winsys knobs. Units 16b and 16c
//! migrated the driver env parsers onto the crate rules they duplicate. Unit 16d
//! lands the full matrix: every distinct driver environment knob the C reads,
//! each row carrying the rule of the C helper that is its primary reader, the
//! extended rule set for the driver's default-on, leading-zero, first-byte-one,
//! set, debug-bool, equals, numeric, mode and path shapes, the [`KnobValue`]
//! result enum that types each rule output, and the [`read`] production read.
//! Unit 16e lands the `cargo xtask gen-knobs` generator that projects this table
//! into the generated C header and `rust/KNOBS.md`, the full table pin over every
//! row, and the faithful signed `LG1XX_TEST_SRD_ATTR` rule.
//!
//! `forbid(unsafe_code)` holds for the whole crate. The parsers are pure
//! functions over the encoded env bytes, the env read itself stays with the
//! caller (`std::env::var_os`), as the direct winsys consumers do (`bo.rs`
//! `map_retry_attempts` and `fence.rs` `lg1xx_read_wait_deadline_ns`). The
//! [`read`] production read is the one place
//! the crate reaches `std::env`, through the `extern crate std` below.

#![no_std]
#![forbid(unsafe_code)]

// The production `read` below links std for `std::env::var_os`, the one place
// this crate reaches std.
extern crate std;

/// The distinct environment parsing rules the driver and the winsys use, one per
/// distinct C helper. Each rule is a pure function over the encoded env bytes
/// below. The rules group into the boolean shapes (the truthy, off, default-on,
/// leading-zero, first-byte, set, debug-bool and equals families), the numeric
/// shapes (the count, millisecond, unsigned and retry-count families), the mode
/// enums (the flat, channel-order, tiling and probe families that return a
/// multi-value the consumer interprets) and the path shape. Each variant names
/// the C helper its [`KnobRule::parse`] dispatches to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobRule {
    /// On when the value is set, non-empty and the first byte is not `'0'`.
    /// The C `lg1xx_env_truthy` (`lg1xx_state_map.c:47`), which the hw crate
    /// gates and the C winsys `LG1XX_WAIT_TRACE` (`lg1xx_winsys.c:93`) follow,
    /// and which the `lg1xx_test_env` helper (`lg1xx_state_map.c:55`,
    /// `lg1xx_state.c:27`) reads for the driver test knobs. `"01"` is off here.
    TruthyFirstChar,
    /// On when the value is set, non-empty and not exactly `"0"`. The C
    /// `oracle_env_truthy` (`lg1xx_oracle.c:58`) and the winsys knob rule
    /// (`lg1xx_winsys.c:434`, `:799`, `:952`). `"01"` is on here.
    TruthyWhole,
    /// Off when the value is exactly `"0"`, `"off"`, `"no"` or `"false"`,
    /// case-folded, so the caller negates it for the enabled state. The C
    /// `lg1xx_fs_ubo_env_off` (`lg1xx_context.c:1875`), `lg1xx_present_env_off`
    /// (`:4356`) and `lg1xx_ra_alias_env_off` (`lg1xx_aco_ra.cpp:104`). Unset,
    /// empty or any other value is not off, the knob stays on.
    OffString,
    /// On unless the value is exactly `"0"`. The C default-on shape
    /// `!(v && v[0] && strcmp(v, "0") == 0)`, the RECON-SRC-DEFAULTS frozen #27,
    /// carried by `lg1xx_vs_srd_sgpr` (`lg1xx_aco_isel.cpp:3673`),
    /// `lg1xx_uniform_off_fix` (`:1363`) and the `!(v && v[0] == '0' && !v[1])`
    /// offscreen gates (`lg1xx_screen.c:152`, `lg1xx_state_map.c:1331`). Unset,
    /// empty and any value other than `"0"` are on.
    DefaultOnOffIfZero,
    /// On unless the value is set and its first byte is `'0'`, the
    /// `!(v && v[0] == '0')` shape, off for any leading zero, not only the exact
    /// `"0"`. The C pitch-pow2 gate (`lg1xx_screen.c:728`) and the size-derive
    /// gate (`lg1xx_state_map.c:2092`). Distinct from [`KnobRule::DefaultOnOffIfZero`],
    /// which is off only for the exact `"0"`, so `"01"` is off here and on there.
    NotFirstByteZero,
    /// True when the value is set and its first byte is `'0'`. The C
    /// `v && v[0] == '0'`, carried by the `on_a` arm of
    /// `lg1xx_vs_srd_allattr_sgpr` (`lg1xx_aco_isel.cpp:3710`, negated), the WQM
    /// prologue gate (`:3797`) and the MULTITEX provision skip
    /// (`lg1xx_context.c:2708`, a skip predicate).
    FirstByteZero,
    /// True when the value is set and its first byte is `'1'`. The C
    /// `v && v[0] == '1'`, carried by the MTBUF gate (`lg1xx_encoder.c:507`,
    /// `en[0] != '1'` negated), `lg1xx_state_map_image_srd_level`
    /// (`lg1xx_state_map.c:491`, negated) and `lg1xx_srd_pitch_pow2` (`:370`).
    FirstByteOne,
    /// On when the value is set and its first byte is not `'0'`, an empty value
    /// counting as on. The C `s && s[0] != '0'`, carried by `vs_tex_fetch_policy`
    /// (`lg1xx_aco_isel.cpp:180`) and `mt_units_policy` (`:732`). Distinct from
    /// [`KnobRule::TruthyFirstChar`], which reads an empty value off.
    SetFirstByteNotZero,
    /// On when the value is set and non-empty, an empty value off. The C
    /// `v && v[0]`, carried by the export-tiling and export-metadata reads
    /// (`lg1xx_screen.c:1206` and `:1210`), the display-linear read
    /// (`lg1xx_state_map.c:1334`) and the non-empty path knobs (`LG1XX_DUMP_CB`
    /// and friends).
    SetNonEmpty,
    /// On when the value is set, an empty value counting as on. The bare
    /// `v != NULL` presence check, carried by the `LG1XX_NO_ACO` and friends
    /// (`lg1xx_compiler.c:1393`) and the bare-presence path knobs (the
    /// [`KnobRule::Path`] variant), whose C reads the value as a file path
    /// through `os_get_option` and checks it non-NULL.
    Set,
    /// The Mesa debug-bool rule, `debug_get_bool_option` over
    /// `debug_parse_bool_option` (Mesa `src/util/u_debug.c`): NULL gives the
    /// carried default, exact `"0"` false and `"1"` true, case-insensitive
    /// `n`/`no`/`f`/`false` false and `y`/`yes`/`t`/`true` true, and everything
    /// else including an empty value gives the default. The variant carries the
    /// per-knob default the C passes.
    DebugBool(bool),
    /// True when the value equals the carried literal exactly, the C
    /// `v && strcmp(v, lit) == 0`, carried by `cmp0_reg_policy`
    /// (`lg1xx_aco_isel.cpp:146`), `tex_bias_degrade_policy` (`:128`) and
    /// `lg1xx_v0_probe_mode_mask` (`lg1xx_context.c:408`).
    EqualsLiteral(&'static str),
    /// True when the value equals any of the carried literals exactly, the C
    /// `v && (strcmp(v, a) == 0 || ...)`, carried by `mask_pair_policy`
    /// (`lg1xx_aco_isel.cpp:117`) and the export-modifier gate
    /// (`lg1xx_screen.c:1218`).
    EqualsOneOf(&'static [&'static str]),
    /// An `atoi` count clamped to at least 1, default 3. The C `lg1xx_bo_map`
    /// map-retry self-check (`lg1xx_winsys.c:654`, `:668-672`).
    RetryCount,
    /// A `strtoul` base-0 millisecond count, default 3000. The C
    /// `lg1xx_read_wait_deadline_ns` (`lg1xx_winsys.c:103` to `:108`).
    WaitMs,
    /// A base-0 unsigned count with the carried default for an unset value, the
    /// C `if (ev) x = (unsigned)strtoul(ev, NULL, 0)` shape where the variable
    /// keeps its initialised default when the env is unset. An empty value parses
    /// to 0 (`strtoul("") == 0`). The carried default is the variable's
    /// initialisation, a macro or a literal the C sets before the read.
    Uint(u64),
    /// A base-0 unsigned count with the carried default for an unset OR empty
    /// value, the C `env_uint` helper (`lg1xx_aco_ra.cpp:93`,
    /// `if (!s || !*s) return dflt`). Distinct from [`KnobRule::Uint`], which
    /// reads an empty value as 0, so the two diverge only on an empty value.
    EnvUint(u64),
    /// The CB retry max-attempts count, the C `lg1xx_cb_retry_max_attempts`
    /// (`lg1xx_context.h:243`): unset gives one retry (two attempts), an else
    /// `strtol` base-0 clamped at zero for a negative, and the return is
    /// retries plus one.
    CbRetry,
    /// The oracle timeout millisecond count, the C `oracle_timeout_ms`
    /// (`lg1xx_oracle.c:85`): a base-10 `strtol` with a non-empty guard, a value
    /// in `(0, 600000]` and the `ORACLE_DEFAULT_TIMEOUT_MS` 10000 fallback.
    OracleTimeoutMs,
    /// A strict dword read, the C `lg1xx_cb_read_parse_dw`
    /// (`lg1xx_readback.c:30`): a `strtoul` whose base is 16 only for a `0x`
    /// prefix and 10 otherwise, the whole string consumed and the value fitting
    /// u32, the carried default on any failure.
    StrictDword(u64),
    /// A guarded range read, the C shape at `lg1xx_screen.c:222`: a
    /// first-byte-not-zero guard, a base-0 `strtol` and a value outside `[lo, hi]`
    /// giving the carried default.
    UintGuarded { default: u64, lo: u64, hi: u64 },
    /// A positive-guard read, the C shape at `lg1xx_context.c:5844`: a non-empty
    /// guard, a base-0 `strtol` and the value used only when positive, clamped to
    /// the carried max when set, the carried default otherwise.
    PositiveUint { default: u64, max: Option<u64> },
    /// A masked offset read, the C shape at `lg1xx_aco_isel.cpp:1121`: a
    /// non-empty guard, a base-0 `strtoul` masked to the carried mask, the carried
    /// default for an unset or empty value.
    MaskedUint { default: u64, mask: u64 },
    /// A signed base-0 `strtol` read with a sentinel for unset, the C
    /// `v ? (int)strtol(v, NULL, 0) : sentinel` shape. An unset value gives the
    /// carried sentinel, a set value gives the base-0 signed `strtol` result and
    /// the `(int)` cast truncates the `long` to i32, so a past-i32 value wraps
    /// like the C. The C carries this shape at `lg1xx_context.c:1685`, the
    /// `LG1XX_TEST_SRD_ATTR` attr gate reading `-1` on unset (every attribute
    /// overridden), distinct from the [`KnobRule::Uint`] rules which keep a
    /// u64 default on unset.
    SignedStrtol { sentinel: i32 },
    /// The FS flat-varying dispatch mode, the C `enum lg1xx_fs_flat_mode`
    /// (`lg1xx_aco_isel.cpp:850`) read by `lg1xx_fs_flat_mode` (`:856`).
    FlatMode,
    /// The render-buffer channel-order fix mode, the C `lg1xx_rb_swap_fix`
    /// (`lg1xx_context.c:1325`): unset or empty gives 1, the exact `"0"`,
    /// `"off"`, `"no"` or `"false"` (case-folded) give 0, the exact `"2"` gives
    /// 2, and any other value gives 1.
    RbSwapFix,
    /// The SRD power-of-two-pad mode, the C `lg1xx_srd_pow2pad_mode`
    /// (`lg1xx_context.c:2305`): unset or empty gives 2, a leading `'0'` gives 0,
    /// a leading `'1'` gives 1, and any other value gives 2.
    SrdPow2Pad,
    /// The tile-permutation-unify mode, the C `lg1xx_tile_unify`
    /// (`lg1xx_state_map.c:243`): `"readback"` gives 2, `"off"` gives 3,
    /// `"present"` gives 1, and unset, empty or any other value gives 1.
    TilePermUnify,
    /// The CB metadata tiling value, the C `lg1xx_cb_metadata_value`
    /// (`lg1xx_screen.c:454`): unset, empty or the exact `"0"` give 0, `"1"`,
    /// `"on"`, `"true"`, `"tiled4"` or `"TILED4"` give 0x601002, and any other
    /// value is a base-0 `strtoull`.
    TbMetadata,
    /// The FBO depth pin mode, the C `lg1xx_fbo_pin_zsbuf` (`lg1xx_context.c:3431`):
    /// unset, empty or the exact `"0"` give 0, `"none"` or `"off"` give 2, and
    /// any other value gives 1.
    FboPinZsBuf,
    /// The V0 probe timing mode, the C `lg1xx_v0_probe_when` (`lg1xx_context.c:520`)
    /// read against the caller's `at` (`"draw"` or `"flush"`): unset, empty or
    /// `"both"` give 0 (match any `at`), `"draw"` gives 1, `"flush"` gives 2 and
    /// any other value gives 3 (match no `at`). The variant carries only the env
    /// parse, the `at` comparison stays with the consumer.
    V0ProbeWhen,
    /// The tiled read-back mode, the C `lg1xx_read_detile_mode`
    /// (`lg1xx_context.c:5908`): the exact `"0"` gives 0, `"all"` gives 2, and
    /// unset, empty or any other value gives 1. `LG1XX_READ_DETILE` and
    /// `LG1XX_TILED_READ` are aliases the C accepts, each row carrying this rule
    /// and the alias fallback staying with the consumer.
    ReadDetile,
    /// The CB offscreen override, the C `lg1xx_cbuf_is_offscreen`
    /// (`lg1xx_context.c:2098`): a leading `'0'` gives 0 and a leading `'1'` gives
    /// 1, and any other value gives [`CB_SRD_OFFSCREEN_AUTO`], the auto arm the
    /// consumer resolves from the resource bind flags.
    CbSrdOffscreen,
    /// A file path knob whose C does a bare `v != NULL` check, the
    /// [`KnobRule::Set`] shape this variant carries (`LG1XX_ARENA_IMPORT`,
    /// `LG1XX_BO_DUMP`, `LG1XX_EXTERNAL_IB`, `LG1XX_FS2_IMPORT`,
    /// `LG1XX_IB_DUMP_FILE`, `LG1XX_REPLICA_DIR`, `LG1XX_VS2_IMPORT`). The five
    /// path knobs whose C also requires a non-empty value (`LG1XX_DUMP_CB`,
    /// `LG1XX_DUMP_TEX`, `LG1XX_FS_BIN`, `LG1XX_SHADER_ORACLE_HELPER`,
    /// `LG1XX_VS_BIN`) carry [`KnobRule::SetNonEmpty`] instead. The path string
    /// is read separately by the consumer through `std::env`, this variant
    /// carrying only the documentation that the value is a path.
    Path,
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

/// The C `lg1xx_fs_ubo_env_off` (`lg1xx_context.c:1875`),
/// `lg1xx_present_env_off` (`:4356`) and `lg1xx_ra_alias_env_off`
/// (`lg1xx_aco_ra.cpp:104`): true when the value is exactly `"0"`, `"off"`,
/// `"no"` or `"false"` under the C `| 0x20` case fold, so the knob is off.
/// Unset, empty or any other value is false, the knob stays on. The C returns the
/// off state, the callers negate it for the enabled state (`lg1xx_fs_ubo_fix` at
/// `lg1xx_context.c:1887` is `!lg1xx_fs_ubo_env_off`).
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
    while i < bytes.len() && is_c_space(bytes[i]) {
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
    // INFALLIBLE: base0_unsigned_at truncates the accumulation to 32 bits, so the
    // value fits u32 and the try_from never takes the fallback.
    u32::try_from(base0_unsigned_at(bytes, 32)).unwrap_or(u32::MAX)
}

/// The C `isspace` set the `strtoul`, `strtol` and `atoi` skip before the digit
/// run: the tab through the carriage return and the space, the glibc `isspace`
/// members, one owner for the skip every numeric parser reproduces.
fn is_c_space(byte: u8) -> bool {
    matches!(byte, 0x09..=0x0d | 0x20)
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

/// The C `!(v && v[0] == '0')` shape (`lg1xx_screen.c:728`, `lg1xx_state_map.c:2092`):
/// on unless the value is set and its first byte is `'0'`, so any leading zero
/// turns it off, not only the exact `"0"`. Unset and empty are on. Distinct from
/// [`default_on_off_if_zero`], which is off only for the exact `"0"`, so `"01"`
/// is off here and on there.
#[must_use]
pub fn not_first_byte_zero(env: Option<&[u8]>) -> bool {
    !matches!(env, Some(b) if b.first() == Some(&b'0'))
}

/// The C `v && v[0] == '0'` (`lg1xx_aco_isel.cpp:3710` `on_a` inner, negated,
/// and the WQM prologue gate `:3797`): true when the value is set and its first
/// byte is the character `'0'`.
#[must_use]
pub fn first_byte_zero(env: Option<&[u8]>) -> bool {
    env.is_some_and(|b| b.first() == Some(&b'0'))
}

/// The C `v && v[0] == '1'` (`lg1xx_encoder.c:507` `en[0] != '1'` negated,
/// `lg1xx_state_map.c:491`, `:370`): true when the value is set and its first
/// byte is the character `'1'`.
#[must_use]
pub fn first_byte_one(env: Option<&[u8]>) -> bool {
    env.is_some_and(|b| b.first() == Some(&b'1'))
}

/// The C `s && s[0] != '0'` (`lg1xx_aco_isel.cpp:180` `vs_tex_fetch_policy`,
/// `:732` `mt_units_policy`): on when the value is set and its first byte is not
/// `'0'`, and an empty value counts as on because its first byte `'\0'` is not
/// `'0'`. An unset value is off. This is distinct from [`truthy_first_char`],
/// which requires a non-empty value and reads an empty value off.
#[must_use]
pub fn set_first_byte_not_zero(env: Option<&[u8]>) -> bool {
    env.is_some_and(|b| b.first().is_none_or(|&c| c != b'0'))
}

/// The C `v && v[0]` presence-and-non-empty check, the export-tiling and
/// export-metadata reads (`lg1xx_screen.c:1206` and `:1210`), the display-linear
/// read (`lg1xx_state_map.c:1334`) and the non-empty path knobs: on when the
/// value is set and non-empty, an empty value off.
#[must_use]
pub fn set_non_empty(env: Option<&[u8]>) -> bool {
    env.is_some_and(|b| !b.is_empty())
}

/// The bare `v != NULL` presence check, the `LG1XX_NO_ACO` and friends
/// (`lg1xx_compiler.c:1393`) and the path knobs: on when the value is set, an
/// empty value counting as on.
#[must_use]
pub fn env_set(env: Option<&[u8]>) -> bool {
    env.is_some()
}

/// The Mesa `debug_parse_bool_option` (`src/util/u_debug.c`), which
/// `debug_get_bool_option` calls: NULL gives the carried default, the exact
/// `"0"` is false and the exact `"1"` is true under a case-sensitive compare,
/// `n`/`no`/`f`/`false` are false and `y`/`yes`/`t`/`true` are true under the
/// C `strcasecmp` case fold, and everything else including an empty value gives
/// the default. The `default` is the per-knob default the C passes to
/// `debug_get_bool_option`.
#[must_use]
pub fn debug_bool(env: Option<&[u8]>, default: bool) -> bool {
    let Some(b) = env.filter(|b| !b.is_empty()) else {
        return default;
    };
    if b == b"0" {
        return false;
    }
    if b == b"1" {
        return true;
    }
    if ci_eq(b, b"n") || ci_eq(b, b"no") || ci_eq(b, b"f") || ci_eq(b, b"false") {
        return false;
    }
    if ci_eq(b, b"y") || ci_eq(b, b"yes") || ci_eq(b, b"t") || ci_eq(b, b"true") {
        return true;
    }
    default
}

/// The C `v && strcmp(v, lit) == 0` (`lg1xx_aco_isel.cpp:146`, `:128`,
/// `lg1xx_context.c:408`): true when the value equals the literal exactly, no
/// case fold and no trim, the `strcmp` semantics.
#[must_use]
pub fn equals_literal(env: Option<&[u8]>, lit: &str) -> bool {
    env.is_some_and(|b| b == lit.as_bytes())
}

/// The C `v && (strcmp(v, a) == 0 || ...)` (`lg1xx_aco_isel.cpp:117`,
/// `lg1xx_screen.c:1218`): true when the value equals any of the literals
/// exactly, the `strcmp` chain semantics.
#[must_use]
pub fn equals_one_of(env: Option<&[u8]>, lits: &[&str]) -> bool {
    env.is_some_and(|b| lits.iter().any(|&lit| b == lit.as_bytes()))
}

/// The base-0 unsigned accumulation over the env bytes, the `strtoul`/`strtoull`
/// base-0 semantics: skip the C isspace set, read an optional sign, detect the
/// base on a `0x` or leading-`0` prefix, and accumulate the digit run with a
/// wrapping multiply-add, the C `(unsigned)` or `(uint64_t)` result being that
/// accumulation. A negative sign negates the accumulation, wrapping like the C
/// unsigned result. `bits` is 32 or 64, the accumulation width the C cast
/// truncates to. A value past the width diverges from the glibc ERANGE
/// saturation, an edge the debug knobs never reach.
fn base0_unsigned_at(bytes: &[u8], bits: u32) -> u64 {
    let mut i = 0;
    while i < bytes.len() && is_c_space(bytes[i]) {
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
    let mut acc: u64 = 0;
    while i < bytes.len() {
        let Some(digit) = digit_value(bytes[i], base) else {
            break;
        };
        acc = acc
            .wrapping_mul(u64::from(base))
            .wrapping_add(u64::from(digit));
        i += 1;
    }
    let value = if negative { acc.wrapping_neg() } else { acc };
    truncate_to_bits(value, bits)
}

/// Truncate `value` to the low `bits` bits, the C `(unsigned)` or `(uint64_t)`
/// cast that narrows the accumulated result.
fn truncate_to_bits(value: u64, bits: u32) -> u64 {
    if bits >= 64 {
        value
    } else {
        value & ((1u64 << bits) - 1)
    }
}

/// The C `if (ev) x = (unsigned)strtoul(ev, NULL, 0)` shape, the millisecond and
/// count knobs whose variable keeps its initialised default when the env is
/// unset: an unset value gives the carried default, a set value (including an
/// empty one, `strtoul("") == 0`) gives the base-0 parse. The C casts the
/// `unsigned long` result to `unsigned` (u32), so a value past u32 truncates in
/// the C, while this rule carries the u64 accumulation without that truncation, a
/// divergence that matters only for a value past u32, which these knobs never
/// carry. The carried default is the variable's initialisation the C sets before
/// the read.
#[must_use]
pub fn uint(env: Option<&[u8]>, default: u64) -> u64 {
    match env {
        None => default,
        Some(b) => base0_unsigned_at(b, 64),
    }
}

/// The C `env_uint` helper (`lg1xx_aco_ra.cpp:93`): `if (!s || !*s) return dflt`,
/// so an unset OR empty value gives the carried default and a set non-empty value
/// gives the base-0 u64 parse. Distinct from [`uint`], which reads an empty value
/// as 0, so the two diverge only on an empty value. Like [`uint`], the C casts the
/// `unsigned long` result to `unsigned` (u32) (`lg1xx_aco_ra.cpp:98`), so a value
/// past u32 truncates in the C while this rule carries the u64 accumulation, a
/// divergence that matters only for a value past u32, which these knobs never
/// carry.
#[must_use]
pub fn env_uint(env: Option<&[u8]>, default: u64) -> u64 {
    match env {
        None | Some([]) => default,
        Some(b) => base0_unsigned_at(b, 64),
    }
}

/// The C `oracle_timeout_ms` (`lg1xx_oracle.c:85` to `:97`): a base-10 `strtol`
/// over the bytes with a non-empty guard, a value in `(0, 600000]` is returned
/// and an unset, empty, negative, out-of-range or invalid value gives
/// `ORACLE_DEFAULT_TIMEOUT_MS` 10000 (`lg1xx_oracle.c:48`). The base is 10, not
/// the base-0 the other numeric rules use, so a leading zero is decimal and a
/// `0x` prefix stops the parse at the `x`. The C `strtol` saturates at `LONG_MAX`
/// on overflow while this rule wraps in i64, so a value past i64 saturates in the
/// C above the range and gives the default while the wrapped i64 can land in the
/// range, a divergence that matters only for a value past i64, which this knob
/// never carries.
#[must_use]
pub fn oracle_timeout_ms(env: Option<&[u8]>) -> u64 {
    // The C ORACLE_DEFAULT_TIMEOUT_MS (lg1xx_oracle.c:48), the fallback the two
    // default arms share, one owner.
    const DEFAULT: u64 = 10_000;
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return DEFAULT,
    };
    let mut i = 0;
    while i < bytes.len() && is_c_space(bytes[i]) {
        i += 1;
    }
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut acc: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .wrapping_mul(10)
            .wrapping_add(i64::from(bytes[i] - b'0'));
        i += 1;
    }
    let ms = if negative { acc.wrapping_neg() } else { acc };
    if ms > 0 && ms <= 600_000 {
        // INFALLIBLE: ms is in (0, 600000] here, so the u64 conversion never fails.
        u64::try_from(ms).unwrap_or(u64::MAX)
    } else {
        DEFAULT
    }
}

/// The C `lg1xx_cb_read_parse_dw` (`lg1xx_readback.c:30` to `:43`): a `strtoul`
/// whose base is 16 only for a `0x` or `0X` prefix and 10 otherwise, never the
/// base-0 octal detection, so a leading zero is decimal. The whole string must be
/// consumed and the value must fit u32, and the caller falls to the carried
/// default on an empty digit run, a trailing character or a past-u32 value
/// (`lg1xx_readback.c:142` to `:149`). The C `strtoul` saturates at `ULONG_MAX`
/// on overflow while this rule wraps in u64, so a value past u64 saturates in the
/// C above u32 and gives the default while the wrapped u64 can land at or below
/// u32 and be accepted, a divergence that matters only for a value past u64,
/// which this knob never carries.
#[must_use]
pub fn strict_dword(env: Option<&[u8]>, default: u64) -> u64 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return default,
    };
    // The C base pick reads the raw first two bytes (lg1xx_readback.c:36): a 0x or
    // 0X prefix is hex, otherwise decimal, no octal detection. It reads s[0] and
    // s[1] before any whitespace skip, so a leading space forces base 10.
    let base: u32 = if bytes.len() >= 2 && bytes[0] == b'0' && matches!(bytes[1], b'x' | b'X') {
        16
    } else {
        10
    };
    let mut i = 0;
    while i < bytes.len() && is_c_space(bytes[i]) {
        i += 1;
    }
    // strtoul accepts an optional sign (C standard), a '-' negating the unsigned
    // result.
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    // strtoul consumes a 0x prefix only when the base is 16, so a leading space
    // (base 10) leaves the 0x as a trailing character and the value is rejected.
    if base == 16 && i + 1 < bytes.len() && bytes[i] == b'0' && matches!(bytes[i + 1], b'x' | b'X')
    {
        i += 2;
    }
    let digits_start = i;
    let mut acc: u64 = 0;
    while i < bytes.len() {
        let Some(digit) = digit_value(bytes[i], base) else {
            break;
        };
        acc = acc
            .wrapping_mul(u64::from(base))
            .wrapping_add(u64::from(digit));
        i += 1;
    }
    let value = if negative { acc.wrapping_neg() } else { acc };
    // The C rejects an empty digit run (end == s), a trailing character
    // (*end != '\0') and a value past u32 (v > 0xffffffff) (lg1xx_readback.c:39).
    if i == digits_start || i != bytes.len() || value > 0xffff_ffff {
        return default;
    }
    value
}

/// The C guarded range read (`lg1xx_screen.c:222` to `:228`): a first-byte-not-
/// zero guard skips the parse for an unset, empty or leading-zero value, a
/// signed base-0 `strtol` reads the rest, and a value outside `[lo, hi]` gives the
/// carried default. The C `LG1XX_MAX_RT_CAP` carries default 1, lo 1 and
/// `PIPE_MAX_COLOR_BUFS` 8 (`lg1xx_state_map.c:1461`).
#[must_use]
pub fn uint_guarded(env: Option<&[u8]>, default: u64, lo: u64, hi: u64) -> u64 {
    let bytes = match env {
        Some(b) if !b.is_empty() && b[0] != b'0' => b,
        _ => return default,
    };
    // The C reads a signed base-0 strtol and compares it signed
    // (lg1xx_screen.c:225 to :226), so a negative value fails the lower bound.
    let n = base0_signed_at(bytes);
    // INFALLIBLE: lo and hi are small non-negative bounds, the i64 conversions hold.
    let lo_i = i64::try_from(lo).unwrap_or(i64::MAX);
    let hi_i = i64::try_from(hi).unwrap_or(i64::MAX);
    if n >= lo_i && n <= hi_i {
        // INFALLIBLE: n >= lo_i >= 0 here, so the C (unsigned)n cast holds.
        u64::try_from(n).unwrap_or(u64::MAX)
    } else {
        default
    }
}

/// The C positive-guard read (`lg1xx_context.c:5844` to `:5847` and `:5767` to
/// `:5771`): a non-empty guard, then a base-0 `strtol`, and the value is used only
/// when it is positive, clamped to the carried max when one is set, with the
/// carried default for an unset, empty, zero or negative value. The C
/// `LG1XX_DUMP_CB_N` carries default 4 and max 64, `LG1XX_DUMP_TEX_DWORDS`
/// default 64 and no max. The C casts the `long` result to `unsigned` (u32) at
/// the assignment and `strtol` saturates at `LONG_MAX` on overflow, so a value
/// past u32 truncates in the C and one past i64 saturates there while this rule
/// carries the u64 accumulation and wraps in i64, divergences that matter only
/// past those widths, which these knobs never carry.
#[must_use]
pub fn positive_uint(env: Option<&[u8]>, default: u64, max: Option<u64>) -> u64 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return default,
    };
    let value = base0_signed_at(bytes);
    if value <= 0 {
        return default;
    }
    // INFALLIBLE: value is positive here, so the u64 conversion never fails.
    let value_u = u64::try_from(value).unwrap_or(u64::MAX);
    match max {
        Some(m) => value_u.min(m),
        None => value_u,
    }
}

/// The C masked offset read (`lg1xx_aco_isel.cpp:1121` to `:1124`): a non-empty
/// guard, then a base-0 `strtoul` masked to the low bits the immediate field
/// carries, and the carried default for an unset or empty value. The C
/// `LG1XX_V0_PROBE_OFF` masks to `0xff`, the MUBUF offset immediate range.
#[must_use]
pub fn masked_uint(env: Option<&[u8]>, default: u64, mask: u64) -> u64 {
    let bytes = match env {
        Some(b) if !b.is_empty() => b,
        _ => return default,
    };
    base0_unsigned_at(bytes, 64) & mask
}

/// The C `v ? (int)strtol(v, NULL, 0) : sentinel` signed shape
/// (`lg1xx_context.c:1685`): an unset value gives the carried sentinel, a set
/// value gives the base-0 signed `strtol` result. The `(int)` cast truncates the
/// `long` to i32, so a past-i32 value wraps like the C, and the signed base-0
/// accumulation is `base0_signed_at`. A value past `i64::MAX` diverges from the
/// glibc ERANGE saturation, an edge the attr-index knob never reaches.
#[must_use]
#[expect(
    clippy::as_conversions,
    reason = "the C (int) cast truncates the long to i32"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "the C (int) cast truncates the long to i32, a past-i32 value wraps like the C"
)]
pub fn signed_strtol(env: Option<&[u8]>, sentinel: i32) -> i32 {
    match env {
        None => sentinel,
        Some(b) => base0_signed_at(b) as i32,
    }
}

/// The C `lg1xx_cb_retry_max_attempts` (`lg1xx_context.h:243`): an unset value
/// gives one retry, a set value is a `strtol` base-0 over the bytes clamped at
/// zero for a negative, and the return is the retry count plus one, the total
/// attempts. The `strtol` is the signed i64 accumulation over the bytes, the C
/// `long` being 64-bit on the `x86_64` host and the loongarch64 target.
#[must_use]
#[expect(
    clippy::as_conversions,
    reason = "the C casts the i64 attempt count to int with (int)"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "the C (int) cast truncates the i64 sum to i32, a past-i32 value wraps like the C"
)]
pub fn cb_retry(env: Option<&[u8]>) -> i32 {
    let retries: i64 = match env {
        None => 1,
        Some(b) => {
            let value = base0_signed_at(b);
            if value < 0 { 0 } else { value }
        }
    };
    // The C returns `(int)(retries + 1)` (`lg1xx_context.h:255`), the i64 sum
    // wrapping at the top and the (int) cast truncating it to i32, so a past-i32
    // value wraps like the C rather than saturating at i32::MAX.
    retries.wrapping_add(1) as i32
}

/// The signed base-0 accumulation over the env bytes, the `strtol` semantics:
/// the same skip, sign and base detection as [`base0_unsigned_at`] but an i64
/// wrapping accumulation, the C `long` result. A negative sign keeps the sign.
fn base0_signed_at(bytes: &[u8]) -> i64 {
    let mut i = 0;
    while i < bytes.len() && is_c_space(bytes[i]) {
        i += 1;
    }
    let negative = i < bytes.len() && bytes[i] == b'-';
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut base: u32 = 10;
    if i + 1 < bytes.len() && bytes[i] == b'0' && matches!(bytes[i + 1], b'x' | b'X') {
        base = 16;
        i += 2;
    } else if i < bytes.len() && bytes[i] == b'0' {
        base = 8;
        i += 1;
    }
    let mut acc: i64 = 0;
    while i < bytes.len() {
        let Some(digit) = digit_value(bytes[i], base) else {
            break;
        };
        acc = acc
            .wrapping_mul(i64::from(base))
            .wrapping_add(i64::from(digit));
        i += 1;
    }
    if negative { acc.wrapping_neg() } else { acc }
}

/// The C `lg1xx_rb_swap_fix` (`lg1xx_context.c:1325`): unset or empty gives 1,
/// the exact `"0"`, `"off"`, `"no"` or `"false"` (the C `| 0x20` case fold) give
/// 0, the exact `"2"` gives 2, and any other value gives 1.
#[must_use]
pub fn rb_swap_fix(env: Option<&[u8]>) -> u64 {
    let Some(e) = env.filter(|e| !e.is_empty()) else {
        return 1;
    };
    if e == b"0" || ci_eq(e, b"off") || ci_eq(e, b"no") || ci_eq(e, b"false") {
        return 0;
    }
    if e == b"2" {
        return 2;
    }
    1
}

/// The C `lg1xx_srd_pow2pad_mode` (`lg1xx_context.c:2305`): unset or empty gives
/// 2, a leading `'0'` gives 0, a leading `'1'` gives 1, and any other value
/// gives 2.
#[must_use]
pub fn srd_pow2pad(env: Option<&[u8]>) -> u64 {
    let Some(o) = env.filter(|o| !o.is_empty()) else {
        return 2;
    };
    match o.first() {
        Some(&b'0') => 0,
        Some(&b'1') => 1,
        _ => 2,
    }
}

/// The C `lg1xx_tile_unify` (`lg1xx_state_map.c:243`): `"readback"` gives 2,
/// `"off"` gives 3, `"present"` gives 1, and unset, empty or any other value
/// gives 1. The three compares are case-sensitive `strcmp`.
#[must_use]
pub fn tile_perm_unify(env: Option<&[u8]>) -> u64 {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        if v == b"readback" {
            return 2;
        }
        if v == b"off" {
            return 3;
        }
        if v == b"present" {
            return 1;
        }
    }
    1
}

/// The C `lg1xx_cb_metadata_value` (`lg1xx_screen.c:454`): unset, empty or the
/// exact `"0"` give 0, `"1"`, `"on"`, `"true"`, `"tiled4"` or `"TILED4"` give
/// 0x601002, and any other value is a base-0 `strtoull`. The compares are
/// case-sensitive `strcmp`, so `"Tiled4"` falls through to the `strtoull`.
#[must_use]
pub fn tb_metadata(env: Option<&[u8]>) -> u64 {
    let Some(ev) = env.filter(|ev| !ev.is_empty()) else {
        return 0;
    };
    if ev == b"0" {
        return 0;
    }
    if ev == b"1" || ev == b"on" || ev == b"true" || ev == b"tiled4" || ev == b"TILED4" {
        return 0x60_1002;
    }
    base0_unsigned_at(ev, 64)
}

/// The C `lg1xx_fbo_pin_zsbuf` (`lg1xx_context.c:3431`): unset, empty or the
/// exact `"0"` give 0, `"none"` or `"off"` give 2, and any other value gives 1.
/// The `"none"` and `"off"` compares are case-sensitive `strcmp`.
#[must_use]
pub fn fbo_pin_zsbuf(env: Option<&[u8]>) -> u64 {
    let Some(ev) = env.filter(|ev| !ev.is_empty()) else {
        return 0;
    };
    if ev == b"0" {
        return 0;
    }
    if ev == b"none" || ev == b"off" {
        return 2;
    }
    1
}

/// The C `lg1xx_v0_probe_when` (`lg1xx_context.c:520`) env parse: unset, empty
/// or `"both"` give 0 (match any `at`), `"draw"` gives 1, `"flush"` gives 2 and
/// any other value gives 3 (match no `at`). The C compares the value against the
/// caller's `at` (`"draw"` or `"flush"`), so the consumer reproduces it as
/// `mode == 0 || mode == (at_flush ? 2 : 1)`, the `at` comparison staying with the
/// consumer because this rule sees only the env value.
#[must_use]
pub fn v0_probe_when(env: Option<&[u8]>) -> u64 {
    let Some(v) = env.filter(|v| !v.is_empty()) else {
        return 0;
    };
    if v == b"both" {
        return 0;
    }
    if v == b"draw" {
        return 1;
    }
    if v == b"flush" {
        return 2;
    }
    3
}

/// The C `lg1xx_read_detile_mode` (`lg1xx_context.c:5908`): the exact `"0"`
/// gives 0, `"all"` gives 2, and unset, empty or any other value gives 1. The
/// C accepts `LG1XX_READ_DETILE` and `LG1XX_TILED_READ` as aliases, each row
/// carrying this rule and the alias fallback staying with the consumer.
#[must_use]
pub fn read_detile(env: Option<&[u8]>) -> u64 {
    let Some(ev) = env.filter(|ev| !ev.is_empty()) else {
        return 1;
    };
    if ev == b"0" {
        return 0;
    }
    if ev == b"all" {
        return 2;
    }
    1
}

/// The auto sentinel [`cb_srd_offscreen`] returns for the no-env-override case,
/// the consumer resolving it from the resource bind flags. The C
/// `lg1xx_cbuf_is_offscreen` (`lg1xx_context.c:2106`) never returns this value,
/// it derives 0 or 1 from the bind flags, so 2 marks "no override, resolve it."
pub const CB_SRD_OFFSCREEN_AUTO: u64 = 2;

/// The C `lg1xx_cbuf_is_offscreen` (`lg1xx_context.c:2098`): a leading `'0'`
/// forces the CB offscreen to 0 and a leading `'1'` forces it to 1, and any other
/// value, unset, empty or otherwise, falls to the auto value the C derives from
/// the resource bind flags (`:2106`). The auto arm needs the resource, so the rule
/// returns [`CB_SRD_OFFSCREEN_AUTO`] and the consumer resolves it, the
/// [`KnobRule::V0ProbeWhen`] pattern.
#[must_use]
pub fn cb_srd_offscreen(env: Option<&[u8]>) -> u64 {
    match env {
        Some(b) if b.first() == Some(&b'0') => 0,
        Some(b) if b.first() == Some(&b'1') => 1,
        _ => CB_SRD_OFFSCREEN_AUTO,
    }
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

/// The value a [`KnobRule`] parses an env value into, one variant per rule output
/// type. The [`read`] production read returns this and the consumer matches on the
/// variant it expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobValue {
    /// A boolean knob, the truthy, off-string, default-on, leading-zero,
    /// first-byte, set, debug-bool and equals rules, and the path presence check.
    Bool(bool),
    /// An integer count, the [`retry_count`], [`cb_retry`] and [`signed_strtol`]
    /// rules.
    Count(i32),
    /// A millisecond count, the [`wait_ms`] rule.
    Ms(u32),
    /// An unsigned count or a mode value, the numeric and mode rules: [`uint`],
    /// [`env_uint`], [`oracle_timeout_ms`], [`strict_dword`], [`uint_guarded`],
    /// [`positive_uint`], [`masked_uint`], [`rb_swap_fix`], [`srd_pow2pad`],
    /// [`tile_perm_unify`], [`tb_metadata`], [`fbo_pin_zsbuf`], [`v0_probe_when`],
    /// [`read_detile`] and [`cb_srd_offscreen`].
    Uint(u64),
    /// The [`FlatMode`] enum, the [`flat_mode`] rule.
    Flat(FlatMode),
}

/// One declarative knob: its environment name and the rule that parses its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Knob {
    /// The environment variable name, the C `getenv` or `os_get_option` key.
    pub name: &'static str,
    /// The parsing rule, the distinct C helper that reads the value.
    pub rule: KnobRule,
}

/// The declarative knob table, the one source of truth (`RUST_PORT.md` 6.5).
/// Every distinct driver environment knob the C reads, each row carrying the
/// rule of the C helper that reads it. The names come from the C `getenv`,
/// `os_get_option`, `debug_get_bool_option`, `lg1xx_test_env` and `env_uint`
/// read sites across the Gallium driver and the winsys, and the rule of each is
/// the distinct C parse shape at that site. A knob the C reads through more than
/// one shape carries the rule of its primary reader, and the combination parsers
/// keep their combination logic in the consumer with each constituent env var on
/// its own row.
pub const KNOBS: &[Knob] = &[
    Knob {
        name: "LG1XX_ACO_BARRIER",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_ACO_CMP0",
        rule: KnobRule::EqualsLiteral("reg"),
    },
    Knob {
        name: "LG1XX_ACO_MASK",
        rule: KnobRule::EqualsOneOf(&["pair", "gpupair"]),
    },
    Knob {
        name: "LG1XX_ACO_TEXBIAS",
        rule: KnobRule::EqualsLiteral("degrade"),
    },
    Knob {
        name: "LG1XX_ARENA_IMPORT",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_ATTR_TABLE",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_ATTR_TABLE_RETIRED",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_BO_DUMP",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_CAP_TEXTURE_SWIZZLE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_CB_CLEAR_OFFSCREEN",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_CB_DEADLINE_MS",
        rule: KnobRule::Uint(15000),
    },
    // The C gates on a non-empty value then picks the base by a leading '2'
    // (lg1xx_state_map.c:1335-1336): 0x20801000 for '2', 0x30801000 otherwise.
    // SetNonEmpty carries the presence, the '2' selection stays with the consumer.
    Knob {
        name: "LG1XX_CB_DISPLAY_LINEAR",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_CB_GEOM_DERIVE",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_GEOM_HW49",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_METADATA",
        rule: KnobRule::TbMetadata,
    },
    Knob {
        name: "LG1XX_CB_OFFSCREEN_SURF",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_CB_POLL_MS",
        rule: KnobRule::Uint(200),
    },
    Knob {
        name: "LG1XX_CB_PRESET",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_CB_READ",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_READ_N",
        rule: KnobRule::StrictDword(65536),
    },
    Knob {
        name: "LG1XX_CB_READ_OFF",
        rule: KnobRule::StrictDword(0),
    },
    Knob {
        name: "LG1XX_CB_RETRY",
        rule: KnobRule::CbRetry,
    },
    Knob {
        name: "LG1XX_CB_SENTINEL",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_SETTLE",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_SETTLE_POLL_MS",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_CB_SRD_FORMAT",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CB_SRD_OFFSCREEN",
        rule: KnobRule::CbSrdOffscreen,
    },
    // One C reader distinguishes three states (lg1xx_screen.c:622, non-empty
    // guard at :624): unset or empty allocates, the exact "0" skips the map, a
    // nonzero reserves. Uint(0) collapses unset/empty with "0", so read the raw env.
    Knob {
        name: "LG1XX_CB_VA_FIXED",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_CLEAR_DBCTRL",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_CLEAR_READBACK",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_CLEAR_RT_SLOTS",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_CLEAR_TEXTURE",
        rule: KnobRule::TruthyFirstChar,
    },
    // The C reads this knob two ways and the row carries the primary reader, the
    // full dual-read note lives in the KNOBS.md Multi-shape section, one home.
    Knob {
        name: "LG1XX_CLOSED_SRD",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_DECL_TRACE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_DEPTH_CLEAR_TILED",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_DEPTH_NO_Z32",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_DEPTH_RB_32BIT",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_DRAW1_TEX",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DRAW1_TEX_MUBUF",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DRAW2_DUAL",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DRAW2_EVENT1_FLUSH",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DRAW2_FS_H14",
        rule: KnobRule::Set,
    },
    // The C keeps the prior slot on unset or empty behind a non-empty guard
    // (lg1xx_context.c:3219). Uint(0) returns 0 there, not the prior.
    Knob {
        name: "LG1XX_DRAW2_SLOT20",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_DRAW2_TEX",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DRAW2_VS_FIXED",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DUMP_CB",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_DUMP_CB_N",
        rule: KnobRule::PositiveUint {
            default: 4,
            max: Some(64),
        },
    },
    Knob {
        name: "LG1XX_DUMP_CFG",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DUMP_IR",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DUMP_NIR",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_DUMP_SHADER",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DUMP_SRD",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_DUMP_TEX",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_DUMP_TEX_DWORDS",
        rule: KnobRule::PositiveUint {
            default: 64,
            max: None,
        },
    },
    Knob {
        name: "LG1XX_DUMP_VBO",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_ENC_DIAG",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_ESSL300",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_EXPORT_METADATA",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_EXPORT_MODIFIER",
        rule: KnobRule::EqualsOneOf(&["1", "3"]),
    },
    Knob {
        name: "LG1XX_EXPORT_TILING",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_EXP_DONE_LAST_MRT",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_EXTERNAL_IB",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_FBO_CLEAR_OFFSCREEN",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_FBO_PIN_ZSBUF",
        rule: KnobRule::FboPinZsBuf,
    },
    Knob {
        name: "LG1XX_FLUSH_WAIT",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS2_IMPORT",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_FS_BIN",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_FS_FLAT_INTERP",
        rule: KnobRule::FlatMode,
    },
    Knob {
        name: "LG1XX_FS_HEAD_FROM_CARRIERS",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS_HEAD_LEGACY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS_HEAD_ORACLE_MAX",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS_HEAD_RAISE_ONLY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS_MIMG_EXEC",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_FS_UBO_FIX",
        rule: KnobRule::OffString,
    },
    Knob {
        name: "LG1XX_FS_USERDATA",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_FS_WQM_PROLOGUE",
        rule: KnobRule::FirstByteZero,
    },
    Knob {
        name: "LG1XX_GEM_METADATA",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_IB_DUMP_FILE",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_IMG_DST_SEL_DEPTH",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_IMPORT_LAYOUT",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_IMPORT_MAP_CHK",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_IMPORT_TILING",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_INDEXED_REJECT",
        rule: KnobRule::SetFirstByteNotZero,
    },
    Knob {
        name: "LG1XX_MAP_RETRY",
        rule: KnobRule::RetryCount,
    },
    Knob {
        name: "LG1XX_MAX_RT_CAP",
        rule: KnobRule::UintGuarded {
            default: 1,
            lo: 1,
            hi: 8,
        },
    },
    Knob {
        name: "LG1XX_MTBUF",
        rule: KnobRule::FirstByteOne,
    },
    Knob {
        name: "LG1XX_MULTIDRAW",
        rule: KnobRule::TruthyFirstChar,
    },
    // The row carries the skip predicate: the C returns 0 when the first byte
    // is '0' (lg1xx_context.c:2708), so provisioning runs when the rule is false.
    Knob {
        name: "LG1XX_MULTITEX",
        rule: KnobRule::FirstByteZero,
    },
    Knob {
        name: "LG1XX_MULTITEX_UNITS",
        rule: KnobRule::SetFirstByteNotZero,
    },
    Knob {
        name: "LG1XX_NO_ACO",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_NO_ARENA_WRITES",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_NO_RESERVE_VMID",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_NO_SUBMIT",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_PACK_WH_LEGACY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_PAD_256",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_PITCH_MIN64",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_PITCH_UNIFY",
        rule: KnobRule::NotFirstByteZero,
    },
    Knob {
        name: "LG1XX_PRESENT_DETILE",
        rule: KnobRule::OffString,
    },
    Knob {
        name: "LG1XX_PRESENT_DETILE_BIND",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_PRESENT_DETILE_ONCE",
        rule: KnobRule::OffString,
    },
    // The C also reads this through lg1xx_test_env (lg1xx_state_map.c:1341,
    // TruthyFirstChar), diverging from the bare presence on an empty value and
    // on "0", so a consumer porting that site reads the first char.
    Knob {
        name: "LG1XX_PRESENT_LINEAR_CB",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_PS_ADDR_FROM_COMPILER",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_RA_FALLBACK",
        rule: KnobRule::EnvUint(1),
    },
    Knob {
        name: "LG1XX_RA_TRACE",
        rule: KnobRule::EnvUint(0),
    },
    Knob {
        name: "LG1XX_RA_UNDEF_TEMP",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_RA_WIDE_ALIAS_FIX",
        rule: KnobRule::OffString,
    },
    Knob {
        name: "LG1XX_RB_SWAP_FIX",
        rule: KnobRule::RbSwapFix,
    },
    Knob {
        name: "LG1XX_READ_DETILE",
        rule: KnobRule::ReadDetile,
    },
    Knob {
        name: "LG1XX_READ_WAIT_MS",
        rule: KnobRule::WaitMs,
    },
    Knob {
        name: "LG1XX_REPLICA",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_REPLICA_DIR",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_RT_BLEND_NONINDEP",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_RT_BLEND_SLOTS",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_RT_CB_SRD_SLOTS",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_RT_METADATA_DISPLAY",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_RT_NUM_BITS",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_S23_CONST",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SAMP_FILTER",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_SCISSOR_CLEAR",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SHADER_ORACLE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_SHADER_ORACLE_HELPER",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_SHADER_ORACLE_STRICT",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_SHADER_ORACLE_TIMEOUT_MS",
        rule: KnobRule::OracleTimeoutMs,
    },
    Knob {
        name: "LG1XX_SHADER_ORACLE_VERBOSE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_SIZE_DERIVE",
        rule: KnobRule::NotFirstByteZero,
    },
    Knob {
        name: "LG1XX_SLOT21_22_LEGACY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SLOT32_LEGACY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SLOT86_RESET",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SLOT96_FROM_ATTRS",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SLOT_PARITY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SPI_INPUT_MAP",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SRD_BASE_LEVEL",
        rule: KnobRule::FirstByteOne,
    },
    Knob {
        name: "LG1XX_SRD_BASE_MASK",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SRD_PITCH_ALIGN",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_SRD_PITCH_POW2",
        rule: KnobRule::FirstByteOne,
    },
    Knob {
        name: "LG1XX_SRD_POW2PAD",
        rule: KnobRule::SrdPow2Pad,
    },
    Knob {
        name: "LG1XX_STRIDE_KERNEL_ALIGN",
        rule: KnobRule::DebugBool(false),
    },
    // The C also reads this through lg1xx_test_env at lg1xx_state_map.c:2172
    // and :2190 (TruthyFirstChar), diverging from the bare presence on an empty
    // value and on "0", so a consumer porting those sites reads the first char.
    Knob {
        name: "LG1XX_STRIDE_TRUTH",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_TEST_CLEAR_IA_BIT22",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_TEST_D4_SINGLE_FETCH",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_TEST_IA_S45_ARENA",
        rule: KnobRule::TruthyFirstChar,
    },
    // The C keeps the prior slot on unset or empty behind a non-empty guard
    // (lg1xx_state_map.c:1012). The prior is 0 here, so Uint(0) coincides.
    Knob {
        name: "LG1XX_TEST_S10",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_TEST_SLOT68_BIT11",
        rule: KnobRule::TruthyFirstChar,
    },
    // The C keeps the prior slot on unset or empty behind a non-empty guard
    // (lg1xx_state_map.c:1184). Uint(0) returns 0 there, not the prior.
    Knob {
        name: "LG1XX_TEST_SLOT96_VAL",
        rule: KnobRule::Uint(0),
    },
    // Block note for the TEST_SRD rows below. The C gates the four value fields
    // on a presence check (lg1xx_context.c:1684), keeping their prior on unset and
    // assigning 0 on empty like Uint(0), so the divergence is only on unset.
    // TEST_SRD_ATTR is an attr selector, not a value field. The C parses it as a
    // signed (int)strtol keeping -1 on unset (lg1xx_context.c:1685), so it carries
    // the faithful SignedStrtol rule with the -1 sentinel the C uses. The C gate at
    // :1689 tests `attr_gate >= 0`. A set value below zero therefore behaves like
    // the -1 sentinel and overrides every attribute. A non-negative set value
    // selects that one index. The (int) truncation wraps a past-i32 value like the C.
    Knob {
        name: "LG1XX_TEST_SRD_ATTR",
        rule: KnobRule::SignedStrtol { sentinel: -1 },
    },
    Knob {
        name: "LG1XX_TEST_SRD_FMT",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_TEST_SRD_NUMREC",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_TEST_SRD_OFF",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_TEST_SRD_STRIDE",
        rule: KnobRule::Uint(0),
    },
    // The C guards on a non-empty value and a positive parse (lg1xx_context.c:
    // 2358 and 2360, v && v[0] then n > 0), falling through to the view's
    // first_level (:2363) otherwise, so Uint(0) carries the numeric parse and
    // the guards and the view-level fall-through stay with the consumer.
    Knob {
        name: "LG1XX_TEX_FORCE_FIRST_LEVEL",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_TEX_LEVEL_STRIDE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_TEX_PITCH_LEVEL",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_TEX_VA_SMALL",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_TILED_READ",
        rule: KnobRule::ReadDetile,
    },
    Knob {
        name: "LG1XX_TILE_MACRO_SWAP",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_TILE_PERM_UNIFY",
        rule: KnobRule::TilePermUnify,
    },
    Knob {
        name: "LG1XX_TILE_XY_SWAP",
        rule: KnobRule::TruthyFirstChar,
    },
    // The C also reads this through lg1xx_test_env at lg1xx_state_map.c:322
    // and :2179 (TruthyFirstChar), which treats the off words "no" and "false"
    // as on while the debug-bool rule gives the false default, so a consumer
    // porting those sites reads the first char.
    Knob {
        name: "LG1XX_TRACE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_TRANSFER_MAP",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_UNIFORM_OFF_FIX",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_V0_PROBE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_V0_PROBE_MODE",
        rule: KnobRule::EqualsLiteral("mask"),
    },
    Knob {
        name: "LG1XX_V0_PROBE_OFF",
        rule: KnobRule::MaskedUint {
            default: 0,
            mask: 0xff,
        },
    },
    Knob {
        name: "LG1XX_V0_PROBE_WHEN",
        rule: KnobRule::V0ProbeWhen,
    },
    Knob {
        name: "LG1XX_VA_FREE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_VA_MGR_SHARED",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_VA_UNMAP_TRACE",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_VBO_ATTR_SLOTS",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_VBO_FALLBACK_BARRIER",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_VBO_OFFSET_FIX",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_VBO_TRACE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_VBO_VA_REQUIRED",
        rule: KnobRule::SetFirstByteNotZero,
    },
    Knob {
        name: "LG1XX_VBO_VA_SMALL",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_VIEWPORT_DERIVE",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_VS2_IMPORT",
        rule: KnobRule::Path,
    },
    Knob {
        name: "LG1XX_VS_BIN",
        rule: KnobRule::SetNonEmpty,
    },
    Knob {
        name: "LG1XX_VS_PSIZ_DROP",
        rule: KnobRule::TruthyWhole,
    },
    Knob {
        name: "LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_VS_SRD_ALLATTR_SGPR_ONLY",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_VS_SRD_SGPR",
        rule: KnobRule::DefaultOnOffIfZero,
    },
    Knob {
        name: "LG1XX_VS_SRD_SGPR_ALLATTR",
        rule: KnobRule::FirstByteZero,
    },
    Knob {
        name: "LG1XX_VS_SRD_SGPR_N4",
        rule: KnobRule::TruthyWhole,
    },
    // Two C shapes read this knob: the tex-fetch policy (lg1xx_aco_isel.cpp:180,
    // the primary reader this row carries, unset off) and the VS tex-unit
    // provisioning gate (lg1xx_context.c:2767), which provisions on unset.
    Knob {
        name: "LG1XX_VTF",
        rule: KnobRule::SetFirstByteNotZero,
    },
    Knob {
        name: "LG1XX_VTF_TRACE",
        rule: KnobRule::DebugBool(false),
    },
    Knob {
        name: "LG1XX_WAIT_FENCE_SEQ",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_WAIT_TRACE",
        rule: KnobRule::TruthyFirstChar,
    },
    Knob {
        name: "LG1XX_WARMUP",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_WITH_DUAL",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_WITH_WARMUP",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_WITH_X11",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_WITH_XDMA",
        rule: KnobRule::Set,
    },
    Knob {
        name: "LG1XX_XDMA_DELAY_US",
        rule: KnobRule::Uint(0),
    },
    Knob {
        name: "LG1XX_Z16_TEX_PROMOTE",
        rule: KnobRule::DebugBool(true),
    },
    Knob {
        name: "LG1XX_ZBUF_Z16_FORCE_D24",
        rule: KnobRule::DebugBool(false),
    },
];
impl KnobRule {
    /// Parse the encoded env bytes into a [`KnobValue`], dispatching to the rule
    /// function this variant names. Pure, the env read stays with the caller, the
    /// [`read`] production read being the one place that reads env.
    #[must_use]
    pub fn parse(self, env: Option<&[u8]>) -> KnobValue {
        match self {
            KnobRule::TruthyFirstChar => KnobValue::Bool(truthy_first_char(env)),
            KnobRule::TruthyWhole => KnobValue::Bool(truthy_whole(env)),
            KnobRule::OffString => KnobValue::Bool(off_string(env)),
            KnobRule::DefaultOnOffIfZero => KnobValue::Bool(default_on_off_if_zero(env)),
            KnobRule::NotFirstByteZero => KnobValue::Bool(not_first_byte_zero(env)),
            KnobRule::FirstByteZero => KnobValue::Bool(first_byte_zero(env)),
            KnobRule::FirstByteOne => KnobValue::Bool(first_byte_one(env)),
            KnobRule::SetFirstByteNotZero => KnobValue::Bool(set_first_byte_not_zero(env)),
            KnobRule::SetNonEmpty => KnobValue::Bool(set_non_empty(env)),
            // Set and Path share the presence check, the path knobs carrying only
            // the documentation that their value is a path.
            KnobRule::Set | KnobRule::Path => KnobValue::Bool(env_set(env)),
            KnobRule::DebugBool(default) => KnobValue::Bool(debug_bool(env, default)),
            KnobRule::EqualsLiteral(lit) => KnobValue::Bool(equals_literal(env, lit)),
            KnobRule::EqualsOneOf(lits) => KnobValue::Bool(equals_one_of(env, lits)),
            KnobRule::RetryCount => KnobValue::Count(retry_count(env)),
            KnobRule::WaitMs => KnobValue::Ms(wait_ms(env)),
            KnobRule::Uint(default) => KnobValue::Uint(uint(env, default)),
            KnobRule::EnvUint(default) => KnobValue::Uint(env_uint(env, default)),
            KnobRule::CbRetry => KnobValue::Count(cb_retry(env)),
            KnobRule::OracleTimeoutMs => KnobValue::Uint(oracle_timeout_ms(env)),
            KnobRule::StrictDword(default) => KnobValue::Uint(strict_dword(env, default)),
            KnobRule::UintGuarded { default, lo, hi } => {
                KnobValue::Uint(uint_guarded(env, default, lo, hi))
            }
            KnobRule::PositiveUint { default, max } => {
                KnobValue::Uint(positive_uint(env, default, max))
            }
            KnobRule::MaskedUint { default, mask } => {
                KnobValue::Uint(masked_uint(env, default, mask))
            }
            KnobRule::SignedStrtol { sentinel } => KnobValue::Count(signed_strtol(env, sentinel)),
            KnobRule::FlatMode => KnobValue::Flat(flat_mode(env)),
            KnobRule::RbSwapFix => KnobValue::Uint(rb_swap_fix(env)),
            KnobRule::SrdPow2Pad => KnobValue::Uint(srd_pow2pad(env)),
            KnobRule::TilePermUnify => KnobValue::Uint(tile_perm_unify(env)),
            KnobRule::TbMetadata => KnobValue::Uint(tb_metadata(env)),
            KnobRule::FboPinZsBuf => KnobValue::Uint(fbo_pin_zsbuf(env)),
            KnobRule::V0ProbeWhen => KnobValue::Uint(v0_probe_when(env)),
            KnobRule::ReadDetile => KnobValue::Uint(read_detile(env)),
            KnobRule::CbSrdOffscreen => KnobValue::Uint(cb_srd_offscreen(env)),
        }
    }
}

/// The knob the [`KNOBS`] table lists under this environment name, None when the
/// table does not list it. The name lookup that lets a consumer reach a knob's
/// rule through the table instead of hardcoding it.
#[must_use]
pub fn find(name: &str) -> Option<&'static Knob> {
    KNOBS.iter().find(|k| k.name == name)
}

/// The production read: read one knob's value by its environment name, the env
/// read and the parse rule both owned by the [`KNOBS`] table, the durable
/// single-owner form (`RUST_PORT.md` 6.5). None when the table does not list the
/// name. The `var_os` read hands the rule the encoded bytes the C `getenv` sees,
/// matching the winsys `env_knob_on` seam, and the rule comes from the table row
/// rather than a hardcoded call.
#[must_use]
pub fn read(name: &str) -> Option<KnobValue> {
    let knob = find(name)?;
    let env = std::env::var_os(knob.name);
    Some(
        knob.rule
            .parse(env.as_deref().map(std::ffi::OsStr::as_encoded_bytes)),
    )
}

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

    /// The not-first-byte-zero rule: on unless the value is set and its first
    /// byte is `'0'`, so any leading zero is off, not only the exact `"0"`, the
    /// C `!(v && v[0] == '0')`. Unset and empty are on. Negative control:
    /// comparing the whole value to `"0"` (the `default_on_off_if_zero` shape)
    /// makes `"01"` on, failing its assert, and inverting the default makes
    /// `"1"` off, failing its assert.
    #[test]
    fn not_first_byte_zero_marks_any_leading_zero() {
        assert!(not_first_byte_zero(None));
        assert!(not_first_byte_zero(Some(b"")));
        assert!(not_first_byte_zero(Some(b"1")));
        assert!(not_first_byte_zero(Some(b"abc")));
        assert!(!not_first_byte_zero(Some(b"0")));
        assert!(!not_first_byte_zero(Some(b"00")));
        assert!(!not_first_byte_zero(Some(b"01")));
        assert!(!not_first_byte_zero(Some(b"0reject")));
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

    /// The first-byte-one rule: true when the value is set and its first byte is
    /// `'1'`, the C `v && v[0] == '1'`. Negative control: replacing the
    /// first-byte test with a whole-value test makes `"11"` false, failing its
    /// assert, and testing `'0'` instead makes `"0"` true, failing its assert.
    #[test]
    fn first_byte_one_marks_the_leading_one() {
        assert!(first_byte_one(Some(b"1")));
        assert!(first_byte_one(Some(b"11")));
        assert!(first_byte_one(Some(b"1abc")));
        assert!(!first_byte_one(Some(b"")));
        assert!(!first_byte_one(Some(b"0")));
        assert!(!first_byte_one(Some(b"01")));
        assert!(!first_byte_one(Some(b"2")));
        assert!(!first_byte_one(None));
    }

    /// The set-first-byte-not-zero rule: on when the value is set and its first
    /// byte is not `'0'`, an empty value counting as on because its first byte
    /// `'\0'` is not `'0'`, and unset off, the C `s && s[0] != '0'`. So `"1"`,
    /// `"abc"`, `" 1"` and the empty value are on and `"0"`, `"00"`, `"01"` and
    /// unset are off. Negative control: requiring a non-empty value (the
    /// `truthy_first_char` shape) makes the empty value off, failing its assert,
    /// and comparing the whole value to `"0"` (the `truthy_whole` shape) makes
    /// `"01"` on, failing its assert.
    #[test]
    fn set_first_byte_not_zero_reads_an_empty_value_on() {
        assert!(set_first_byte_not_zero(Some(b"1")));
        assert!(set_first_byte_not_zero(Some(b"abc")));
        assert!(set_first_byte_not_zero(Some(b" 1")));
        assert!(set_first_byte_not_zero(Some(b"")));
        assert!(!set_first_byte_not_zero(Some(b"0")));
        assert!(!set_first_byte_not_zero(Some(b"00")));
        assert!(!set_first_byte_not_zero(Some(b"01")));
        assert!(!set_first_byte_not_zero(None));
    }

    /// The set-non-empty rule: on when the value is set and non-empty, an empty
    /// value off, the C `v && v[0]`. Negative control: dropping the non-empty
    /// check (the `env_set` shape) makes the empty value on, failing its assert,
    /// and testing the first byte not `'0'` (the `set_first_byte_not_zero`
    /// shape) makes `"0"` on, failing its assert.
    #[test]
    fn set_non_empty_marks_a_set_non_empty_value() {
        assert!(set_non_empty(Some(b"1")));
        assert!(set_non_empty(Some(b"0")));
        assert!(set_non_empty(Some(b"abc")));
        assert!(!set_non_empty(Some(b"")));
        assert!(!set_non_empty(None));
    }

    /// The bare presence rule: on when the value is set, an empty value counting
    /// as on, the C `v != NULL`. Negative control: dropping the presence check
    /// (reading the first byte) makes the empty value off, failing its assert.
    #[test]
    fn env_set_marks_a_set_value() {
        assert!(env_set(Some(b"")));
        assert!(env_set(Some(b"1")));
        assert!(env_set(Some(b"0")));
        assert!(!env_set(None));
    }

    /// The debug-bool rule: the carried default for unset and empty, false for
    /// `"0"` and the case-folded `n`/`no`/`f`/`false`, true for `"1"` and the
    /// case-folded `y`/`yes`/`t`/`true`, and the default for any other value,
    /// the Mesa `debug_parse_bool_option`. Negative control: a case-sensitive
    /// word compare makes `"NO"` not false, failing its assert, and reading an
    /// empty value as false instead of the default fails the empty arm.
    #[test]
    fn debug_bool_follows_the_mesa_debug_parse() {
        assert!(debug_bool(None, true));
        assert!(!debug_bool(None, false));
        assert!(debug_bool(Some(b""), true));
        assert!(!debug_bool(Some(b""), false));
        assert!(!debug_bool(Some(b"0"), true));
        assert!(debug_bool(Some(b"1"), false));
        assert!(!debug_bool(Some(b"no"), true));
        assert!(!debug_bool(Some(b"NO"), true));
        assert!(!debug_bool(Some(b"false"), true));
        assert!(debug_bool(Some(b"yes"), false));
        assert!(debug_bool(Some(b"YES"), false));
        assert!(debug_bool(Some(b"t"), false));
        assert!(debug_bool(Some(b"garbage"), true));
        assert!(!debug_bool(Some(b"garbage"), false));
    }

    /// The equals-literal and equals-one-of rules: true when the value equals the
    /// literal or any literal exactly, the C `strcmp` chain, no case fold and no
    /// trim. Negative control: a case-insensitive compare makes `"REG"` match
    /// `"reg"`, failing its assert, and trimming before the compare makes `"reg "`
    /// match `"reg"`, failing its assert.
    #[test]
    fn equals_rules_match_the_literal_exactly() {
        assert!(equals_literal(Some(b"reg"), "reg"));
        assert!(!equals_literal(Some(b"REG"), "reg"));
        assert!(!equals_literal(Some(b"reg "), "reg"));
        assert!(!equals_literal(None, "reg"));
        assert!(!equals_literal(Some(b""), "reg"));
        assert!(equals_one_of(Some(b"pair"), &["pair", "gpupair"]));
        assert!(equals_one_of(Some(b"gpupair"), &["pair", "gpupair"]));
        assert!(!equals_one_of(Some(b"PAIR"), &["pair", "gpupair"]));
        assert!(!equals_one_of(Some(b"solo"), &["pair", "gpupair"]));
        assert!(!equals_one_of(None, &["pair", "gpupair"]));
    }

    /// The base-0 unsigned parse with a default: an unset value gives the default,
    /// a set value gives the base-0 parse, an empty value gives 0 (`strtoul("")`),
    /// a leading zero is octal, a `0x` prefix is hex and a negative wraps in u64.
    /// Negative control: dropping the default arm makes the unset value 0, and
    /// reading an empty value as the default instead of 0 fails the empty arm.
    #[test]
    fn uint_parses_base_zero_with_the_default() {
        assert_eq!(uint(None, 200), 200);
        assert_eq!(uint(Some(b""), 200), 0);
        assert_eq!(uint(Some(b"5"), 200), 5);
        assert_eq!(uint(Some(b"010"), 200), 8);
        assert_eq!(uint(Some(b"0x10"), 200), 16);
        assert_eq!(uint(Some(b"-3"), 200), u64::MAX - 2);
        assert_eq!(uint(Some(b"12abc"), 200), 12);
    }

    /// The env-uint parse: an unset OR empty value gives the default, the C
    /// `env_uint` `if (!s || !*s) return dflt`, a set non-empty value gives the
    /// base-0 parse. Distinct from [`uint`] only on an empty value. Negative
    /// control: reading an empty value as 0 (the `uint` shape) fails the empty arm.
    #[test]
    fn env_uint_gives_the_default_for_unset_and_empty() {
        assert_eq!(env_uint(None, 1), 1);
        assert_eq!(env_uint(Some(b""), 1), 1);
        assert_eq!(env_uint(Some(b"5"), 1), 5);
        assert_eq!(env_uint(Some(b"0x10"), 1), 16);
        assert_ne!(env_uint(Some(b""), 1), uint(Some(b""), 1));
    }

    /// The CB retry max-attempts count: unset gives one retry (two attempts), a
    /// set value is a `strtol` base-0 clamped at zero for a negative, and the
    /// return is retries plus one, the C `lg1xx_cb_retry_max_attempts`. The C
    /// `(int)(retries + 1)` wraps the i64 sum and truncates it to i32, so a
    /// past-i32 value wraps like the C rather than saturating. Negative control:
    /// dropping the negative clamp makes `"-5"` give -4 instead of 1, dropping the
    /// plus-one makes the unset value 1 instead of 2, and saturating instead of
    /// wrapping truncates makes the `"4294967296"` and `"2147483647"` arms diverge.
    #[test]
    fn cb_retry_counts_attempts_like_the_c() {
        assert_eq!(cb_retry(None), 2);
        assert_eq!(cb_retry(Some(b"0")), 1);
        assert_eq!(cb_retry(Some(b"1")), 2);
        assert_eq!(cb_retry(Some(b"3")), 4);
        assert_eq!(cb_retry(Some(b"-5")), 1);
        assert_eq!(cb_retry(Some(b"0x2")), 3);
        assert_eq!(cb_retry(Some(b"3abc")), 4);
        // The C (int) cast truncates, so 2^32 + 1 reads 1 and 2^31 reads the
        // wrapped i32::MIN, not a saturated i32::MAX.
        assert_eq!(cb_retry(Some(b"4294967296")), 1);
        assert_eq!(cb_retry(Some(b"2147483647")), -2_147_483_648);
        assert_eq!(cb_retry(Some(b"9223372036854775807")), 0);
    }

    /// The render-buffer channel-order mode: unset or empty gives 1, the exact
    /// `"0"`, `"off"`, `"no"` or `"false"` (case-folded) give 0, the exact `"2"`
    /// gives 2, and any other value gives 1, the C `lg1xx_rb_swap_fix`. Negative
    /// control: a case-sensitive `"off"` compare makes `"OFF"` give 1 instead of
    /// 0, and treating any leading zero as 0 makes `"01"` give 0 instead of 1.
    #[test]
    fn rb_swap_fix_follows_the_c_mode() {
        assert_eq!(rb_swap_fix(None), 1);
        assert_eq!(rb_swap_fix(Some(b"")), 1);
        assert_eq!(rb_swap_fix(Some(b"0")), 0);
        assert_eq!(rb_swap_fix(Some(b"off")), 0);
        assert_eq!(rb_swap_fix(Some(b"OFF")), 0);
        assert_eq!(rb_swap_fix(Some(b"no")), 0);
        assert_eq!(rb_swap_fix(Some(b"false")), 0);
        assert_eq!(rb_swap_fix(Some(b"2")), 2);
        assert_eq!(rb_swap_fix(Some(b"1")), 1);
        assert_eq!(rb_swap_fix(Some(b"on")), 1);
        assert_eq!(rb_swap_fix(Some(b"01")), 1);
        assert_eq!(rb_swap_fix(Some(b"garbage")), 1);
    }

    /// The SRD power-of-two-pad mode: unset or empty gives 2, a leading `'0'`
    /// gives 0, a leading `'1'` gives 1, and any other value gives 2, the C
    /// `lg1xx_srd_pow2pad_mode`. Negative control: testing the whole value against
    /// `"0"` makes `"01"` give 2 instead of 0, and swapping the 0 and 1 arms fails
    /// the `"0"` and `"1"` asserts.
    #[test]
    fn srd_pow2pad_follows_the_c_mode() {
        assert_eq!(srd_pow2pad(None), 2);
        assert_eq!(srd_pow2pad(Some(b"")), 2);
        assert_eq!(srd_pow2pad(Some(b"0")), 0);
        assert_eq!(srd_pow2pad(Some(b"01")), 0);
        assert_eq!(srd_pow2pad(Some(b"1")), 1);
        assert_eq!(srd_pow2pad(Some(b"10")), 1);
        assert_eq!(srd_pow2pad(Some(b"derive")), 2);
        assert_eq!(srd_pow2pad(Some(b"2")), 2);
    }

    /// The tile-permutation-unify mode: `"readback"` gives 2, `"off"` gives 3,
    /// `"present"` gives 1, and unset, empty or any other value gives 1, the C
    /// `lg1xx_tile_unify`. The compares are case-sensitive. Negative control: a
    /// case-insensitive compare makes `"READBACK"` give 2 instead of 1, and
    /// defaulting to 3 instead of 1 fails the unset and garbage arms.
    #[test]
    fn tile_perm_unify_follows_the_c_mode() {
        assert_eq!(tile_perm_unify(None), 1);
        assert_eq!(tile_perm_unify(Some(b"")), 1);
        assert_eq!(tile_perm_unify(Some(b"readback")), 2);
        assert_eq!(tile_perm_unify(Some(b"off")), 3);
        assert_eq!(tile_perm_unify(Some(b"present")), 1);
        assert_eq!(tile_perm_unify(Some(b"READBACK")), 1);
        assert_eq!(tile_perm_unify(Some(b"garbage")), 1);
    }

    /// The CB metadata tiling value: unset, empty or the exact `"0"` give 0,
    /// `"1"`, `"on"`, `"true"`, `"tiled4"` or `"TILED4"` give 0x601002, and any
    /// other value is a base-0 `strtoull`, the C `lg1xx_cb_metadata_value`. The
    /// compares are case-sensitive. Negative control: a case-insensitive compare
    /// makes `"ON"` give 0x601002 instead of the `strtoull` 0, and defaulting
    /// empty to 0x601002 instead of 0 fails the empty arm.
    #[test]
    fn tb_metadata_follows_the_c_value() {
        assert_eq!(tb_metadata(None), 0);
        assert_eq!(tb_metadata(Some(b"")), 0);
        assert_eq!(tb_metadata(Some(b"0")), 0);
        assert_eq!(tb_metadata(Some(b"1")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"on")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"true")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"tiled4")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"TILED4")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"0x601002")), 0x60_1002);
        assert_eq!(tb_metadata(Some(b"ON")), 0);
        assert_eq!(tb_metadata(Some(b"garbage")), 0);
    }

    /// The FBO depth pin mode: unset, empty or the exact `"0"` give 0, `"none"`
    /// or `"off"` give 2, and any other value gives 1, the C `lg1xx_fbo_pin_zsbuf`.
    /// Negative control: treating any leading zero as 0 makes `"01"` give 0
    /// instead of 1, and a case-insensitive `"off"` compare makes `"OFF"` give 2
    /// instead of 1.
    #[test]
    fn fbo_pin_zsbuf_follows_the_c_mode() {
        assert_eq!(fbo_pin_zsbuf(None), 0);
        assert_eq!(fbo_pin_zsbuf(Some(b"")), 0);
        assert_eq!(fbo_pin_zsbuf(Some(b"0")), 0);
        assert_eq!(fbo_pin_zsbuf(Some(b"none")), 2);
        assert_eq!(fbo_pin_zsbuf(Some(b"off")), 2);
        assert_eq!(fbo_pin_zsbuf(Some(b"1")), 1);
        assert_eq!(fbo_pin_zsbuf(Some(b"01")), 1);
        assert_eq!(fbo_pin_zsbuf(Some(b"OFF")), 1);
        assert_eq!(fbo_pin_zsbuf(Some(b"garbage")), 1);
    }

    /// The V0 probe timing mode: unset, empty or `"both"` give 0 (match any `at`),
    /// `"draw"` gives 1, `"flush"` gives 2 and any other value gives 3 (match no
    /// `at`), the C `lg1xx_v0_probe_when` env parse. The consumer reproduces the
    /// C `at` comparison as `mode == 0 || mode == (at_flush ? 2 : 1)`. Negative
    /// control: defaulting `"both"` to 3 instead of 0 makes a flush probe miss it,
    /// and swapping the draw and flush arms fails the two asserts.
    #[test]
    fn v0_probe_when_encodes_the_c_mode() {
        assert_eq!(v0_probe_when(None), 0);
        assert_eq!(v0_probe_when(Some(b"")), 0);
        assert_eq!(v0_probe_when(Some(b"both")), 0);
        assert_eq!(v0_probe_when(Some(b"draw")), 1);
        assert_eq!(v0_probe_when(Some(b"flush")), 2);
        assert_eq!(v0_probe_when(Some(b"garbage")), 3);
    }

    /// The tiled read-back mode: the exact `"0"` gives 0, `"all"` gives 2, and
    /// unset, empty or any other value gives 1, the C `lg1xx_read_detile_mode`.
    /// Negative control: treating any leading zero as 0 makes `"01"` give 0
    /// instead of 1, and a case-insensitive `"all"` compare makes `"ALL"` give 2
    /// instead of 1.
    #[test]
    fn read_detile_follows_the_c_mode() {
        assert_eq!(read_detile(None), 1);
        assert_eq!(read_detile(Some(b"")), 1);
        assert_eq!(read_detile(Some(b"0")), 0);
        assert_eq!(read_detile(Some(b"all")), 2);
        assert_eq!(read_detile(Some(b"1")), 1);
        assert_eq!(read_detile(Some(b"01")), 1);
        assert_eq!(read_detile(Some(b"ALL")), 1);
        assert_eq!(read_detile(Some(b"garbage")), 1);
    }

    /// The oracle timeout millisecond parse: a base-10 `strtol` with a non-empty
    /// guard, a value in `(0, 600000]` and the 10000 fallback, the C
    /// `oracle_timeout_ms`. Negative control: reading it base-0 makes `"010"` give
    /// 8 instead of 10, dropping the range check makes `"600001"` give 600001
    /// instead of 10000, and defaulting to 0 makes the unset value 0.
    #[test]
    fn oracle_timeout_ms_follows_the_c() {
        assert_eq!(oracle_timeout_ms(None), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"")), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"5000")), 5000);
        assert_eq!(oracle_timeout_ms(Some(b"600000")), 600_000);
        assert_eq!(oracle_timeout_ms(Some(b"600001")), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"0")), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"-3")), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"010")), 10);
        assert_eq!(oracle_timeout_ms(Some(b"0x10")), 10_000);
        assert_eq!(oracle_timeout_ms(Some(b"abc")), 10_000);
    }

    /// The strict dword parse: a `strtoul` whose base is 16 only for a `0x` prefix
    /// and 10 otherwise, the whole string consumed and the value fitting u32, the
    /// carried default on any failure, the C `lg1xx_cb_read_parse_dw`. The base
    /// pick reads the raw first two bytes, so a leading space forces base 10 and
    /// rejects a `0x` as a trailing character. Negative control: reading it base-0
    /// makes `"010"` give 8 instead of 10, dropping the whole-string check makes
    /// `"5abc"` give 5 instead of the default, dropping the range check makes
    /// `"4294967296"` give itself, and picking the base after a whitespace skip
    /// makes `" 0x10"` give 16 instead of the default.
    #[test]
    fn strict_dword_follows_the_c_parse() {
        assert_eq!(strict_dword(None, 65536), 65536);
        assert_eq!(strict_dword(Some(b""), 65536), 65536);
        assert_eq!(strict_dword(Some(b"5"), 65536), 5);
        assert_eq!(strict_dword(Some(b"010"), 65536), 10);
        assert_eq!(strict_dword(Some(b"0x10"), 65536), 16);
        assert_eq!(strict_dword(Some(b"5 "), 65536), 65536);
        assert_eq!(strict_dword(Some(b"5abc"), 65536), 65536);
        assert_eq!(strict_dword(Some(b"4294967296"), 65536), 65536);
        assert_eq!(strict_dword(Some(b"0x"), 65536), 65536);
        // A leading space forces base 10, so the 0x is a trailing character.
        assert_eq!(strict_dword(Some(b" 0x10"), 65536), 65536);
        // A leading space before a plain decimal still parses.
        assert_eq!(strict_dword(Some(b" 5"), 65536), 5);
        // strtoul accepts an optional sign, a '-' negating the unsigned result.
        assert_eq!(strict_dword(Some(b"+5"), 65536), 5);
        assert_eq!(strict_dword(Some(b"-5"), 65536), 65536);
    }

    /// The guarded range read: a first-byte-not-zero guard skips the parse for an
    /// unset, empty or leading-zero value, a base-0 `strtol` reads the rest, and a
    /// value outside `[lo, hi]` gives the default, the C `LG1XX_MAX_RT_CAP`.
    /// Negative control: dropping the guard makes `"010"` give 8 instead of 1, and
    /// dropping the range check makes `"9"` give 9 instead of 1.
    #[test]
    fn uint_guarded_skips_leading_zero_and_clamps() {
        assert_eq!(uint_guarded(None, 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b""), 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b"0"), 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b"010"), 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b"5"), 1, 1, 8), 5);
        assert_eq!(uint_guarded(Some(b"8"), 1, 1, 8), 8);
        assert_eq!(uint_guarded(Some(b"9"), 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b"-5"), 1, 1, 8), 1);
        assert_eq!(uint_guarded(Some(b"0x10"), 1, 1, 8), 1);
    }

    /// The positive-guard read: a non-empty guard, a base-0 `strtol` and the value
    /// used only when positive, clamped to the max when set, the default otherwise,
    /// the C `LG1XX_DUMP_CB_N` and `LG1XX_DUMP_TEX_DWORDS`. Negative control:
    /// dropping the positive check makes `"0"` give 0 instead of the default,
    /// dropping the clamp makes `"100"` give 100 instead of 64, and an unsigned
    /// parse makes `"-5"` give a huge value instead of the default.
    #[test]
    fn positive_uint_keeps_the_default_for_non_positive() {
        assert_eq!(positive_uint(None, 4, Some(64)), 4);
        assert_eq!(positive_uint(Some(b""), 4, Some(64)), 4);
        assert_eq!(positive_uint(Some(b"0"), 4, Some(64)), 4);
        assert_eq!(positive_uint(Some(b"-5"), 4, Some(64)), 4);
        assert_eq!(positive_uint(Some(b"5"), 4, Some(64)), 5);
        assert_eq!(positive_uint(Some(b"100"), 4, Some(64)), 64);
        assert_eq!(positive_uint(Some(b"100"), 64, None), 100);
        assert_eq!(positive_uint(Some(b"0"), 64, None), 64);
    }

    /// The masked offset read: a non-empty guard, a base-0 `strtoul` masked to the
    /// low bits, the default for an unset or empty value, the C
    /// `LG1XX_V0_PROBE_OFF`. Negative control: dropping the mask makes `"256"` give
    /// 256 instead of 0.
    #[test]
    fn masked_uint_masks_to_the_low_bits() {
        assert_eq!(masked_uint(None, 0, 0xff), 0);
        assert_eq!(masked_uint(Some(b""), 0, 0xff), 0);
        assert_eq!(masked_uint(Some(b"1"), 0, 0xff), 1);
        assert_eq!(masked_uint(Some(b"256"), 0, 0xff), 0);
        assert_eq!(masked_uint(Some(b"0x100"), 0, 0xff), 0);
        assert_eq!(masked_uint(Some(b"0xff"), 0, 0xff), 0xff);
    }

    /// The C `v ? (int)strtol(v, NULL, 0) : sentinel` signed shape
    /// (`lg1xx_context.c:1685`): an unset value gives the carried sentinel, a set
    /// value gives the base-0 signed parse, an empty value gives 0 like the C
    /// `strtol("")`, a negative keeps its sign, and the `(int)` cast truncates a
    /// past-i32 value. Negative control: replacing the carried sentinel on the
    /// `None` arm with `0` fails the `None` assert, making the empty value give the
    /// sentinel fails the empty assert, and dropping the negative sign fails the
    /// `"-1"` assert.
    #[test]
    fn signed_strtol_keeps_the_sentinel_and_the_sign() {
        assert_eq!(signed_strtol(None, -1), -1);
        assert_eq!(signed_strtol(Some(b""), -1), 0);
        assert_eq!(signed_strtol(Some(b"2"), -1), 2);
        assert_eq!(signed_strtol(Some(b"0x10"), -1), 16);
        assert_eq!(signed_strtol(Some(b"-1"), -1), -1);
        assert_eq!(signed_strtol(Some(b"4294967297"), -1), 1);
    }

    /// The CB offscreen override: a leading `'0'` gives 0 and a leading `'1'` gives
    /// 1, and any other value gives the auto sentinel, the C
    /// `lg1xx_cbuf_is_offscreen`. Negative control: swapping the 0 and 1 arms fails
    /// the `"0"` and `"1"` asserts, and treating any leading zero as auto fails the
    /// `"01"` assert.
    #[test]
    fn cb_srd_offscreen_forces_and_auto() {
        assert_eq!(cb_srd_offscreen(None), CB_SRD_OFFSCREEN_AUTO);
        assert_eq!(cb_srd_offscreen(Some(b"")), CB_SRD_OFFSCREEN_AUTO);
        assert_eq!(cb_srd_offscreen(Some(b"0")), 0);
        assert_eq!(cb_srd_offscreen(Some(b"01")), 0);
        assert_eq!(cb_srd_offscreen(Some(b"1")), 1);
        assert_eq!(cb_srd_offscreen(Some(b"10")), 1);
        assert_eq!(cb_srd_offscreen(Some(b"2")), CB_SRD_OFFSCREEN_AUTO);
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

    /// The declarative table lists the winsys, compiler-nir and rule-family knobs
    /// with their C rules. It pins a representative row per family. A wrong rule
    /// on a pinned row fails its assert. Negative control: a wrong rule on any
    /// pinned row fails its assert.
    #[test]
    fn the_table_lists_the_winsys_compiler_and_family_knobs() {
        let find = |name: &str| KNOBS.iter().find(|k| k.name == name).map(|k| k.rule);
        // The winsys knobs, the C getenv sites at lg1xx_winsys.c.
        assert_eq!(find("LG1XX_VA_MGR_SHARED"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_VA_FREE"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_IMPORT_MAP_CHK"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_MAP_RETRY"), Some(KnobRule::RetryCount));
        assert_eq!(find("LG1XX_READ_WAIT_MS"), Some(KnobRule::WaitMs));
        // The compiler-nir knobs the 16b and 16c migrations read.
        assert_eq!(
            find("LG1XX_VS_SRD_SGPR"),
            Some(KnobRule::DefaultOnOffIfZero)
        );
        assert_eq!(
            find("LG1XX_UNIFORM_OFF_FIX"),
            Some(KnobRule::DefaultOnOffIfZero)
        );
        assert_eq!(
            find("LG1XX_VS_SRD_SGPR_ALLATTR"),
            Some(KnobRule::FirstByteZero)
        );
        assert_eq!(find("LG1XX_FS_WQM_PROLOGUE"), Some(KnobRule::FirstByteZero));
        assert_eq!(find("LG1XX_FS_FLAT_INTERP"), Some(KnobRule::FlatMode));
        assert_eq!(find("LG1XX_VTF"), Some(KnobRule::SetFirstByteNotZero));
        assert_eq!(
            find("LG1XX_MULTITEX_UNITS"),
            Some(KnobRule::SetFirstByteNotZero)
        );
        assert_eq!(find("LG1XX_ACO_BARRIER"), Some(KnobRule::TruthyWhole));
        assert_eq!(find("LG1XX_RA_UNDEF_TEMP"), Some(KnobRule::TruthyWhole));
        // One row per new rule family.
        assert_eq!(find("LG1XX_PITCH_UNIFY"), Some(KnobRule::NotFirstByteZero));
        assert_eq!(find("LG1XX_MTBUF"), Some(KnobRule::FirstByteOne));
        assert_eq!(find("LG1XX_TRACE"), Some(KnobRule::DebugBool(false)));
        assert_eq!(
            find("LG1XX_Z16_TEX_PROMOTE"),
            Some(KnobRule::DebugBool(true))
        );
        assert_eq!(find("LG1XX_ACO_CMP0"), Some(KnobRule::EqualsLiteral("reg")));
        assert_eq!(
            find("LG1XX_ACO_MASK"),
            Some(KnobRule::EqualsOneOf(&["pair", "gpupair"]))
        );
        assert_eq!(find("LG1XX_NO_ACO"), Some(KnobRule::Set));
        assert_eq!(find("LG1XX_CB_DISPLAY_LINEAR"), Some(KnobRule::SetNonEmpty));
        assert_eq!(find("LG1XX_CB_POLL_MS"), Some(KnobRule::Uint(200)));
        assert_eq!(find("LG1XX_CB_DEADLINE_MS"), Some(KnobRule::Uint(15000)));
        assert_eq!(find("LG1XX_RA_FALLBACK"), Some(KnobRule::EnvUint(1)));
        assert_eq!(find("LG1XX_CB_RETRY"), Some(KnobRule::CbRetry));
        assert_eq!(find("LG1XX_RB_SWAP_FIX"), Some(KnobRule::RbSwapFix));
        assert_eq!(find("LG1XX_SRD_POW2PAD"), Some(KnobRule::SrdPow2Pad));
        assert_eq!(find("LG1XX_TILE_PERM_UNIFY"), Some(KnobRule::TilePermUnify));
        assert_eq!(find("LG1XX_CB_METADATA"), Some(KnobRule::TbMetadata));
        assert_eq!(find("LG1XX_FBO_PIN_ZSBUF"), Some(KnobRule::FboPinZsBuf));
        assert_eq!(find("LG1XX_V0_PROBE_WHEN"), Some(KnobRule::V0ProbeWhen));
        assert_eq!(find("LG1XX_READ_DETILE"), Some(KnobRule::ReadDetile));
        assert_eq!(find("LG1XX_TILED_READ"), Some(KnobRule::ReadDetile));
        assert_eq!(find("LG1XX_ARENA_IMPORT"), Some(KnobRule::Path));
    }

    /// The declarative table lists the remaining rule families and the 16d matrix
    /// knobs with their C rules, the full matrix the C reads (`RUST_PORT.md` 6.5).
    /// It pins a representative row per family and the total count. A wrong rule
    /// on a pinned row fails its assert, a dropped or added row fails the count,
    /// and a renamed pinned name fails its assert. Negative control: a wrong rule
    /// on any pinned row fails its assert, and dropping or adding a row fails the
    /// count. This is a readable subset kept for a targeted failure message. The
    /// authoritative pin over every row is [`every_table_row_matches_its_expected_rule`].
    #[test]
    fn the_table_lists_the_matrix_knobs_and_the_count() {
        let find = |name: &str| KNOBS.iter().find(|k| k.name == name).map(|k| k.rule);
        // The remaining rule families and the 16d matrix rules.
        assert_eq!(find("LG1XX_CB_SETTLE"), Some(KnobRule::TruthyFirstChar));
        assert_eq!(find("LG1XX_FS_UBO_FIX"), Some(KnobRule::OffString));
        // The five non-empty path knobs carry SetNonEmpty. The bare-presence
        // path knobs (LG1XX_ARENA_IMPORT in the family test above) keep Path.
        assert_eq!(find("LG1XX_DUMP_CB"), Some(KnobRule::SetNonEmpty));
        assert_eq!(find("LG1XX_DUMP_TEX"), Some(KnobRule::SetNonEmpty));
        assert_eq!(find("LG1XX_FS_BIN"), Some(KnobRule::SetNonEmpty));
        assert_eq!(
            find("LG1XX_SHADER_ORACLE_HELPER"),
            Some(KnobRule::SetNonEmpty)
        );
        assert_eq!(find("LG1XX_VS_BIN"), Some(KnobRule::SetNonEmpty));
        // The closed-SRD knob carries its primary reader, the debug-bool feature
        // gate, not the truthy pitch gate the C also reads it through.
        assert_eq!(find("LG1XX_CLOSED_SRD"), Some(KnobRule::DebugBool(false)));
        assert_eq!(
            find("LG1XX_SHADER_ORACLE_TIMEOUT_MS"),
            Some(KnobRule::OracleTimeoutMs)
        );
        assert_eq!(find("LG1XX_CB_READ_N"), Some(KnobRule::StrictDword(65536)));
        assert_eq!(find("LG1XX_CB_READ_OFF"), Some(KnobRule::StrictDword(0)));
        assert_eq!(
            find("LG1XX_MAX_RT_CAP"),
            Some(KnobRule::UintGuarded {
                default: 1,
                lo: 1,
                hi: 8,
            })
        );
        assert_eq!(
            find("LG1XX_DUMP_CB_N"),
            Some(KnobRule::PositiveUint {
                default: 4,
                max: Some(64),
            })
        );
        assert_eq!(
            find("LG1XX_DUMP_TEX_DWORDS"),
            Some(KnobRule::PositiveUint {
                default: 64,
                max: None,
            })
        );
        assert_eq!(
            find("LG1XX_V0_PROBE_OFF"),
            Some(KnobRule::MaskedUint {
                default: 0,
                mask: 0xff,
            })
        );
        assert_eq!(
            find("LG1XX_TEST_SRD_ATTR"),
            Some(KnobRule::SignedStrtol { sentinel: -1 })
        );
        assert_eq!(
            find("LG1XX_CB_SRD_OFFSCREEN"),
            Some(KnobRule::CbSrdOffscreen)
        );
        assert_eq!(find("LG1XX_NOT_A_KNOB"), None);
        assert_eq!(KNOBS.len(), 194);
    }

    /// The production read gates on the table: an unlisted name reads None, a
    /// listed name reads Some with its rule's value, and `find` reaches a knob's
    /// rule through the table. The knobs crate writes no env, so the listed read
    /// sees the unset default, asserted here as the unset `cb_retry` `Count(2)`,
    /// exercising the find, rule and parse chain end to end. An ambient
    /// `LG1XX_CB_RETRY` export would change that value. The env-mutating read
    /// of a set knob is exercised through the winsys `env_knob_on`, which now reads
    /// through this function, so the env write stays in the std winsys crate where
    /// the edition 2024 `unsafe set_var` is allowed. Negative control: a find that
    /// returned Some for an unlisted name fails the first assert, and a row
    /// carrying a rule other than `CbRetry` fails the second on a non-Count value.
    #[test]
    fn the_production_read_reads_a_knob_through_the_table() {
        assert_eq!(read("LG1XX_NOT_A_KNOB"), None);
        assert_eq!(read("LG1XX_CB_RETRY"), Some(KnobValue::Count(2)));
        assert!(find("LG1XX_VA_FREE").is_some());
        assert!(find("LG1XX_VS_SRD_SGPR").is_some());
        assert!(find("LG1XX_NOT_A_KNOB").is_none());
    }

    /// The rule dispatch parses the encoded bytes into the variant its rule
    /// produces, the bool, count, ms, uint and flat variants. Negative control: a
    /// rule dispatched to the wrong variant fails its assert.
    #[test]
    fn the_rule_dispatch_parses_into_its_variant() {
        assert_eq!(
            KnobRule::TruthyWhole.parse(Some(b"1")),
            KnobValue::Bool(true)
        );
        assert_eq!(
            KnobRule::DefaultOnOffIfZero.parse(Some(b"0")),
            KnobValue::Bool(false)
        );
        assert_eq!(KnobRule::RetryCount.parse(None), KnobValue::Count(3));
        assert_eq!(KnobRule::WaitMs.parse(None), KnobValue::Ms(3000));
        assert_eq!(
            KnobRule::FlatMode.parse(None),
            KnobValue::Flat(FlatMode::Interp)
        );
        assert_eq!(
            KnobRule::SetFirstByteNotZero.parse(Some(b"")),
            KnobValue::Bool(true)
        );
        assert_eq!(KnobRule::Uint(200).parse(None), KnobValue::Uint(200));
        assert_eq!(KnobRule::EnvUint(1).parse(Some(b"")), KnobValue::Uint(1));
        assert_eq!(KnobRule::CbRetry.parse(None), KnobValue::Count(2));
        assert_eq!(
            KnobRule::SignedStrtol { sentinel: -1 }.parse(None),
            KnobValue::Count(-1)
        );
        assert_eq!(KnobRule::RbSwapFix.parse(None), KnobValue::Uint(1));
        assert_eq!(KnobRule::Path.parse(Some(b"/x/y")), KnobValue::Bool(true));
        assert_eq!(
            KnobRule::DebugBool(false).parse(Some(b"1")),
            KnobValue::Bool(true)
        );
        assert_eq!(
            KnobRule::EqualsLiteral("reg").parse(Some(b"reg")),
            KnobValue::Bool(true)
        );
    }

    /// The full snapshot of the KNOBS table, every row with its exact rule, the
    /// pin [`every_table_row_matches_its_expected_rule`] compares against. A copy
    /// of the current [`KNOBS`], the matrix verified at unit 16d and the signed
    /// attr row refined here, so the test locks the table against future drift on
    /// any row. The `rustfmt::skip` keeps one row per line.
    #[rustfmt::skip]
    const EXPECTED_KNOBS: &[Knob] = &[
        Knob { name: "LG1XX_ACO_BARRIER", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_ACO_CMP0", rule: KnobRule::EqualsLiteral("reg") },
        Knob { name: "LG1XX_ACO_MASK", rule: KnobRule::EqualsOneOf(&["pair", "gpupair"]) },
        Knob { name: "LG1XX_ACO_TEXBIAS", rule: KnobRule::EqualsLiteral("degrade") },
        Knob { name: "LG1XX_ARENA_IMPORT", rule: KnobRule::Path },
        Knob { name: "LG1XX_ATTR_TABLE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_ATTR_TABLE_RETIRED", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_BO_DUMP", rule: KnobRule::Path },
        Knob { name: "LG1XX_CAP_TEXTURE_SWIZZLE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_CB_CLEAR_OFFSCREEN", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_CB_DEADLINE_MS", rule: KnobRule::Uint(15000) },
        Knob { name: "LG1XX_CB_DISPLAY_LINEAR", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_CB_GEOM_DERIVE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_GEOM_HW49", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_METADATA", rule: KnobRule::TbMetadata },
        Knob { name: "LG1XX_CB_OFFSCREEN_SURF", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_CB_POLL_MS", rule: KnobRule::Uint(200) },
        Knob { name: "LG1XX_CB_PRESET", rule: KnobRule::Set },
        Knob { name: "LG1XX_CB_READ", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_READ_N", rule: KnobRule::StrictDword(65536) },
        Knob { name: "LG1XX_CB_READ_OFF", rule: KnobRule::StrictDword(0) },
        Knob { name: "LG1XX_CB_RETRY", rule: KnobRule::CbRetry },
        Knob { name: "LG1XX_CB_SENTINEL", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_SETTLE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_SETTLE_POLL_MS", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_CB_SRD_FORMAT", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CB_SRD_OFFSCREEN", rule: KnobRule::CbSrdOffscreen },
        Knob { name: "LG1XX_CB_VA_FIXED", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_CLEAR_DBCTRL", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CLEAR_READBACK", rule: KnobRule::Set },
        Knob { name: "LG1XX_CLEAR_RT_SLOTS", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_CLEAR_TEXTURE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_CLOSED_SRD", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_DECL_TRACE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_DEPTH_CLEAR_TILED", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_DEPTH_NO_Z32", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_DEPTH_RB_32BIT", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_DRAW1_TEX", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW1_TEX_MUBUF", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW2_DUAL", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW2_EVENT1_FLUSH", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW2_FS_H14", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW2_SLOT20", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_DRAW2_TEX", rule: KnobRule::Set },
        Knob { name: "LG1XX_DRAW2_VS_FIXED", rule: KnobRule::Set },
        Knob { name: "LG1XX_DUMP_CB", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_DUMP_CB_N", rule: KnobRule::PositiveUint { default: 4, max: Some(64) } },
        Knob { name: "LG1XX_DUMP_CFG", rule: KnobRule::Set },
        Knob { name: "LG1XX_DUMP_IR", rule: KnobRule::Set },
        Knob { name: "LG1XX_DUMP_NIR", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_DUMP_SHADER", rule: KnobRule::Set },
        Knob { name: "LG1XX_DUMP_SRD", rule: KnobRule::Set },
        Knob { name: "LG1XX_DUMP_TEX", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_DUMP_TEX_DWORDS", rule: KnobRule::PositiveUint { default: 64, max: None } },
        Knob { name: "LG1XX_DUMP_VBO", rule: KnobRule::Set },
        Knob { name: "LG1XX_ENC_DIAG", rule: KnobRule::Set },
        Knob { name: "LG1XX_ESSL300", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_EXPORT_METADATA", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_EXPORT_MODIFIER", rule: KnobRule::EqualsOneOf(&["1", "3"]) },
        Knob { name: "LG1XX_EXPORT_TILING", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_EXP_DONE_LAST_MRT", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_EXTERNAL_IB", rule: KnobRule::Path },
        Knob { name: "LG1XX_FBO_CLEAR_OFFSCREEN", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_FBO_PIN_ZSBUF", rule: KnobRule::FboPinZsBuf },
        Knob { name: "LG1XX_FLUSH_WAIT", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS2_IMPORT", rule: KnobRule::Path },
        Knob { name: "LG1XX_FS_BIN", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_FS_FLAT_INTERP", rule: KnobRule::FlatMode },
        Knob { name: "LG1XX_FS_HEAD_FROM_CARRIERS", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS_HEAD_LEGACY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS_HEAD_ORACLE_MAX", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS_HEAD_RAISE_ONLY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS_MIMG_EXEC", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_FS_UBO_FIX", rule: KnobRule::OffString },
        Knob { name: "LG1XX_FS_USERDATA", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_FS_WQM_PROLOGUE", rule: KnobRule::FirstByteZero },
        Knob { name: "LG1XX_GEM_METADATA", rule: KnobRule::Set },
        Knob { name: "LG1XX_IB_DUMP_FILE", rule: KnobRule::Path },
        Knob { name: "LG1XX_IMG_DST_SEL_DEPTH", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_IMPORT_LAYOUT", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_IMPORT_MAP_CHK", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_IMPORT_TILING", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_INDEXED_REJECT", rule: KnobRule::SetFirstByteNotZero },
        Knob { name: "LG1XX_MAP_RETRY", rule: KnobRule::RetryCount },
        Knob { name: "LG1XX_MAX_RT_CAP", rule: KnobRule::UintGuarded { default: 1, lo: 1, hi: 8 } },
        Knob { name: "LG1XX_MTBUF", rule: KnobRule::FirstByteOne },
        Knob { name: "LG1XX_MULTIDRAW", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_MULTITEX", rule: KnobRule::FirstByteZero },
        Knob { name: "LG1XX_MULTITEX_UNITS", rule: KnobRule::SetFirstByteNotZero },
        Knob { name: "LG1XX_NO_ACO", rule: KnobRule::Set },
        Knob { name: "LG1XX_NO_ARENA_WRITES", rule: KnobRule::Set },
        Knob { name: "LG1XX_NO_RESERVE_VMID", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_NO_SUBMIT", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_PACK_WH_LEGACY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_PAD_256", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_PITCH_MIN64", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_PITCH_UNIFY", rule: KnobRule::NotFirstByteZero },
        Knob { name: "LG1XX_PRESENT_DETILE", rule: KnobRule::OffString },
        Knob { name: "LG1XX_PRESENT_DETILE_BIND", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_PRESENT_DETILE_ONCE", rule: KnobRule::OffString },
        Knob { name: "LG1XX_PRESENT_LINEAR_CB", rule: KnobRule::Set },
        Knob { name: "LG1XX_PS_ADDR_FROM_COMPILER", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_RA_FALLBACK", rule: KnobRule::EnvUint(1) },
        Knob { name: "LG1XX_RA_TRACE", rule: KnobRule::EnvUint(0) },
        Knob { name: "LG1XX_RA_UNDEF_TEMP", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_RA_WIDE_ALIAS_FIX", rule: KnobRule::OffString },
        Knob { name: "LG1XX_RB_SWAP_FIX", rule: KnobRule::RbSwapFix },
        Knob { name: "LG1XX_READ_DETILE", rule: KnobRule::ReadDetile },
        Knob { name: "LG1XX_READ_WAIT_MS", rule: KnobRule::WaitMs },
        Knob { name: "LG1XX_REPLICA", rule: KnobRule::Set },
        Knob { name: "LG1XX_REPLICA_DIR", rule: KnobRule::Path },
        Knob { name: "LG1XX_RT_BLEND_NONINDEP", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_RT_BLEND_SLOTS", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_RT_CB_SRD_SLOTS", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_RT_METADATA_DISPLAY", rule: KnobRule::Set },
        Knob { name: "LG1XX_RT_NUM_BITS", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_S23_CONST", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SAMP_FILTER", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_SCISSOR_CLEAR", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SHADER_ORACLE", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_SHADER_ORACLE_HELPER", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_SHADER_ORACLE_STRICT", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_SHADER_ORACLE_TIMEOUT_MS", rule: KnobRule::OracleTimeoutMs },
        Knob { name: "LG1XX_SHADER_ORACLE_VERBOSE", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_SIZE_DERIVE", rule: KnobRule::NotFirstByteZero },
        Knob { name: "LG1XX_SLOT21_22_LEGACY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SLOT32_LEGACY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SLOT86_RESET", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SLOT96_FROM_ATTRS", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SLOT_PARITY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SPI_INPUT_MAP", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SRD_BASE_LEVEL", rule: KnobRule::FirstByteOne },
        Knob { name: "LG1XX_SRD_BASE_MASK", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SRD_PITCH_ALIGN", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_SRD_PITCH_POW2", rule: KnobRule::FirstByteOne },
        Knob { name: "LG1XX_SRD_POW2PAD", rule: KnobRule::SrdPow2Pad },
        Knob { name: "LG1XX_STRIDE_KERNEL_ALIGN", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_STRIDE_TRUTH", rule: KnobRule::Set },
        Knob { name: "LG1XX_TEST_CLEAR_IA_BIT22", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TEST_D4_SINGLE_FETCH", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TEST_IA_S45_ARENA", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TEST_S10", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEST_SLOT68_BIT11", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TEST_SLOT96_VAL", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEST_SRD_ATTR", rule: KnobRule::SignedStrtol { sentinel: -1 } },
        Knob { name: "LG1XX_TEST_SRD_FMT", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEST_SRD_NUMREC", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEST_SRD_OFF", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEST_SRD_STRIDE", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEX_FORCE_FIRST_LEVEL", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_TEX_LEVEL_STRIDE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_TEX_PITCH_LEVEL", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_TEX_VA_SMALL", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_TILED_READ", rule: KnobRule::ReadDetile },
        Knob { name: "LG1XX_TILE_MACRO_SWAP", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TILE_PERM_UNIFY", rule: KnobRule::TilePermUnify },
        Knob { name: "LG1XX_TILE_XY_SWAP", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_TRACE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_TRANSFER_MAP", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_UNIFORM_OFF_FIX", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_V0_PROBE", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_V0_PROBE_MODE", rule: KnobRule::EqualsLiteral("mask") },
        Knob { name: "LG1XX_V0_PROBE_OFF", rule: KnobRule::MaskedUint { default: 0, mask: 0xff } },
        Knob { name: "LG1XX_V0_PROBE_WHEN", rule: KnobRule::V0ProbeWhen },
        Knob { name: "LG1XX_VA_FREE", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_VA_MGR_SHARED", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_VA_UNMAP_TRACE", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_VBO_ATTR_SLOTS", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_VBO_FALLBACK_BARRIER", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_VBO_OFFSET_FIX", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_VBO_TRACE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_VBO_VA_REQUIRED", rule: KnobRule::SetFirstByteNotZero },
        Knob { name: "LG1XX_VBO_VA_SMALL", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_VIEWPORT_DERIVE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_VS2_IMPORT", rule: KnobRule::Path },
        Knob { name: "LG1XX_VS_BIN", rule: KnobRule::SetNonEmpty },
        Knob { name: "LG1XX_VS_PSIZ_DROP", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_VS_SRD_ALLATTR_SGPR_ONLY", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_VS_SRD_SGPR", rule: KnobRule::DefaultOnOffIfZero },
        Knob { name: "LG1XX_VS_SRD_SGPR_ALLATTR", rule: KnobRule::FirstByteZero },
        Knob { name: "LG1XX_VS_SRD_SGPR_N4", rule: KnobRule::TruthyWhole },
        Knob { name: "LG1XX_VTF", rule: KnobRule::SetFirstByteNotZero },
        Knob { name: "LG1XX_VTF_TRACE", rule: KnobRule::DebugBool(false) },
        Knob { name: "LG1XX_WAIT_FENCE_SEQ", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_WAIT_TRACE", rule: KnobRule::TruthyFirstChar },
        Knob { name: "LG1XX_WARMUP", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_WITH_DUAL", rule: KnobRule::Set },
        Knob { name: "LG1XX_WITH_WARMUP", rule: KnobRule::Set },
        Knob { name: "LG1XX_WITH_X11", rule: KnobRule::Set },
        Knob { name: "LG1XX_WITH_XDMA", rule: KnobRule::Set },
        Knob { name: "LG1XX_XDMA_DELAY_US", rule: KnobRule::Uint(0) },
        Knob { name: "LG1XX_Z16_TEX_PROMOTE", rule: KnobRule::DebugBool(true) },
        Knob { name: "LG1XX_ZBUF_Z16_FORCE_D24", rule: KnobRule::DebugBool(false) },
    ];

    /// The full table pin: every row carries its exact rule, the durable fix the
    /// unit 16d matrix watch item names, so a wrong rule on any row fails here
    /// instead of passing every gate while diverging from the C. The snapshot is
    /// a copy of the current table, the matrix verified at unit 16d and the
    /// signed attr row refined here, so the test locks the table against future
    /// drift: an edit to any row that does not update the snapshot fails.
    /// Negative control: changing one row's rule in [`KNOBS`], for example
    /// `LG1XX_ACO_BARRIER` from [`KnobRule::TruthyWhole`] to
    /// [`KnobRule::TruthyFirstChar`], fails this assert.
    #[test]
    fn every_table_row_matches_its_expected_rule() {
        assert_eq!(KNOBS, EXPECTED_KNOBS);
    }
}
