# LG110 env knobs

> Generated from the `lg1xx-knobs` declarative table by
> `cargo xtask gen-knobs`. Do not edit by hand.

The 194-knob matrix the LG110 driver reads. One source of truth: the Rust
`lg1xx-knobs` crate carries the declarative `KNOBS` table, and this
file and the generated C header are projections of it (`RUST_PORT.md`
6.5).

## Rule families

Each knob's value parses under one distinct C helper. The family is the
rule the table carries. The parameter (the default, the literal, the
mask) stays in the Rust table.

### TruthyWhole

14 knobs. Semantics: on when set, non-empty and not exactly `"0"`.

### EqualsLiteral

3 knobs. Semantics: on when the value equals the literal exactly.

### EqualsOneOf

2 knobs. Semantics: on when the value equals one of the literals.

### Path

7 knobs. Semantics: on when the path is set, the path string read by the consumer.

### TruthyFirstChar

50 knobs. Semantics: on when set, non-empty and the first byte is not `'0'`.

### DebugBool

23 knobs. Semantics: the Mesa debug bool, the carried default for NULL and unparseable.

### DefaultOnOffIfZero

7 knobs. Semantics: on unless the value is exactly `"0"`.

### Uint

14 knobs. Semantics: an unsigned value, base-0 parse, the default kept when unset.

### SetNonEmpty

9 knobs. Semantics: on when set and non-empty.

### TbMetadata

1 knob. Semantics: the metadata value.

### Set

26 knobs. Semantics: on when the value is set, bare presence.

### StrictDword

2 knobs. Semantics: a u32 dword, base 16 only for a `0x` prefix, whole string.

### CbRetry

1 knob. Semantics: a retry attempt count, unset one retry, the return retries plus one.

### CbSrdOffscreen

1 knob. Semantics: a tri-state, leading `'0'` zero, `'1'` one, else auto.

### PositiveUint

2 knobs. Semantics: a positive unsigned value clamped to the carried max.

### FboPinZsBuf

1 knob. Semantics: the pin-ZS-buffer mode.

### FlatMode

1 knob. Semantics: the flat-varying dispatch enum.

### OffString

4 knobs. Semantics: off for `"0"`, `"off"`, `"no"`, `"false"`, the caller negates it for on.

### FirstByteZero

3 knobs. Semantics: true when the first byte is `'0'`, a bit the caller reads.

### SetFirstByteNotZero

4 knobs. Semantics: on when set with the first byte not `'0'`, empty on.

### RetryCount

1 knob. Semantics: a retry count, base-10 `atoi` parse with the default and the clamp.

### UintGuarded

1 knob. Semantics: an unsigned value guarded to `[lo, hi]`, the default outside.

### FirstByteOne

3 knobs. Semantics: true when the first byte is `'1'`, a bit the caller reads.

### NotFirstByteZero

2 knobs. Semantics: on unless the first byte is `'0'`.

### EnvUint

2 knobs. Semantics: an unsigned value, the default for unset and empty.

### RbSwapFix

1 knob. Semantics: the channel-order fix mode, 0, 1 or 2.

### ReadDetile

2 knobs. Semantics: the read-detile mode, the two alias names each carry it.

### WaitMs

1 knob. Semantics: milliseconds, base-0 parse with the default.

### OracleTimeoutMs

1 knob. Semantics: milliseconds, base-10 parse in `(0, 600000]` with the default.

### SrdPow2Pad

1 knob. Semantics: the pow2-pad mode, 0, 1 or 2.

### SignedStrtol

1 knob. Semantics: a signed base-0 parse with the sentinel for unset.

### TilePermUnify

1 knob. Semantics: the tile permutation unify mode.

### MaskedUint

1 knob. Semantics: an unsigned value masked to the carried mask.

### V0ProbeWhen

1 knob. Semantics: the probe-when mode.

## Multi-shape knobs

Knobs the C reads two ways, the table carrying the primary reader and
the secondary not encoded.

### LG1XX_CLOSED_SRD

the C reads it two ways, the debug-bool feature gate (`lg1xx_context.c:2456`) and a truthy pitch gate (`lg1xx_screen.c:736`), which diverge on the off words. The table carries the primary reader `DebugBool(false)`, the pitch gate the secondary not encoded.

## Full table

| Knob | Rule |
|---|---|
| `LG1XX_ACO_BARRIER` | `TruthyWhole` |
| `LG1XX_ACO_CMP0` | `EqualsLiteral` |
| `LG1XX_ACO_MASK` | `EqualsOneOf` |
| `LG1XX_ACO_TEXBIAS` | `EqualsLiteral` |
| `LG1XX_ARENA_IMPORT` | `Path` |
| `LG1XX_ATTR_TABLE` | `TruthyFirstChar` |
| `LG1XX_ATTR_TABLE_RETIRED` | `TruthyFirstChar` |
| `LG1XX_BO_DUMP` | `Path` |
| `LG1XX_CAP_TEXTURE_SWIZZLE` | `DebugBool` |
| `LG1XX_CB_CLEAR_OFFSCREEN` | `DefaultOnOffIfZero` |
| `LG1XX_CB_DEADLINE_MS` | `Uint` |
| `LG1XX_CB_DISPLAY_LINEAR` | `SetNonEmpty` |
| `LG1XX_CB_GEOM_DERIVE` | `TruthyFirstChar` |
| `LG1XX_CB_GEOM_HW49` | `TruthyFirstChar` |
| `LG1XX_CB_METADATA` | `TbMetadata` |
| `LG1XX_CB_OFFSCREEN_SURF` | `DefaultOnOffIfZero` |
| `LG1XX_CB_POLL_MS` | `Uint` |
| `LG1XX_CB_PRESET` | `Set` |
| `LG1XX_CB_READ` | `TruthyFirstChar` |
| `LG1XX_CB_READ_N` | `StrictDword` |
| `LG1XX_CB_READ_OFF` | `StrictDword` |
| `LG1XX_CB_RETRY` | `CbRetry` |
| `LG1XX_CB_SENTINEL` | `TruthyFirstChar` |
| `LG1XX_CB_SETTLE` | `TruthyFirstChar` |
| `LG1XX_CB_SETTLE_POLL_MS` | `Uint` |
| `LG1XX_CB_SRD_FORMAT` | `TruthyFirstChar` |
| `LG1XX_CB_SRD_OFFSCREEN` | `CbSrdOffscreen` |
| `LG1XX_CB_VA_FIXED` | `Uint` |
| `LG1XX_CLEAR_DBCTRL` | `TruthyFirstChar` |
| `LG1XX_CLEAR_READBACK` | `Set` |
| `LG1XX_CLEAR_RT_SLOTS` | `DebugBool` |
| `LG1XX_CLEAR_TEXTURE` | `TruthyFirstChar` |
| `LG1XX_CLOSED_SRD` | `DebugBool` |
| `LG1XX_DECL_TRACE` | `DebugBool` |
| `LG1XX_DEPTH_CLEAR_TILED` | `TruthyFirstChar` |
| `LG1XX_DEPTH_NO_Z32` | `DebugBool` |
| `LG1XX_DEPTH_RB_32BIT` | `DefaultOnOffIfZero` |
| `LG1XX_DRAW1_TEX` | `Set` |
| `LG1XX_DRAW1_TEX_MUBUF` | `Set` |
| `LG1XX_DRAW2_DUAL` | `Set` |
| `LG1XX_DRAW2_EVENT1_FLUSH` | `Set` |
| `LG1XX_DRAW2_FS_H14` | `Set` |
| `LG1XX_DRAW2_SLOT20` | `Uint` |
| `LG1XX_DRAW2_TEX` | `Set` |
| `LG1XX_DRAW2_VS_FIXED` | `Set` |
| `LG1XX_DUMP_CB` | `SetNonEmpty` |
| `LG1XX_DUMP_CB_N` | `PositiveUint` |
| `LG1XX_DUMP_CFG` | `Set` |
| `LG1XX_DUMP_IR` | `Set` |
| `LG1XX_DUMP_NIR` | `SetNonEmpty` |
| `LG1XX_DUMP_SHADER` | `Set` |
| `LG1XX_DUMP_SRD` | `Set` |
| `LG1XX_DUMP_TEX` | `SetNonEmpty` |
| `LG1XX_DUMP_TEX_DWORDS` | `PositiveUint` |
| `LG1XX_DUMP_VBO` | `Set` |
| `LG1XX_ENC_DIAG` | `Set` |
| `LG1XX_ESSL300` | `TruthyFirstChar` |
| `LG1XX_EXPORT_METADATA` | `SetNonEmpty` |
| `LG1XX_EXPORT_MODIFIER` | `EqualsOneOf` |
| `LG1XX_EXPORT_TILING` | `SetNonEmpty` |
| `LG1XX_EXP_DONE_LAST_MRT` | `TruthyWhole` |
| `LG1XX_EXTERNAL_IB` | `Path` |
| `LG1XX_FBO_CLEAR_OFFSCREEN` | `DefaultOnOffIfZero` |
| `LG1XX_FBO_PIN_ZSBUF` | `FboPinZsBuf` |
| `LG1XX_FLUSH_WAIT` | `TruthyFirstChar` |
| `LG1XX_FS2_IMPORT` | `Path` |
| `LG1XX_FS_BIN` | `SetNonEmpty` |
| `LG1XX_FS_FLAT_INTERP` | `FlatMode` |
| `LG1XX_FS_HEAD_FROM_CARRIERS` | `TruthyFirstChar` |
| `LG1XX_FS_HEAD_LEGACY` | `TruthyFirstChar` |
| `LG1XX_FS_HEAD_ORACLE_MAX` | `TruthyFirstChar` |
| `LG1XX_FS_HEAD_RAISE_ONLY` | `TruthyFirstChar` |
| `LG1XX_FS_MIMG_EXEC` | `TruthyWhole` |
| `LG1XX_FS_UBO_FIX` | `OffString` |
| `LG1XX_FS_USERDATA` | `TruthyFirstChar` |
| `LG1XX_FS_WQM_PROLOGUE` | `FirstByteZero` |
| `LG1XX_GEM_METADATA` | `Set` |
| `LG1XX_IB_DUMP_FILE` | `Path` |
| `LG1XX_IMG_DST_SEL_DEPTH` | `DebugBool` |
| `LG1XX_IMPORT_LAYOUT` | `TruthyFirstChar` |
| `LG1XX_IMPORT_MAP_CHK` | `TruthyWhole` |
| `LG1XX_IMPORT_TILING` | `TruthyFirstChar` |
| `LG1XX_INDEXED_REJECT` | `SetFirstByteNotZero` |
| `LG1XX_MAP_RETRY` | `RetryCount` |
| `LG1XX_MAX_RT_CAP` | `UintGuarded` |
| `LG1XX_MTBUF` | `FirstByteOne` |
| `LG1XX_MULTIDRAW` | `TruthyFirstChar` |
| `LG1XX_MULTITEX` | `FirstByteZero` |
| `LG1XX_MULTITEX_UNITS` | `SetFirstByteNotZero` |
| `LG1XX_NO_ACO` | `Set` |
| `LG1XX_NO_ARENA_WRITES` | `Set` |
| `LG1XX_NO_RESERVE_VMID` | `DebugBool` |
| `LG1XX_NO_SUBMIT` | `DebugBool` |
| `LG1XX_PACK_WH_LEGACY` | `TruthyFirstChar` |
| `LG1XX_PAD_256` | `TruthyFirstChar` |
| `LG1XX_PITCH_MIN64` | `TruthyFirstChar` |
| `LG1XX_PITCH_UNIFY` | `NotFirstByteZero` |
| `LG1XX_PRESENT_DETILE` | `OffString` |
| `LG1XX_PRESENT_DETILE_BIND` | `TruthyFirstChar` |
| `LG1XX_PRESENT_DETILE_ONCE` | `OffString` |
| `LG1XX_PRESENT_LINEAR_CB` | `Set` |
| `LG1XX_PS_ADDR_FROM_COMPILER` | `TruthyFirstChar` |
| `LG1XX_RA_FALLBACK` | `EnvUint` |
| `LG1XX_RA_TRACE` | `EnvUint` |
| `LG1XX_RA_UNDEF_TEMP` | `TruthyWhole` |
| `LG1XX_RA_WIDE_ALIAS_FIX` | `OffString` |
| `LG1XX_RB_SWAP_FIX` | `RbSwapFix` |
| `LG1XX_READ_DETILE` | `ReadDetile` |
| `LG1XX_READ_WAIT_MS` | `WaitMs` |
| `LG1XX_REPLICA` | `Set` |
| `LG1XX_REPLICA_DIR` | `Path` |
| `LG1XX_RT_BLEND_NONINDEP` | `DebugBool` |
| `LG1XX_RT_BLEND_SLOTS` | `TruthyFirstChar` |
| `LG1XX_RT_CB_SRD_SLOTS` | `TruthyFirstChar` |
| `LG1XX_RT_METADATA_DISPLAY` | `Set` |
| `LG1XX_RT_NUM_BITS` | `DebugBool` |
| `LG1XX_S23_CONST` | `TruthyFirstChar` |
| `LG1XX_SAMP_FILTER` | `DebugBool` |
| `LG1XX_SCISSOR_CLEAR` | `TruthyFirstChar` |
| `LG1XX_SHADER_ORACLE` | `TruthyWhole` |
| `LG1XX_SHADER_ORACLE_HELPER` | `SetNonEmpty` |
| `LG1XX_SHADER_ORACLE_STRICT` | `TruthyWhole` |
| `LG1XX_SHADER_ORACLE_TIMEOUT_MS` | `OracleTimeoutMs` |
| `LG1XX_SHADER_ORACLE_VERBOSE` | `TruthyWhole` |
| `LG1XX_SIZE_DERIVE` | `NotFirstByteZero` |
| `LG1XX_SLOT21_22_LEGACY` | `TruthyFirstChar` |
| `LG1XX_SLOT32_LEGACY` | `TruthyFirstChar` |
| `LG1XX_SLOT86_RESET` | `TruthyFirstChar` |
| `LG1XX_SLOT96_FROM_ATTRS` | `TruthyFirstChar` |
| `LG1XX_SLOT_PARITY` | `TruthyFirstChar` |
| `LG1XX_SPI_INPUT_MAP` | `TruthyFirstChar` |
| `LG1XX_SRD_BASE_LEVEL` | `FirstByteOne` |
| `LG1XX_SRD_BASE_MASK` | `TruthyFirstChar` |
| `LG1XX_SRD_PITCH_ALIGN` | `TruthyFirstChar` |
| `LG1XX_SRD_PITCH_POW2` | `FirstByteOne` |
| `LG1XX_SRD_POW2PAD` | `SrdPow2Pad` |
| `LG1XX_STRIDE_KERNEL_ALIGN` | `DebugBool` |
| `LG1XX_STRIDE_TRUTH` | `Set` |
| `LG1XX_TEST_CLEAR_IA_BIT22` | `TruthyFirstChar` |
| `LG1XX_TEST_D4_SINGLE_FETCH` | `TruthyFirstChar` |
| `LG1XX_TEST_IA_S45_ARENA` | `TruthyFirstChar` |
| `LG1XX_TEST_S10` | `Uint` |
| `LG1XX_TEST_SLOT68_BIT11` | `TruthyFirstChar` |
| `LG1XX_TEST_SLOT96_VAL` | `Uint` |
| `LG1XX_TEST_SRD_ATTR` | `SignedStrtol` |
| `LG1XX_TEST_SRD_FMT` | `Uint` |
| `LG1XX_TEST_SRD_NUMREC` | `Uint` |
| `LG1XX_TEST_SRD_OFF` | `Uint` |
| `LG1XX_TEST_SRD_STRIDE` | `Uint` |
| `LG1XX_TEX_FORCE_FIRST_LEVEL` | `Uint` |
| `LG1XX_TEX_LEVEL_STRIDE` | `DebugBool` |
| `LG1XX_TEX_PITCH_LEVEL` | `DebugBool` |
| `LG1XX_TEX_VA_SMALL` | `DebugBool` |
| `LG1XX_TILED_READ` | `ReadDetile` |
| `LG1XX_TILE_MACRO_SWAP` | `TruthyFirstChar` |
| `LG1XX_TILE_PERM_UNIFY` | `TilePermUnify` |
| `LG1XX_TILE_XY_SWAP` | `TruthyFirstChar` |
| `LG1XX_TRACE` | `DebugBool` |
| `LG1XX_TRANSFER_MAP` | `DefaultOnOffIfZero` |
| `LG1XX_UNIFORM_OFF_FIX` | `DefaultOnOffIfZero` |
| `LG1XX_V0_PROBE` | `TruthyWhole` |
| `LG1XX_V0_PROBE_MODE` | `EqualsLiteral` |
| `LG1XX_V0_PROBE_OFF` | `MaskedUint` |
| `LG1XX_V0_PROBE_WHEN` | `V0ProbeWhen` |
| `LG1XX_VA_FREE` | `TruthyWhole` |
| `LG1XX_VA_MGR_SHARED` | `TruthyWhole` |
| `LG1XX_VA_UNMAP_TRACE` | `TruthyWhole` |
| `LG1XX_VBO_ATTR_SLOTS` | `DebugBool` |
| `LG1XX_VBO_FALLBACK_BARRIER` | `TruthyFirstChar` |
| `LG1XX_VBO_OFFSET_FIX` | `DebugBool` |
| `LG1XX_VBO_TRACE` | `DebugBool` |
| `LG1XX_VBO_VA_REQUIRED` | `SetFirstByteNotZero` |
| `LG1XX_VBO_VA_SMALL` | `DebugBool` |
| `LG1XX_VIEWPORT_DERIVE` | `TruthyFirstChar` |
| `LG1XX_VS2_IMPORT` | `Path` |
| `LG1XX_VS_BIN` | `SetNonEmpty` |
| `LG1XX_VS_PSIZ_DROP` | `TruthyWhole` |
| `LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY` | `TruthyFirstChar` |
| `LG1XX_VS_SRD_ALLATTR_SGPR_ONLY` | `TruthyFirstChar` |
| `LG1XX_VS_SRD_SGPR` | `DefaultOnOffIfZero` |
| `LG1XX_VS_SRD_SGPR_ALLATTR` | `FirstByteZero` |
| `LG1XX_VS_SRD_SGPR_N4` | `TruthyWhole` |
| `LG1XX_VTF` | `SetFirstByteNotZero` |
| `LG1XX_VTF_TRACE` | `DebugBool` |
| `LG1XX_WAIT_FENCE_SEQ` | `TruthyFirstChar` |
| `LG1XX_WAIT_TRACE` | `TruthyFirstChar` |
| `LG1XX_WARMUP` | `Uint` |
| `LG1XX_WITH_DUAL` | `Set` |
| `LG1XX_WITH_WARMUP` | `Set` |
| `LG1XX_WITH_X11` | `Set` |
| `LG1XX_WITH_XDMA` | `Set` |
| `LG1XX_XDMA_DELAY_US` | `Uint` |
| `LG1XX_Z16_TEX_PROMOTE` | `DebugBool` |
| `LG1XX_ZBUF_Z16_FORCE_D24` | `DebugBool` |
