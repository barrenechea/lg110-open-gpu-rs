use std::borrow::Cow;
use std::env;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

use crate::{HOST_CC, HOST_NM, Paths, capture_stdout, cargo, parity};

mod device_info;
mod gallium;
mod mesa;

pub(crate) use mesa::archive;

pub(super) const OVERLAY_DIR: &str = "src/userspace/mesa-lg1xx";
const WINSYS_DIR: &str = "src/gallium/winsys/lg1xx/drm";
const C_UNITS: [&str; 2] = ["lg1xx_winsys", "lg1xx_vamgr"];
const SHIM: &str = "winsys_shim_rs";
pub(super) const ARENA_SHIM: &str = "arena_shim_rs";
pub(super) const READBACK_SHIM: &str = "readback_shim_rs";
pub(super) const STATE_MAP_SHIM: &str = "state_map_shim_rs";
pub(super) const STATE_SHIM: &str = "state_shim_rs";
pub(super) const SURFACE_SHIM: &str = "surface_shim_rs";
pub(super) const TEXTURE_SHIM: &str = "texture_shim_rs";
pub(super) const CAPI_INCLUDE_DIR: &str = "crates/lg1xx-capi/include";
const DIFFTEST_DIR: &str = "target/winsys-difftest";
const CROSS_CARGO_SUBDIR: &str = "cargo";
const HOST_CARGO_SUBDIR: &str = "cargo-host";
const RECORD_ENV: &str = "WINSYS_DIFFTEST_RECORD";
const FAULT_ENV: &str = "WINSYS_DIFFTEST_FAULT";
const RUSTIX_USE_LIBC: &str = "--cfg rustix_use_libc";
const CAPI_TARGET: &str = "lg1xx_capi";
const RUST_SIDE_SYMBOL: &str = "lg1xx_rs_device_new";
const C_SIDE_SYMBOL: &str = "lg1xx_vamgr_init";
const NEG_WRAP_FLAG: &str = "-Wl,--wrap=lg1xx_rs_device_va_alloc";
const MAP_WRAP_FLAG: &str = "-Wl,--wrap=mmap,--wrap=mmap64,--wrap=munmap";
const NEG_SCENARIO: &str = "va";
const ANSWERED_SCENARIO: &str = "create_destroy";
const FALLBACK_SCENARIO: &str = "info_all_fail";
const ZERO_FIELDS_SCENARIO: &str = "info_zero_fields";
const ZERO_VGPRS_SCENARIO: &str = "info_zero_vgprs";
const POSITIVE_DEV_SCENARIO: &str = "info_positive_dev";
const EQUAL_MAX_SCENARIO: &str = "info_equal_max";
const NEG_FIRST_DIFFERENCE: &str = "va_0_alloc_1";

const NO_EXTRA_FLAGS: &[&str] = &[];
const TSAN_FLAGS: &[&str] = &["-O1", "-g", "-fsanitize=thread", "-pthread"];
const WORKERS: usize = 8;
const ROUNDS: usize = 32;
const DEV_INFO: &[u8] = b"[lg1xx] DEV_INFO VA:";

const FAKE_KERNEL_H: &str = include_str!("winsys_fake_kernel.h");
const DEVICE_INFO_FIELDS_H: &str = include_str!(
    "../../../../src/userspace/mesa-lg1xx/src/gallium/winsys/lg1xx/drm/winsys_device_info_fields.h"
);
const FAKE_KERNEL_C: &str = include_str!("winsys_fake_kernel.c");
const RECORDS_C: &str = include_str!("winsys_records.c");
const UTIL_STUB_C: &str = include_str!("winsys_util_stub.c");
const SCENARIOS_C: &str = include_str!("winsys_scenarios.c");
const VA_THREADS_C: &str = include_str!("winsys_va_threads.c");
const NULL_FD_C: &str = r#"#include <stdio.h>
#include "lg1xx_winsys.h"

int
main(void)
{
   printf("%d\n", lg1xx_winsys_get_fd(NULL));
   return 0;
}
"#;
const NEG_WRAP_C: &str = include_str!("winsys_neg_wrap.c");

const C_BINARY: &str = "winsys-c";
const RUST_BINARY: &str = "winsys-rs";
const MESA_BINARY: &str = "winsys-mesa";
const RUST_NEG_BINARY: &str = "winsys-rs-neg";

const DEVICE_INFO_FIELD_PREFIX: &str = "DEVICE_INFO_FIELD(";

const WS_CREATE_OBSERVATIONS: &[&str] = &["ws_fd_dup", "ws_get_fd_same", "ws_fd_cloexec"];
const WS_DESTROY_OBSERVATIONS: &[&str] = &["ws_fd_closed", "ws_passed_fd_open"];

const VMID_OBSERVATIONS: &[&str] = &["vmid_0_reserve", "vmid_1_reserve"];
const ONE_RESERVE_OBSERVATIONS: &[&str] = &["vmid_0_reserve"];

#[derive(Debug)]
struct Scenario {
    name: &'static str,
    fault: Option<&'static str>,
    ioctl_lines: usize,
    creates_winsys: bool,
    observes_device_info: bool,
    observations: &'static [&'static str],
    failed_lines: &'static [(usize, i32)],
    expect_zero: &'static [&'static str],
    expect_nonzero: &'static [&'static str],
}

const CREATE_DESTROY: Scenario = Scenario {
    name: ANSWERED_SCENARIO,
    fault: None,
    ioctl_lines: 4,
    creates_winsys: true,
    observes_device_info: true,
    observations: &[],
    failed_lines: &[],
    expect_zero: &[],
    expect_nonzero: &["info_dev_info_valid"],
};

const CREATE_DUP_FAIL: Scenario = Scenario {
    name: "create_dup_fail",
    fault: None,
    ioctl_lines: 0,
    creates_winsys: false,
    observes_device_info: false,
    observations: &["create_null", "caller_open"],
    failed_lines: &[],
    expect_zero: &[],
    expect_nonzero: &["create_null", "caller_open"],
};

const BO_LIFETIME: Scenario = Scenario {
    name: "bo_lifetime",
    fault: None,
    ioctl_lines: 9,
    creates_winsys: true,
    observes_device_info: false,
    observations: &[
        "a_handle",
        "a_size",
        "a_owner",
        "a_va",
        "b_handle",
        "retained_handle",
        "retained_b_handle",
        "slot_empty",
        "wrapped_handle",
        "wrapped_size",
        "wrapped_va",
        "wrapped_owner",
    ],
    failed_lines: &[],
    expect_zero: &["a_va", "wrapped_size", "wrapped_va"],
    expect_nonzero: &[
        "a_handle",
        "a_size",
        "a_owner",
        "b_handle",
        "retained_handle",
        "retained_b_handle",
        "slot_empty",
        "wrapped_handle",
        "wrapped_owner",
    ],
};

const BO_CLOSE_FAIL: Scenario = Scenario {
    name: "bo_close_fail",
    fault: Some("CLOSE:*:1:5"),
    failed_lines: &[(6, 5)],
    ..BO_LIFETIME
};

const BO_METADATA: Scenario = Scenario {
    name: "bo_metadata",
    fault: None,
    ioctl_lines: 11,
    creates_winsys: true,
    observes_device_info: false,
    observations: &[
        "set_simple",
        "set_empty",
        "set_empty_null",
        "set_partial",
        "set_full",
        "set_large",
        "set_null",
        "get_rc",
        "get_value",
        "get_null",
        "get_zero",
        "get_zero_value",
    ],
    failed_lines: &[],
    expect_zero: &[
        "set_simple",
        "set_empty",
        "set_empty_null",
        "set_partial",
        "set_full",
        "get_rc",
    ],
    expect_nonzero: &[
        "set_large",
        "set_null",
        "get_value",
        "get_null",
        "get_zero",
        "get_zero_value",
    ],
};

const BO_WAIT: Scenario = Scenario {
    name: "bo_wait",
    fault: None,
    ioctl_lines: 7,
    creates_winsys: true,
    observes_device_info: false,
    observations: &[
        "read_default",
        "read_override",
        "wait_default",
        "wait_explicit",
    ],
    failed_lines: &[],
    expect_zero: &["wait_default"],
    expect_nonzero: &["read_default", "read_override", "wait_explicit"],
};

const BO_WAIT_FAIL: Scenario = Scenario {
    name: "bo_wait_fail",
    fault: Some("WAIT:*:2:5"),
    failed_lines: &[(5, 5)],
    ..BO_WAIT
};

const MAP_CACHE: &str = "map_cache";
const MAP_RETRY: &str = "map_retry";
const MAP_IOCTL_RETRY: &str = "map_ioctl_retry";
const MAP_FRESH_FAIL: &str = "map_fresh_fail";
const CS_RING: &str = "cs_ring";
const CS_BOS: &str = "cs_bos";
const CS_CREATE_RETRY: &str = "cs_create_retry";
const CS_DMA_RETRY: &str = "cs_dma_retry";
const SUBMIT_LIVE: &str = "submit_live";
const CS_FLUSH: &str = "cs_flush";
const SUBMIT_SYNC: &str = "submit_sync";
const SUBMIT_CAPACITY: &str = "submit_capacity";
const SUBMIT_UPDATE_FAIL: &str = "submit_update_fail";
const CS_SUBMIT_FAIL: &str = "cs_submit_fail";
const FENCE_WAIT: &str = "fence_wait";
const LAST_SUBMIT: &str = "last_submit";
const SYNC_BINARY: &str = "sync_binary";
const SYNC_SYNTHETIC: &str = "sync_synthetic";
const SYNC_CREATE_FAIL: &str = "sync_create_fail";
const SYNC_EXPORT_FAIL: &str = "sync_export_fail";
const SYNC_DESTROY_FAIL: &str = "sync_destroy_fail";
const SYNC_IMPORT_INVALID: &str = "sync_import_invalid";
const FENCE_ZERO: &str = "fence_zero";
const FENCE_ZERO_FAIL: &str = "fence_zero_fail";
const FENCE_ZERO_CREATE_FAIL: &str = "fence_zero_create_fail";
const FENCE_EXPORTS: &str = "fence_exports";
const FENCE_FILE_FAIL: &str = "fence_file_fail";
const FENCE_OBJ_FAIL: &str = "fence_obj_fail";
const FENCE_FD_FAIL: &str = "fence_fd_fail";
const PRIME_IO: &str = "prime_io";
const PRIME_IMPORT_FAIL: &str = "prime_import_fail";
const PRIME_EXPORT_FAIL: &str = "prime_export_fail";
const PRIME_INFO: &str = "prime_info";
const PRIME_BACKFILL_FAIL: &str = "prime_backfill_fail";
const PRIME_PROBE: &str = "prime_probe";
const PRIME_PROBE_FAIL: &str = "prime_probe_fail";
const PRIME_ZERO: &str = "prime_zero";
const PRIME_REPEAT: &str = "prime_repeat";
const PRIME_SELF: &str = "prime_self";
const PRIME_WRAP: &str = "prime_wrap";
const PRIME_DUP: &str = "prime_dup";
const FIRST_BO: u32 = 0x8123_0501;
const IMPORTED: u32 = FIRST_BO + 63;
const PRIME_PAIR: Scenario = Scenario {
    fault: Some("CLOSE:*:2:2"),
    failed_lines: &[(9, 2)],
    ..map_scenario(PRIME_REPEAT, 10, &["paired", "survivor"])
};
const EXPORT_RESULTS: &[&str] = &["ctx_id", "file", "obj", "obj_fd"];
const FAILED_EXPORT: Scenario = Scenario {
    fault: Some("FENCE_EXPORT:0x2:1:5"),
    failed_lines: &[(11, 5)],
    ..map_scenario(FENCE_FILE_FAIL, 18, &["ctx_id", "failed"])
};

const UPDATE_FAIL: Scenario = Scenario {
    name: SUBMIT_UPDATE_FAIL,
    fault: Some("BO_LIST:0x2:1:5"),
    ioctl_lines: 24,
    observations: &["ctx_id", "first_seq", "failed_seq", "retry_seq"],
    failed_lines: &[(14, 5)],
    expect_zero: &["failed_seq"],
    expect_nonzero: &["ctx_id", "first_seq", "retry_seq"],
    observes_device_info: false,
    ..CREATE_DESTROY
};

const fn map_scenario(
    name: &'static str,
    ioctl_lines: usize,
    observations: &'static [&'static str],
) -> Scenario {
    Scenario {
        name,
        ioctl_lines,
        observations,
        expect_nonzero: observations,
        observes_device_info: false,
        ..CREATE_DESTROY
    }
}

const VA_KEEP_TRACE: &str = "va_keep_trace";
const VA_FREE_TRACE: &str = "va_free_trace";
const VA_DROP: &str = "va_drop";

const VA_KEEP: Scenario = Scenario {
    name: "va_keep",
    ioctl_lines: 8,
    observes_device_info: false,
    observations: &["allocated", "mapped", "after_unmap", "reserved_again"],
    expect_zero: &["after_unmap", "reserved_again"],
    expect_nonzero: &["allocated", "mapped"],
    ..CREATE_DESTROY
};

const VA_FREE: Scenario = Scenario {
    name: "va_free",
    expect_zero: &["after_unmap"],
    expect_nonzero: &["allocated", "mapped", "reserved_again"],
    ..VA_KEEP
};

const fn failed_unmap(name: &'static str, base: &Scenario) -> Scenario {
    Scenario {
        name,
        fault: Some("VA:0x2:1:5"),
        failed_lines: &[(6, 5)],
        ..*base
    }
}

const VA_DEFAULT: Scenario = map_scenario(
    "va_default",
    20,
    &["first_va", "second_va", "dup_va", "surviving_va"],
);

const SCENARIOS: &[Scenario] = &[
    CREATE_DESTROY,
    Scenario {
        name: "create_bad_fd",
        fault: None,
        ioctl_lines: 0,
        creates_winsys: false,
        observes_device_info: false,
        observations: &["create_bad_fd_null"],
        failed_lines: &[],
        expect_zero: &[],
        expect_nonzero: &["create_bad_fd_null"],
    },
    Scenario {
        name: "info_all_fail",
        fault: Some("INFO:*:0:22"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(0, 22), (1, 22), (2, 22), (3, 22)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_accel_fail",
        fault: Some("INFO:0x00:1:5"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(0, 5)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_dev_fail",
        fault: Some("INFO:0x16:1:5"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(1, 5)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_hwip_fail",
        fault: Some("INFO:0x02:1:5"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(2, 5)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_vram_fail",
        fault: Some("INFO:0x14:1:5"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(3, 5)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_eintr",
        fault: Some("INFO:*:1:4"),
        ioctl_lines: 5,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(0, 4)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "info_eagain",
        fault: Some("INFO:*:2:11"),
        ioctl_lines: 5,
        creates_winsys: true,
        observes_device_info: true,
        observations: &[],
        failed_lines: &[(1, 11)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "vmid",
        fault: None,
        ioctl_lines: 8,
        creates_winsys: true,
        observes_device_info: false,
        observations: VMID_OBSERVATIONS,
        failed_lines: &[],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "vmid_fail",
        fault: Some("VM:0x01:1:16"),
        ioctl_lines: 5,
        creates_winsys: true,
        observes_device_info: false,
        observations: ONE_RESERVE_OBSERVATIONS,
        failed_lines: &[(4, 16)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "vmid_eintr",
        fault: Some("VM:0x01:1:4"),
        ioctl_lines: 6,
        creates_winsys: true,
        observes_device_info: false,
        observations: ONE_RESERVE_OBSERVATIONS,
        failed_lines: &[(4, 4)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "unreserve_fail",
        fault: Some("VM:0x02:1:5"),
        ioctl_lines: 8,
        creates_winsys: true,
        observes_device_info: false,
        observations: VMID_OBSERVATIONS,
        failed_lines: &[(6, 5)],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    Scenario {
        name: "va",
        fault: None,
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: false,
        observations: &[
            "va_0_alloc_1",
            "va_1_alloc_4000",
            "va_2_alloc_100000",
            "va_3_alloc_c0000000",
            "va_4_reserve_30000",
            "va_5_reserve_30000",
            "va_6_reserve_4000",
            "va_7_reserve_4000",
            "va_8_alloc_4000",
            "va_9_reserve_8000",
            "va_10_alloc_0",
            "va_11_alloc_f8000000",
            "va_12_reserve_4000",
            "va_13_reserve_4000",
            "va_14_alloc_100000001",
            "va_15_reserve_100000001",
            "va_16_reserve_8000",
        ],
        failed_lines: &[],
        expect_zero: &[
            "va_5_reserve_30000",
            "va_6_reserve_4000",
            "va_7_reserve_4000",
            "va_9_reserve_8000",
            "va_10_alloc_0",
            "va_11_alloc_f8000000",
            "va_12_reserve_4000",
            "va_14_alloc_100000001",
            "va_15_reserve_100000001",
        ],
        expect_nonzero: &[
            "va_1_alloc_4000",
            "va_2_alloc_100000",
            "va_3_alloc_c0000000",
            "va_4_reserve_30000",
            "va_8_alloc_4000",
            "va_13_reserve_4000",
            "va_16_reserve_8000",
        ],
    },
    Scenario {
        name: "va_unclamped",
        fault: Some("INFO:0x16:1:5"),
        ioctl_lines: 4,
        creates_winsys: true,
        observes_device_info: false,
        observations: &["va_0_reserve_4000", "va_1_reserve_4000", "va_2_alloc_4000"],
        failed_lines: &[(1, 5)],
        expect_zero: &["va_1_reserve_4000"],
        expect_nonzero: &["va_0_reserve_4000", "va_2_alloc_4000"],
    },
    Scenario {
        name: "null_guards",
        fault: None,
        ioctl_lines: 0,
        creates_winsys: false,
        observes_device_info: false,
        observations: &["null_fd", "null_va_alloc", "null_va_reserve"],
        failed_lines: &[],
        expect_zero: &[],
        expect_nonzero: &[],
    },
    CREATE_DUP_FAIL,
    Scenario {
        name: "create_bad_align",
        ioctl_lines: 4,
        observations: &["create_null", "caller_open", "private_closed"],
        expect_nonzero: &["create_null", "caller_open", "private_closed"],
        ..CREATE_DUP_FAIL
    },
    Scenario {
        name: "info_accel_zero",
        expect_zero: &["info_accel_working"],
        ..CREATE_DESTROY
    },
    Scenario {
        name: POSITIVE_DEV_SCENARIO,
        expect_zero: &["info_dev_info_valid", "info_device_id"],
        expect_nonzero: &[],
        ..CREATE_DESTROY
    },
    Scenario {
        name: ZERO_FIELDS_SCENARIO,
        expect_nonzero: &["info_dev_info_valid", "info_device_id"],
        ..CREATE_DESTROY
    },
    Scenario {
        name: EQUAL_MAX_SCENARIO,
        observations: &["high_ceiling_matches", "va_0_reserve_8000"],
        expect_nonzero: &[
            "info_dev_info_valid",
            "high_ceiling_matches",
            "va_0_reserve_8000",
        ],
        ..CREATE_DESTROY
    },
    Scenario {
        name: ZERO_VGPRS_SCENARIO,
        ..CREATE_DESTROY
    },
    BO_LIFETIME,
    BO_CLOSE_FAIL,
    Scenario {
        name: "bo_create_fail",
        fault: Some("CREATE:*:1:12"),
        ioctl_lines: 5,
        creates_winsys: true,
        observes_device_info: false,
        observations: &["create_failed"],
        failed_lines: &[(4, 12)],
        expect_zero: &[],
        expect_nonzero: &["create_failed"],
    },
    BO_METADATA,
    Scenario {
        name: "bo_metadata_fail",
        fault: Some("METADATA:*:0:5"),
        failed_lines: &[(4, 5), (5, 5), (6, 5), (7, 5), (8, 5), (9, 5)],
        expect_zero: &[],
        expect_nonzero: BO_METADATA.observations,
        ..BO_METADATA
    },
    BO_WAIT,
    BO_WAIT_FAIL,
    map_scenario(
        MAP_CACHE,
        12,
        &[
            "shared_bytes",
            "isolated",
            "remap_bytes",
            "fresh_survives",
            "null_fresh",
        ],
    ),
    map_scenario(
        MAP_RETRY,
        17,
        &["default_failed", "override_failed", "clamped_failed"],
    ),
    Scenario {
        fault: Some("MMAP:*:1:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario(MAP_IOCTL_RETRY, 8, &[])
    },
    Scenario {
        fault: Some("MMAP:*:1:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario(
            MAP_FRESH_FAIL,
            9,
            &["fresh_ioctl_failed", "fresh_map_failed"],
        )
    },
    Scenario {
        name: "gem_va",
        fault: Some("VA:0x1:2:5"),
        ioctl_lines: 10,
        creates_winsys: true,
        observes_device_info: false,
        observations: &[
            "va_mapped",
            "va_stored",
            "va_failed",
            "va_preserved",
            "va_after_zero",
            "va_after_other",
            "va_cleared",
        ],
        failed_lines: &[(6, 5)],
        expect_zero: &["va_failed", "va_cleared"],
        expect_nonzero: &[
            "va_mapped",
            "va_stored",
            "va_preserved",
            "va_after_zero",
            "va_after_other",
        ],
    },
    VA_KEEP,
    failed_unmap("va_keep_fail", &VA_KEEP),
    failed_unmap(VA_KEEP_TRACE, &VA_KEEP),
    VA_FREE,
    failed_unmap("va_free_fail", &VA_FREE),
    failed_unmap(VA_FREE_TRACE, &VA_FREE),
    Scenario {
        name: "va_free_other",
        ioctl_lines: 9,
        observations: &["allocated", "mapped", "after_other", "busy_a", "free_b"],
        expect_zero: &["busy_a"],
        expect_nonzero: &["allocated", "mapped", "after_other", "free_b"],
        ..VA_FREE
    },
    map_scenario(VA_DROP, 9, &["allocated", "mapped", "reserved_again"]),
    VA_DEFAULT,
    Scenario {
        name: "va_private",
        ..VA_DEFAULT
    },
    Scenario {
        name: "va_shared",
        ..VA_DEFAULT
    },
    map_scenario(
        "ctx_lifetime",
        60,
        &[
            "dummy_id",
            "fixed_id",
            "fallback_id",
            "reused_id",
            "dummy_list",
            "fixed_list",
            "dummy_cached",
        ],
    ),
    Scenario {
        fault: Some("CTX:0x2:1:5"),
        failed_lines: &[(11, 5)],
        ..map_scenario("ctx_free_fail", 17, &["ctx_id"])
    },
    Scenario {
        fault: Some("CTX:0x1:1:5"),
        failed_lines: &[(4, 5)],
        ..map_scenario("ctx_alloc_fail", 5, &["failed"])
    },
    Scenario {
        fault: Some("CREATE:*:1:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario("ctx_fence_fail", 7, &["failed"])
    },
    Scenario {
        fault: Some("MMAP:*:1:5"),
        failed_lines: &[(6, 5)],
        ..map_scenario("ctx_mmap_fail", 9, &["failed"])
    },
    map_scenario("ctx_cpu_fail", 9, &["failed"]),
    Scenario {
        fault: Some("CREATE:*:2:5"),
        failed_lines: &[(7, 5)],
        ..map_scenario("ctx_gfx_fail", 10, &["failed"])
    },
    Scenario {
        fault: Some("VA:0x1:1:5"),
        failed_lines: &[(8, 5)],
        ..map_scenario("ctx_gfx_map_fail", 12, &["failed", "gfx_held"])
    },
    Scenario {
        fault: Some("CREATE:*:3:5"),
        failed_lines: &[(9, 5)],
        ..map_scenario("ctx_dma_fail", 14, &["failed", "gfx_reused"])
    },
    Scenario {
        fault: Some("VA:0x1:2:5"),
        failed_lines: &[(10, 5)],
        ..map_scenario(
            "ctx_dma_map_fail",
            16,
            &["failed", "gfx_reused", "dma_held"],
        )
    },
    map_scenario("ctx_exhausted", 12, &["failed"]),
    map_scenario(
        "ctx_list",
        85,
        &["ctx_id", "dropped_extra", "list_handle", "cached_handle"],
    ),
    Scenario {
        fault: Some("BO_LIST:0x0:1:5"),
        failed_lines: &[(11, 5)],
        ..map_scenario(
            "ctx_list_retry",
            20,
            &["ctx_id", "list_failed", "list_handle", "cached_handle"],
        )
    },
    Scenario {
        fault: Some("BO_LIST:0x1:1:5"),
        failed_lines: &[(13, 5)],
        ..map_scenario(
            "ctx_list_destroy_fail",
            19,
            &["ctx_id", "list_handle", "cached_handle"],
        )
    },
    map_scenario(
        CS_RING,
        19,
        &[
            "ctx_id",
            "null_guards",
            "full_dw",
            "overflow_rejected",
            "dma_reset",
            "gfx_reset",
            "reselected",
            "fence_value",
        ],
    ),
    map_scenario(
        CS_BOS,
        25,
        &["ctx_id", "overflow_closed", "retained_released"],
    ),
    map_scenario(
        CS_CREATE_RETRY,
        19,
        &["ctx_id", "create_failed", "recovered"],
    ),
    map_scenario(
        CS_DMA_RETRY,
        21,
        &["ctx_id", "switch_failed_reset", "flush_failed", "recovered"],
    ),
    Scenario {
        name: "submit_null_ctx",
        fault: None,
        ioctl_lines: 0,
        creates_winsys: false,
        observes_device_info: false,
        observations: &[
            "empty_handles",
            "empty_gfx",
            "empty_sync",
            "empty_dma",
            "empty_fence",
            "empty_seq",
        ],
        failed_lines: &[],
        expect_zero: &[
            "empty_gfx",
            "empty_sync",
            "empty_dma",
            "empty_fence",
            "empty_seq",
        ],
        expect_nonzero: &["empty_handles"],
    },
    Scenario {
        name: SUBMIT_LIVE,
        fault: Some("MMAP:*:2:5"),
        ioctl_lines: 18,
        creates_winsys: true,
        observes_device_info: false,
        observations: &[
            "ctx_id",
            "gfx_fence",
            "dma_fence",
            "initial_seq",
            "map_failed_seq",
            "final_seq",
        ],
        failed_lines: &[(11, 5)],
        expect_zero: &["initial_seq", "map_failed_seq", "final_seq"],
        expect_nonzero: &["ctx_id", "gfx_fence", "dma_fence"],
    },
    map_scenario(CS_FLUSH, 28, &["ctx_id", "gfx_seq", "nop_seq", "dma_seq"]),
    map_scenario(
        SUBMIT_SYNC,
        34,
        &[
            "ctx_id",
            "gfx_seq",
            "both_seq",
            "in_seq",
            "out_seq",
            "empty_seq",
            "dma_seq",
        ],
    ),
    map_scenario(SUBMIT_CAPACITY, 118, &["ctx_id", "full_seq"]),
    UPDATE_FAIL,
    Scenario {
        name: CS_SUBMIT_FAIL,
        fault: Some("CS:*:2:5"),
        ioctl_lines: 25,
        failed_lines: &[(15, 5)],
        ..UPDATE_FAIL
    },
    Scenario {
        fault: Some("WAIT_CS:*:3:5"),
        failed_lines: &[(13, 5)],
        ..map_scenario(
            FENCE_WAIT,
            22,
            &[
                "ctx_id",
                "null_done",
                "empty_done",
                "zero_done",
                "gfx_done",
                "busy",
                "retained_seq",
                "failed",
                "recovered",
                "untraced_done",
                "released",
            ],
        )
    },
    Scenario {
        name: LAST_SUBMIT,
        fault: Some("CS:*:3:5"),
        ioctl_lines: 49,
        observations: &[
            "ctx_id",
            "other_id",
            "no_submit",
            "gfx_seq",
            "dma_seq",
            "failed_seq",
            "zero_seq",
            "retry_seq",
        ],
        failed_lines: &[(27, 5)],
        expect_zero: &["failed_seq", "zero_seq"],
        expect_nonzero: &[
            "ctx_id",
            "other_id",
            "no_submit",
            "gfx_seq",
            "dma_seq",
            "retry_seq",
        ],
        observes_device_info: false,
        ..CREATE_DESTROY
    },
    Scenario {
        fault: Some("SYNC_IMPORT:*:1:2"),
        failed_lines: &[(9, 2)],
        ..map_scenario(
            SYNC_BINARY,
            13,
            &[
                "guards",
                "plain",
                "signalled",
                "import_missing",
                "retry",
                "direct",
            ],
        )
    },
    map_scenario(SYNC_SYNTHETIC, 6, &["imported"]),
    Scenario {
        fault: Some("SYNC_CREATE:*:1:5"),
        failed_lines: &[(4, 5)],
        ..map_scenario(SYNC_CREATE_FAIL, 5, &["failed"])
    },
    Scenario {
        fault: Some("SYNC_EXPORT:*:1:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario(SYNC_EXPORT_FAIL, 7, &["failed"])
    },
    Scenario {
        fault: Some("SYNC_DESTROY:*:1:5"),
        failed_lines: &[(6, 5)],
        ..map_scenario(SYNC_DESTROY_FAIL, 7, &["exported"])
    },
    Scenario {
        fault: Some("SYNC_IMPORT:*:1:22"),
        failed_lines: &[(4, 22)],
        ..map_scenario(SYNC_IMPORT_INVALID, 5, &["failed"])
    },
    map_scenario(FENCE_ZERO, 25, EXPORT_RESULTS),
    Scenario {
        fault: Some("SYNC_EXPORT:*:1:5"),
        failed_lines: &[(12, 5)],
        ..map_scenario(FENCE_ZERO_FAIL, 20, &["ctx_id", "failed"])
    },
    Scenario {
        fault: Some("SYNC_CREATE:*:1:5"),
        failed_lines: &[(11, 5)],
        ..map_scenario(FENCE_ZERO_CREATE_FAIL, 18, &["ctx_id", "failed"])
    },
    map_scenario(FENCE_EXPORTS, 21, EXPORT_RESULTS),
    FAILED_EXPORT,
    Scenario {
        name: FENCE_OBJ_FAIL,
        fault: Some("FENCE_EXPORT:0x0:1:5"),
        ..FAILED_EXPORT
    },
    Scenario {
        name: FENCE_FD_FAIL,
        fault: Some("FENCE_EXPORT:0x1:1:5"),
        ..FAILED_EXPORT
    },
    map_scenario(
        PRIME_IO,
        9,
        &[
            "handle",
            "size",
            "query_size",
            "alignment",
            "domains",
            "flags",
            "exported",
        ],
    ),
    Scenario {
        fault: Some("PRIME_IN:*:1:9"),
        failed_lines: &[(4, 9)],
        ..map_scenario(PRIME_IMPORT_FAIL, 5, &["failed"])
    },
    Scenario {
        fault: Some("PRIME_OUT:*:1:5"),
        failed_lines: &[(4, 5)],
        ..map_scenario(PRIME_EXPORT_FAIL, 6, &["failed"])
    },
    Scenario {
        fault: Some("GEM_OP:0x0:2:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario(
            PRIME_INFO,
            7,
            &["guards", "wide_size", "wide_alignment", "preserved"],
        )
    },
    Scenario {
        fault: Some("GEM_OP:*:1:5"),
        failed_lines: &[(5, 5)],
        ..map_scenario(PRIME_BACKFILL_FAIL, 7, &["handle", "empty"])
    },
    map_scenario(PRIME_PROBE, 9, &["handle", "size"]),
    Scenario {
        fault: Some("MMAP:*:1:5"),
        failed_lines: &[(6, 5)],
        ..map_scenario(PRIME_PROBE_FAIL, 8, &["handle", "size"])
    },
    Scenario {
        failed_lines: &[(6, 22), (7, 22), (8, 22)],
        ..map_scenario(
            PRIME_ZERO,
            10,
            &["handle", "empty", "cached_failed", "fresh_failed"],
        )
    },
    PRIME_PAIR,
    Scenario {
        name: PRIME_SELF,
        ..PRIME_PAIR
    },
    Scenario {
        name: PRIME_WRAP,
        ioctl_lines: 8,
        failed_lines: &[(7, 2)],
        ..PRIME_PAIR
    },
    Scenario {
        name: PRIME_DUP,
        ioctl_lines: 14,
        failed_lines: &[(13, 2)],
        ..PRIME_PAIR
    },
];

#[derive(Clone, Copy, Debug)]
pub(super) enum Target {
    Host,
    LoongArch,
}

impl Target {
    pub(super) fn name(self) -> &'static str {
        match self {
            Target::Host => "host",
            Target::LoongArch => "loongarch64",
        }
    }

    pub(super) fn cc(self, paths: &Paths) -> PathBuf {
        match self {
            Target::Host => PathBuf::from(HOST_CC),
            Target::LoongArch => paths.cross_gcc(),
        }
    }

    fn nm(self, paths: &Paths) -> PathBuf {
        match self {
            Target::Host => PathBuf::from(HOST_NM),
            Target::LoongArch => paths.cross_tool(Paths::CROSS_NM),
        }
    }

    pub(super) fn run_command(self, binary: &Path, paths: &Paths) -> Command {
        match self {
            Target::Host => Command::new(binary),
            Target::LoongArch => paths.qemu_command(binary),
        }
    }
}

#[derive(Debug)]
struct Binaries {
    c: PathBuf,
    rust: PathBuf,
    mesa: Option<PathBuf>,
    rust_neg: PathBuf,
}

#[derive(Debug)]
struct Record {
    path: PathBuf,
    text: String,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[derive(Debug, PartialEq)]
struct Difference<'a> {
    line: usize,
    left: Option<&'a str>,
    right: Option<&'a str>,
}

/// Runs cargo with stdout and stderr captured, echoing its stderr once.
fn run_cargo(mut command: Command) -> Result<Output, Box<dyn Error>> {
    eprintln!("== {command:?}");
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("{command:?} did not start: {err}"))?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    if output.status.success() {
        Ok(output)
    } else {
        Err(format!("{command:?} exited with {}", output.status).into())
    }
}

/// Returns the capi library of one target and the libraries it links.
pub(crate) fn capi_libs(paths: &Paths, target: Target) -> Result<Vec<OsString>, Box<dyn Error>> {
    match target {
        Target::Host => {
            let (archive, libs) = build_capi(paths, target)?;
            let libs = libs.into_iter().map(OsString::from);
            Ok(std::iter::once(archive.into()).chain(libs).collect())
        }
        Target::LoongArch => Ok(vec![
            archive(paths)?.into(),
            "-lm".into(),
            "-lpthread".into(),
            "-ldl".into(),
        ]),
    }
}

/// Builds the capi staticlib for one target and returns it with its native libs.
pub(super) fn build_capi(
    paths: &Paths,
    target: Target,
) -> Result<(PathBuf, Vec<String>), Box<dyn Error>> {
    let mut args = vec![
        "rustc",
        "-p",
        "lg1xx-capi",
        "--lib",
        "--crate-type",
        "staticlib",
        "--locked",
    ];
    let cargo_dir;
    let mut command = match target {
        Target::Host => {
            cargo_dir = difftest_cargo_dir(paths, HOST_CARGO_SUBDIR)?;
            args.extend(["--target-dir", &cargo_dir]);
            args.extend(CAPI_MESSAGE_ARGS);
            cargo(&paths.workspace, None, &args)
        }
        Target::LoongArch => {
            cargo_dir = difftest_cargo_dir(paths, CROSS_CARGO_SUBDIR)?;
            args.extend(["--target", Paths::LOONGARCH, "--target-dir", &cargo_dir]);
            args.extend(CAPI_MESSAGE_ARGS);
            paths.cross_cargo(&args)
        }
    };
    command
        .env("RUSTFLAGS", RUSTIX_USE_LIBC)
        .env("CARGO_TERM_COLOR", "never")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    let described = format!("{command:?}");
    let output = run_cargo(command)?;
    let archive = pick_capi_archive(&String::from_utf8_lossy(&output.stdout))
        .map_err(|err| format!("{described}: {err}"))?;
    let libs = parse_native_static_libs(&String::from_utf8_lossy(&output.stderr))
        .ok_or_else(|| format!("{described} printed no native-static-libs note"))?;
    Ok((archive, libs))
}

/// Returns the absolute cargo target dir of one harness capi build.
fn difftest_cargo_dir(paths: &Paths, subdir: &str) -> Result<String, String> {
    let dir = paths.workspace.join(DIFFTEST_DIR).join(subdir);
    dir.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} is not UTF-8", dir.display()))
}

const CAPI_MESSAGE_ARGS: [&str; 4] = [
    "--message-format=json-render-diagnostics",
    "--",
    "--print",
    "native-static-libs",
];

/// Picks the capi staticlib path from cargo's JSON messages.
fn pick_capi_archive(stdout: &str) -> Result<PathBuf, String> {
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" || message["target"]["name"] != CAPI_TARGET {
            continue;
        }
        let archive = message["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|filename| Path::new(filename).extension() == Some(OsStr::new("a")));
        if let Some(archive) = archive {
            return Ok(PathBuf::from(archive));
        }
    }
    Err(format!(
        "cargo reported no compiler-artifact .a for {CAPI_TARGET}"
    ))
}

/// Parses the libraries of rustc's native-static-libs note.
fn parse_native_static_libs(stderr: &str) -> Option<Vec<String>> {
    stderr
        .lines()
        .find_map(|line| line.split_once("native-static-libs: "))
        .map(|(_, libs)| libs.split_whitespace().map(str::to_owned).collect())
}

fn harness_flags(flags: &[String]) -> Vec<String> {
    let mut harness: Vec<_> = flags
        .iter()
        .filter(|flag| !flag.starts_with("-W"))
        .cloned()
        .collect();
    harness.extend(["-Wall", "-Wextra", "-Werror"].map(String::from));
    harness
}

/// Compiles one C source into an object.
fn compile(
    paths: &Paths,
    target: Target,
    flags: &[String],
    extra: &[&str],
    source: &Path,
    object: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(target.cc(paths));
    command
        .current_dir(paths.repo.join(parity::MESA_BUILD))
        .args(flags)
        .args(extra)
        .arg("-c")
        .arg(source)
        .arg("-o")
        .arg(object);
    capture_stdout(command).map_err(|err| format!("{}: {err}", source.display()))?;
    Ok(())
}

/// Links the scenarios against the Rust capi, with the negative wrap when given.
fn link_rust(
    cc: &Path,
    binary: PathBuf,
    harness: &[PathBuf],
    neg_wrap: Option<&Path>,
    capi: &(PathBuf, Vec<String>),
) -> Result<PathBuf, Box<dyn Error>> {
    let mut command = Command::new(cc);
    command.arg("-pthread").arg(MAP_WRAP_FLAG).args(harness);
    if let Some(neg_wrap) = neg_wrap {
        command.arg(neg_wrap).arg(NEG_WRAP_FLAG);
    }
    command.arg(&capi.0).args(&capi.1).arg("-o").arg(&binary);
    capture_stdout(command)?;
    Ok(binary)
}

fn build_va_threads(
    paths: &Paths,
    work: &Path,
    sources: &Path,
    flags: &[String],
    mut harness_flags: Vec<String>,
    capi: &(PathBuf, Vec<String>),
) -> Result<(), Box<dyn Error>> {
    let host = work.join(Target::Host.name());
    let objects = host.join("obj");
    let bin = host.join("bin");
    let cc = Target::Host.cc(paths);
    let winsys = paths.repo.join(OVERLAY_DIR).join(WINSYS_DIR);
    harness_flags.extend([format!("-DWORKERS={WORKERS}"), format!("-DROUNDS={ROUNDS}")]);
    let main = objects.join("winsys_va_threads.o");
    compile(
        paths,
        Target::Host,
        &harness_flags,
        NO_EXTRA_FLAGS,
        &sources.join("winsys_va_threads.c"),
        &main,
    )?;
    let harness = [
        main,
        objects.join("winsys_fake_kernel.o"),
        objects.join(format!("{SHIM}.o")),
    ];
    let rust = link_rust(&cc, bin.join("winsys-va-rs"), &harness, None, capi)?;
    check_side(paths, Target::Host, &rust, RUST_SIDE_SYMBOL, C_SIDE_SYMBOL)?;

    let c = bin.join("winsys-va-tsan");
    let mut command = Command::new(&cc);
    command.args(TSAN_FLAGS).arg(MAP_WRAP_FLAG);
    for unit in [
        "winsys_va_threads",
        "winsys_fake_kernel",
        "winsys_util_stub",
    ] {
        let object = objects.join(format!("{unit}-tsan.o"));
        compile(
            paths,
            Target::Host,
            &harness_flags,
            TSAN_FLAGS,
            &sources.join(format!("{unit}.c")),
            &object,
        )?;
        command.arg(object);
    }
    for unit in C_UNITS {
        let object = objects.join(format!("{unit}-tsan.o"));
        compile(
            paths,
            Target::Host,
            flags,
            TSAN_FLAGS,
            &winsys.join(format!("{unit}.c")),
            &object,
        )?;
        command.arg(object);
    }
    command.arg("-o").arg(&c);
    capture_stdout(command)?;
    check_side(paths, Target::Host, &c, C_SIDE_SYMBOL, RUST_SIDE_SYMBOL)?;
    check_va_threads(paths, work, &c, &rust)
}

fn null_fd_report(code: Option<i32>, stdout: &[u8], stderr: &str) -> bool {
    code == Some(66)
        && stdout.is_empty()
        && stderr.lines().count() == 1
        && stderr.rsplit('/').next().is_some_and(|line| {
            line.starts_with("lg1xx_winsys.c:")
                && line.contains(
                    ": runtime error: member access within null pointer of type 'struct lg1xx_winsys'",
                )
        })
}

fn check_null_fd_c(
    paths: &Paths,
    flags: &[String],
    source: &Path,
    object: &Path,
    main: &Path,
    binary: &Path,
) -> Result<(), Box<dyn Error>> {
    let sanitize = "-fsanitize=null";
    compile(
        paths,
        Target::Host,
        flags,
        &[
            "-ffunction-sections",
            sanitize,
            "-fno-sanitize-recover=null",
        ],
        source,
        object,
    )?;
    let mut link = Command::new(Target::Host.cc(paths));
    link.args([sanitize, "-Wl,--gc-sections"])
        .arg(main)
        .arg(object)
        .arg("-o")
        .arg(binary);
    capture_stdout(link)?;
    let mut command = Command::new(binary);
    command.env_clear().env(
        "UBSAN_OPTIONS",
        "halt_on_error=1:exitcode=66:print_summary=0",
    );
    eprintln!("== {command:?}");
    let output = command.output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !null_fd_report(output.status.code(), &output.stdout, &stderr) {
        return Err(format!(
            "expected UBSan null member access, got {}, stdout {:?}, stderr {stderr:?}",
            output.status,
            String::from_utf8_lossy(&output.stdout)
        )
        .into());
    }
    eprintln!("winsys-difftest: host get_fd(NULL): {stderr}");
    Ok(())
}

fn check_null_fd(
    paths: &Paths,
    target: Target,
    flags: &[String],
    work: &Path,
    name: &str,
    capi: &(PathBuf, Vec<String>),
) -> Result<(), Box<dyn Error>> {
    let objects = work.join(target.name()).join("obj");
    let bin = work.join(target.name()).join("bin");
    let source = work.join("src/winsys_null_fd.c");
    if matches!(target, Target::Host) {
        let binary = bin.join("winsys-null-c");
        let winsys = paths.repo.join(OVERLAY_DIR).join(WINSYS_DIR);
        check_null_fd_c(
            paths,
            flags,
            &winsys.join("lg1xx_winsys.c"),
            &objects.join("lg1xx_winsys-null.o"),
            &objects.join("winsys_null_fd.o"),
            &binary,
        )
        .map_err(|err| format!("{}: {}: {err}", source.display(), binary.display()))?;
    }
    let harness = [
        objects.join("winsys_null_fd.o"),
        objects.join("winsys_fake_kernel.o"),
        objects.join(format!("{SHIM}.o")),
    ];
    let binary = bin.join(format!("{name}-null"));
    let context = format!("{}: {}", source.display(), binary.display());
    let binary = link_rust(&target.cc(paths), binary, &harness, None, capi)
        .map_err(|err| format!("{context}: {err}"))?;
    let stdout = capture_stdout(target.run_command(&binary, paths))
        .map_err(|err| format!("{context}: {err}"))?;
    if stdout != b"-1\n" {
        let actual = String::from_utf8_lossy(&stdout);
        return Err(format!("{context}: expected -1, got {actual:?}").into());
    }
    eprintln!("winsys-difftest: {} get_fd(NULL) = -1", binary.display());
    Ok(())
}

/// Builds the C, Rust and negative Rust scenario binaries for one target.
fn build_binaries(
    paths: &Paths,
    target: Target,
    flags: &[String],
    work: &Path,
    sources: &Path,
) -> Result<Binaries, Box<dyn Error>> {
    let objects = work.join(target.name()).join("obj");
    let bin = work.join(target.name()).join("bin");
    std::fs::create_dir_all(&objects)?;
    std::fs::create_dir_all(&bin)?;
    let cc = target.cc(paths);
    let winsys_dir = paths.repo.join(OVERLAY_DIR).join(WINSYS_DIR);

    let object = |name: &str| objects.join(format!("{name}.o"));
    let mut harness_flags = harness_flags(flags);
    harness_flags.push(format!("-DRECORD_ENV=\"{RECORD_ENV}\""));
    harness_flags.push(format!("-DFAULT_ENV=\"{FAULT_ENV}\""));
    for unit in [
        "winsys_fake_kernel",
        "winsys_util_stub",
        "winsys_scenarios",
        "winsys_null_fd",
        "winsys_neg_wrap",
    ] {
        compile(
            paths,
            target,
            &harness_flags,
            NO_EXTRA_FLAGS,
            &sources.join(format!("{unit}.c")),
            &object(unit),
        )?;
    }
    for unit in C_UNITS.into_iter().chain([SHIM]) {
        compile(
            paths,
            target,
            flags,
            NO_EXTRA_FLAGS,
            &winsys_dir.join(format!("{unit}.c")),
            &object(unit),
        )?;
    }

    let c = bin.join(C_BINARY);
    let mut command = Command::new(&cc);
    command
        .arg("-pthread")
        .arg(MAP_WRAP_FLAG)
        .args([
            object("winsys_scenarios"),
            object("winsys_fake_kernel"),
            object("winsys_util_stub"),
        ])
        .args(C_UNITS.map(object))
        .arg("-o")
        .arg(&c);
    capture_stdout(command)?;

    let capi = build_capi(paths, target)?;
    check_null_fd(paths, target, flags, work, RUST_BINARY, &capi)?;
    if matches!(target, Target::Host) {
        build_va_threads(paths, work, sources, flags, harness_flags, &capi)?;
    }
    let harness = [
        object("winsys_scenarios"),
        object("winsys_fake_kernel"),
        object(SHIM),
    ];
    let rust = link_rust(&cc, bin.join(RUST_BINARY), &harness, None, &capi)?;
    let neg_wrap = object("winsys_neg_wrap");
    let rust_neg = link_rust(
        &cc,
        bin.join(RUST_NEG_BINARY),
        &harness,
        Some(&neg_wrap),
        &capi,
    )?;
    let mesa = match target {
        Target::Host => None,
        Target::LoongArch => {
            use std::os::unix::fs::MetadataExt;
            let archive = archive(paths)?;
            let cargo_file = capi.0.metadata()?;
            let mesa_file = archive.metadata()?;
            if (mesa_file.dev(), mesa_file.ino()) == (cargo_file.dev(), cargo_file.ino()) {
                return Err(format!("{MESA_BINARY} would link the Cargo archive").into());
            }
            let mesa_capi = (archive, capi.1);
            check_null_fd(paths, target, flags, work, MESA_BINARY, &mesa_capi)?;
            Some(link_rust(
                &cc,
                bin.join(MESA_BINARY),
                &harness,
                None,
                &mesa_capi,
            )?)
        }
    };
    Ok(Binaries {
        c,
        rust,
        mesa,
        rust_neg,
    })
}

/// Fails unless a binary defines `defines` and does not define `lacks`.
fn check_side(
    paths: &Paths,
    target: Target,
    binary: &Path,
    defines: &str,
    lacks: &str,
) -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(target.nm(paths));
    command.arg("--defined-only").arg(binary);
    let stdout = capture_stdout(command)?;
    let listing = String::from_utf8_lossy(&stdout);
    let symbols: Vec<&str> = listing
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .collect();
    if !symbols.contains(&defines) {
        return Err(format!(
            "{}: {} does not define {defines}",
            target.name(),
            binary.display()
        )
        .into());
    }
    if symbols.contains(&lacks) {
        return Err(format!("{}: {} defines {lacks}", target.name(), binary.display()).into());
    }
    Ok(())
}

fn record_command(
    paths: &Paths,
    target: Target,
    work: &Path,
    binary: &Path,
    name: &str,
) -> Result<(Command, PathBuf), Box<dyn Error>> {
    let binary_name = binary
        .file_name()
        .ok_or_else(|| format!("{} has no file name", binary.display()))?;
    let dir = work.join(target.name()).join(binary_name);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.rec"));
    if let Err(err) = std::fs::remove_file(&path)
        && err.kind() != ErrorKind::NotFound
    {
        return Err(err.into());
    }
    let mut command = target.run_command(binary, paths);
    command.arg(name).env_clear().env(RECORD_ENV, &path);
    if let Some(search_path) = env::var_os("PATH") {
        command.env("PATH", search_path);
    }
    Ok((command, path))
}

/// Runs one scenario as a fresh process and returns its record.
fn run_scenario(
    paths: &Paths,
    target: Target,
    work: &Path,
    binary: &Path,
    scenario: &Scenario,
) -> Result<Record, Box<dyn Error>> {
    let (mut command, path) = record_command(paths, target, work, binary, scenario.name)?;
    if let Some(fault) = scenario.fault {
        command.env(FAULT_ENV, fault);
    }
    let context = || {
        format!(
            "scenario {} on {} with {}",
            scenario.name,
            target.name(),
            binary.display()
        )
    };
    eprintln!("== {command:?}");
    let output = command
        .output()
        .map_err(|err| format!("{}: {command:?} did not start: {err}", context()))?;
    if !output.status.success() {
        return Err(format!(
            "{}: exited with {}, stdout {:?}, stderr {:?}",
            context(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|err| format!("{}: no record at {}: {err}", context(), path.display()))?;
    Ok(Record {
        path,
        text,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

fn ordered_va_record(text: &str) -> Result<String, String> {
    let mut lines: Vec<_> = text.lines().collect();
    let mut start = 0;
    let mut group = |count: usize, kind: &str, op: Option<&str>| {
        let end = start + count;
        let rows = lines
            .get_mut(start..end)
            .ok_or_else(|| format!("missing {kind} group at line {}", start + 1))?;
        for &line in rows.iter() {
            if !line.starts_with(kind)
                || token(line, "ret=")? != "0"
                || token(line, "errno=")? != "0"
            {
                return Err(format!("expected successful {kind}call, got {line:?}"));
            }
            if let Some(expected) = op
                && token(line, "op=")? != expected
            {
                return Err(format!("expected VA op={expected}, got {line:?}"));
            }
        }
        if op.is_some() {
            rows.sort_unstable();
        }
        start = end;
        Ok(())
    };
    group(CREATE_DESTROY.ioctl_lines, "ioctl INFO ", None)?;
    group(WORKERS, "ioctl CREATE ", None)?;
    for _ in 0..ROUNDS {
        group(WORKERS, "ioctl VA ", Some("1"))?;
        group(WORKERS, "ioctl VA ", Some("2"))?;
    }
    group(WORKERS, "ioctl CLOSE ", None)?;
    if let Some(extra) = lines.get(start) {
        return Err(format!("unexpected record after CLOSE: {extra:?}"));
    }
    Ok(lines.join("\n"))
}

fn va_race(stderr: &str) -> bool {
    let Some((_, report)) = stderr.split_once("WARNING: ThreadSanitizer: ") else {
        return false;
    };
    if !report.starts_with("data race ") || report.contains("WARNING: ThreadSanitizer: ") {
        return false;
    }
    let Some((_, summary)) = report.split_once("\nSUMMARY: ThreadSanitizer: data race ") else {
        return false;
    };
    summary
        .lines()
        .next()
        .and_then(|line| line.rsplit('/').next())
        .is_some_and(|file| file.starts_with("lg1xx_vamgr.c:"))
}

fn check_va_threads(
    paths: &Paths,
    work: &Path,
    c: &Path,
    rust: &Path,
) -> Result<(), Box<dyn Error>> {
    let run = |binary: &Path, mode: &str| -> Result<_, Box<dyn Error>> {
        let (mut command, path) = record_command(paths, Target::Host, work, binary, mode)
            .map_err(|err| format!("{} {mode}: {err}", binary.display()))?;
        if binary == c {
            command.env(
                "TSAN_OPTIONS",
                "halt_on_error=1:exitcode=66:memory_limit_mb=512",
            );
        }
        eprintln!("== {command:?}");
        let output = command
            .output()
            .map_err(|err| format!("{command:?} did not start: {err}"))?;
        Ok((path, output))
    };
    let describe = |binary: &Path, mode: &str, output: &Output| {
        format!(
            "{} {mode}: {}, stdout {:?}, stderr {:?}",
            binary.display(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    let clean = |binary: &Path, mode: &str| -> Result<_, Box<dyn Error>> {
        let (path, output) = run(binary, mode)?;
        let context = || describe(binary, mode, &output);
        if !output.status.success()
            || !output.stderr.is_empty()
            || !output.stdout.windows(DEV_INFO.len()).any(|s| s == DEV_INFO)
        {
            return Err(format!("expected clean VA run with DEV_INFO: {}", context()).into());
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|err| format!("{}: {}: {err}", context(), path.display()))?;
        let ordered = ordered_va_record(&text).map_err(|err| format!("{}: {err}", context()))?;
        Ok((ordered, output))
    };
    let (left, locked) = clean(c, "locked")?;
    let (right, concurrent) = clean(rust, "concurrent")?;
    let difference = first_difference(&left, &right);
    if difference.is_some() || locked.stdout != concurrent.stdout {
        return Err(format!(
            "VA record difference {difference:?}. {}. {}",
            describe(c, "locked", &locked),
            describe(rust, "concurrent", &concurrent)
        )
        .into());
    }
    let (_, unlocked) = run(c, "ordered")?;
    if unlocked.status.code() != Some(66) || !va_race(&String::from_utf8_lossy(&unlocked.stderr)) {
        return Err(format!(
            "expected a ThreadSanitizer race in lg1xx_vamgr.c: {}",
            describe(c, "ordered", &unlocked)
        )
        .into());
    }
    eprintln!("  threaded VA on host: Rust matches locked C, TSan reports the unlocked C race");
    Ok(())
}

/// Returns the first line where two records differ, or `None` when they match.
fn first_difference<'a>(left: &'a str, right: &'a str) -> Option<Difference<'a>> {
    let mut left_lines = left.lines();
    let mut right_lines = right.lines();
    let mut line = 0;
    loop {
        match (left_lines.next(), right_lines.next()) {
            (None, None) => return None,
            (left, right) if left == right => line += 1,
            (left, right) => return Some(Difference { line, left, right }),
        }
    }
}

/// Reads the value of one `key=` token of a record line.
fn token<'a>(line: &'a str, key: &str) -> Result<&'a str, String> {
    line.split_whitespace()
        .find_map(|word| word.strip_prefix(key))
        .ok_or_else(|| format!("record line {line:?} has no {key}"))
}

/// Returns the `info_<field>` observation names of the embedded device-info field list.
fn device_info_observations() -> Vec<String> {
    DEVICE_INFO_FIELDS_H
        .lines()
        .filter_map(|line| line.strip_prefix(DEVICE_INFO_FIELD_PREFIX))
        .filter_map(|rest| rest.strip_suffix(')'))
        .map(|field| format!("info_{field}"))
        .collect()
}

/// Returns a scenario's full expected observation names.
fn expected_observations(scenario: &Scenario) -> Vec<String> {
    let (create, destroy) = if scenario.creates_winsys {
        (WS_CREATE_OBSERVATIONS, WS_DESTROY_OBSERVATIONS)
    } else {
        (&[][..], &[][..])
    };
    let device_info = if scenario.observes_device_info {
        device_info_observations()
    } else {
        Vec::new()
    };
    create
        .iter()
        .map(|&name| name.to_owned())
        .chain(device_info)
        .chain(scenario.observations.iter().map(|&name| name.to_owned()))
        .chain(destroy.iter().map(|&name| name.to_owned()))
        .collect()
}

fn check_bo_inputs(
    record: &str,
    scenario: &Scenario,
    values: &[(&str, &str)],
) -> Result<(), String> {
    let observed = |name| {
        let value = observation(values, name)?;
        value
            .strip_prefix("0x")
            .and_then(|hex| u64::from_str_radix(hex, 16).ok())
            .ok_or_else(|| format!("invalid hex value {value} for {name}"))
    };
    let mut calls = record
        .lines()
        .filter(|line| line.starts_with("ioctl "))
        .skip(CREATE_DESTROY.ioctl_lines);
    let mut check = |call: &str, key: &str, expected: u64| {
        let line = calls.next().ok_or_else(|| format!("missing {call}"))?;
        if !line.starts_with(call) || token(line, key)?.parse::<u64>() != Ok(expected) {
            return Err(format!("expected {call}{key}{expected}, got {line:?}"));
        }
        Ok(())
    };
    if scenario.name == BO_LIFETIME.name || scenario.name == BO_CLOSE_FAIL.name {
        check("ioctl CREATE ", "alignment=", 16_384)?;
        check("ioctl CREATE ", "alignment=", 1 << 32)?;
        let a = observed("a_handle")?;
        let b = observed("b_handle")?;
        let wrapped = observed("wrapped_handle")?;
        if a == b || a == wrapped || b == wrapped {
            return Err(format!("duplicate BO handles among {a}, {b}, {wrapped}"));
        }
        for handle in [a, b, wrapped] {
            check("ioctl CLOSE ", "handle=", handle)?;
        }
    } else if scenario.name == BO_WAIT.name || scenario.name == BO_WAIT_FAIL.name {
        check("ioctl WAIT ", "timeout=", observed("read_default")?)?;
        check("ioctl WAIT ", "timeout=", 0x1_0000_0055)?;
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum MapEvent<'a> {
    Map(&'a str),
    VaUnmap,
    Unmap(&'a str),
    Close,
}

fn expected_map_events(name: &str) -> &'static [MapEvent<'static>] {
    use MapEvent::{Close, Map, Unmap, VaUnmap};
    const FAIL: MapEvent<'static> = Map("0");

    match name {
        MAP_CACHE => &[
            Map("1"),
            Map("2"),
            Map("3"),
            Unmap("1"),
            Map("4"),
            Unmap("3"),
            Close,
            Unmap("4"),
            Close,
            Unmap("2"),
        ],
        MAP_RETRY => &[
            FAIL,
            FAIL,
            FAIL,
            Map("1"),
            Unmap("1"),
            FAIL,
            FAIL,
            FAIL,
            FAIL,
            FAIL,
            FAIL,
            Map("2"),
            Unmap("2"),
            Close,
        ],
        MAP_IOCTL_RETRY => &[Map("1"), Unmap("1"), Close],
        MAP_FRESH_FAIL => &[FAIL, Map("1"), Unmap("1"), Close],
        PRIME_PROBE => &[Map("1"), Unmap("1"), Map("2"), Unmap("2"), Close],
        VA_DROP => &[Map("1"), VaUnmap, Unmap("1"), Close],
        "ctx_lifetime" => &[
            Map("1"),
            Map("2"),
            Map("3"),
            Unmap("3"),
            Unmap("2"),
            Map("4"),
            Unmap("4"),
            Unmap("1"),
        ],
        "ctx_cpu_fail" => &[FAIL],
        LAST_SUBMIT => &[
            Map("1"),
            Map("2"),
            Map("3"),
            Map("4"),
            Unmap("2"),
            Unmap("4"),
            Unmap("1"),
            Unmap("3"),
        ],
        "ctx_free_fail"
        | "ctx_gfx_fail"
        | "ctx_gfx_map_fail"
        | "ctx_dma_fail"
        | "ctx_dma_map_fail"
        | "ctx_exhausted"
        | "ctx_list"
        | "ctx_list_retry"
        | "ctx_list_destroy_fail"
        | SUBMIT_LIVE => &[Map("1"), Unmap("1")],
        n if n.starts_with("fence_") => &[Map("1"), Unmap("1")],
        CS_RING | CS_BOS | CS_FLUSH | SUBMIT_SYNC => &[
            Map("1"),
            Map("2"),
            Map("3"),
            Unmap("1"),
            Unmap("2"),
            Unmap("3"),
        ],
        SUBMIT_CAPACITY | SUBMIT_UPDATE_FAIL | CS_SUBMIT_FAIL => {
            &[Map("1"), Map("2"), Unmap("1"), Unmap("2")]
        }
        CS_CREATE_RETRY => &[Map("1"), FAIL, Map("2"), Unmap("1"), Unmap("2")],
        CS_DMA_RETRY => &[
            Map("1"),
            Map("2"),
            FAIL,
            FAIL,
            Map("3"),
            Unmap("1"),
            Unmap("2"),
            Unmap("3"),
        ],
        _ => &[],
    }
}

fn uses_context(name: &str) -> bool {
    name.starts_with("ctx_")
        || name.starts_with("cs_")
        || name.starts_with("fence_")
        || matches!(
            name,
            SUBMIT_LIVE | SUBMIT_SYNC | SUBMIT_CAPACITY | SUBMIT_UPDATE_FAIL | LAST_SUBMIT
        )
}

const GFX: u64 = 0x1_0106_0000;
const DMA: u64 = 0x1_0109_0000;
const BASE: u64 = 1 << 32;
const SIZE: u64 = 196_608;
const FIRST_CS_SEQ: u64 = 0x1_0000_0011;

fn check_ctx_inputs(record: &str, name: &str) -> Result<(), String> {
    let expected: &[u64] = match name {
        LAST_SUBMIT => &[GFX, DMA, BASE, BASE + SIZE],
        "ctx_lifetime" => &[
            BASE,
            BASE + SIZE,
            GFX,
            DMA,
            BASE + 2 * SIZE,
            BASE + 3 * SIZE,
            GFX,
            DMA,
        ],
        "ctx_exhausted" => &[0],
        "ctx_gfx_map_fail" | "ctx_dma_fail" => &[GFX],
        "ctx_alloc_fail" | "ctx_fence_fail" | "ctx_mmap_fail" | "ctx_cpu_fail" | "ctx_gfx_fail" => {
            &[]
        }
        _ => &[GFX, DMA],
    };
    let mut addresses = Vec::new();
    for line in record.lines().filter(|line| line.starts_with("ioctl VA ")) {
        if token(line, "op=")? == "1" {
            let va = token(line, "va=")?;
            addresses.push(va.parse::<u64>().map_err(|err| format!("VA {va}: {err}"))?);
        }
    }
    if addresses != expected {
        return Err(format!("ring VAs {addresses:#x?}, expected {expected:#x?}"));
    }
    if matches!(name, FENCE_WAIT | LAST_SUBMIT) {
        check_fence_waits(record, name)?;
    }
    let submissions = match name {
        CS_FLUSH | SUBMIT_UPDATE_FAIL | CS_SUBMIT_FAIL => 3,
        SUBMIT_SYNC => 6,
        LAST_SUBMIT => 5,
        SUBMIT_CAPACITY => 1,
        _ => return check_ctx_lists(record, name),
    };
    check_submissions(record, name, submissions)
}

fn check_fence_waits(record: &str, name: &str) -> Result<(), String> {
    const DONE: &str = "status=0 ret=0 errno=0";
    const BUSY: &str = "status=1 ret=0 errno=0";
    let cases: &[(u64, u64, u32, u32, &str)] = if name == LAST_SUBMIT {
        const SEQ: u64 = FIRST_CS_SEQ;
        &[
            (SEQ, u64::MAX, 0, 71, DONE),
            (SEQ - 1, u64::MAX, 2, 72, BUSY),
            (SEQ - 1, u64::MAX, 2, 72, DONE),
            (SEQ - 1, u64::MAX, 2, 72, DONE),
            (SEQ + 1, u64::MAX, 0, 71, DONE),
        ]
    } else {
        const SEQ: u64 = 0x1_0000_0077_u64;
        &[
            (SEQ, 45_000_000_123, 0, 71, DONE),
            (SEQ, 0x2_0000_0022, 2, 71, BUSY),
            (SEQ, 0x3_0000_0033, 2, 71, "ret=-1 errno=5"),
            (SEQ, u64::MAX, 2, 71, DONE),
            (SEQ, 1, 2, 71, DONE),
        ]
    };
    let expected: Vec<_> = cases.iter().map(|(seq, timeout, ip, ctx, result)| {
        format!(
            "ioctl WAIT_CS fd=dup handle={seq} timeout={timeout} ip={ip} instance=0 ring=0 ctx={ctx} {result}"
        )
    }).collect();
    let waits: Vec<_> = record
        .lines()
        .filter(|line| line.starts_with("ioctl WAIT_CS "))
        .collect();
    if waits != expected {
        return Err(format!(
            "expected WAIT_CS records {expected:?}, got {waits:?}"
        ));
    }
    Ok(())
}

fn check_submissions(record: &str, name: &str, submissions: usize) -> Result<(), String> {
    const FENCE: u32 = FIRST_BO;
    const OK: &str = " ret=0 errno=0";
    const FAIL: &str = " ret=-1 errno=5";
    let alloc = record
        .lines()
        .find(|line| line.starts_with("ioctl CTX fd=dup op=1 "))
        .ok_or("missing CTX allocation")?;
    let first_ctx = token(alloc, "out=")?;
    let mut calls = record
        .lines()
        .filter(|line| line.starts_with("ioctl BO_LIST ") || line.starts_with("ioctl CS "));
    let mut check = |expected: &str| {
        let actual = calls.next().ok_or_else(|| format!("missing {expected}"))?;
        if actual != expected {
            return Err(format!("expected {expected}, got {actual}"));
        }
        Ok(())
    };
    let mut seq = FIRST_CS_SEQ;
    for i in 0..submissions {
        let (ctx, list_id, fence) = match (name, i) {
            (LAST_SUBMIT, 1) => ("72", 302, FENCE + 3),
            (LAST_SUBMIT, _) => ("71", 301, FENCE),
            _ => (first_ctx, 301, FENCE),
        };
        let mut handles = vec![fence + 1, fence + 2, fence];
        match (name, i) {
            (CS_FLUSH, _) => handles.extend([75, 74]),
            (SUBMIT_SYNC, 0 | 2 | 5) => handles.extend([72, 73]),
            (SUBMIT_SYNC, _) => handles.push(72),
            (SUBMIT_CAPACITY, _) => handles.extend(1000..1096),
            _ => {}
        }
        let entries = handles
            .iter()
            .map(|handle| format!("{handle}:0"))
            .collect::<Vec<_>>();
        let (op, handle) = if i == 0 || (name == LAST_SUBMIT && i == 1) {
            (0, 0)
        } else {
            (2, list_id)
        };
        let list = format!(
            "ioctl BO_LIST fd=dup op={op} handle={handle} count={} size=8 ptr=1 entries={}",
            entries.len(),
            entries.join(",")
        );
        if name == SUBMIT_UPDATE_FAIL && i == 1 {
            check(&format!("{list}{FAIL}"))?;
            continue;
        }
        check(&format!("{list} out={list_id}{OK}"))?;
        let (va, ip) = match (name, i) {
            (CS_FLUSH, 2) | (SUBMIT_SYNC, 5) => (DMA, 2),
            (LAST_SUBMIT, 1) => (BASE + SIZE, 2),
            _ => (GFX, 0),
        };
        let (flags, offset, bytes) = match name {
            CS_FLUSH => (3, 32, if i == 0 { 16 } else { 8 }),
            SUBMIT_SYNC if va == DMA => (0, 16, 64),
            SUBMIT_SYNC => (0, 0, 32),
            LAST_SUBMIT if ip == 2 => (0, 16, 8),
            _ => (0, 0, 8),
        };
        let (n, sync) = match (name, i) {
            (SUBMIT_SYNC, 1) => (4, " in=4:2:101,102 out_sync=5:3:201,202,203"),
            (SUBMIT_SYNC, 2) => (3, " in=4:2:101,102"),
            (SUBMIT_SYNC, 3) => (3, " out_sync=5:3:201,202,203"),
            _ => (2, ""),
        };
        let cs = format!(
            "ioctl CS fd=dup ctx={ctx} list={list_id} n={n} pad=0 ib=1:8:0:{flags}:{va}:{bytes}:{ip}:0:0 \
             fence=2:2:{fence}:{offset}{sync}"
        );
        match (name, i) {
            (CS_SUBMIT_FAIL, 1) | (LAST_SUBMIT, 2) => check(&format!("{cs}{FAIL}"))?,
            (LAST_SUBMIT, 1) => check(&format!("{cs} seq={}{OK}", FIRST_CS_SEQ - 1))?,
            (LAST_SUBMIT, 3) => check(&format!("{cs} seq=0{OK}"))?,
            _ => {
                check(&format!("{cs} seq={seq}{OK}"))?;
                seq += 1;
            }
        }
    }
    let lists: &[u32] = if name == LAST_SUBMIT {
        &[302, 301]
    } else {
        &[301]
    };
    for handle in lists {
        check(&format!(
            "ioctl BO_LIST fd=dup op=1 handle={handle} count=0 size=8 ptr=0 entries={OK}"
        ))?;
    }
    if let Some(extra) = calls.next() {
        return Err(format!("unexpected call after BO_LIST destroy: {extra}"));
    }
    Ok(())
}

fn check_ctx_lists(record: &str, name: &str) -> Result<(), String> {
    let expected: &[&str] = match name {
        "ctx_lifetime" => &["0", "0", "1", "1"],
        "ctx_list_retry" => &["0", "0", "1"],
        "ctx_list" | "ctx_list_destroy_fail" => &["0", "1"],
        _ => &[],
    };
    let mut lists = Vec::new();
    let mut ops = Vec::new();
    let mut bos = Vec::new();
    for line in record.lines() {
        if line.starts_with("ioctl CREATE ") && token(line, "ret=")? == "0" {
            bos.push(token(line, "handle=")?);
        }
        if !line.starts_with("ioctl BO_LIST ") {
            continue;
        }
        let op = token(line, "op=")?;
        ops.push(op);
        if op == "1" {
            if lists.pop() != Some(token(line, "handle=")?) {
                return Err(format!("unexpected BO_LIST destroy: {line}"));
            }
            continue;
        }
        let count = if name == "ctx_list" { 35 } else { 3 };
        let Some([fence, gfx, dma, globals @ ..]) = bos.get(..count) else {
            return Err(format!("missing BOs for {line}"));
        };
        let entries = [gfx, dma, fence]
            .into_iter()
            .chain(globals)
            .map(|handle| format!("{handle}:0"))
            .collect::<Vec<_>>();
        if token(line, "count=")?.parse::<usize>() != Ok(count)
            || token(line, "entries=")? != entries.join(",")
        {
            return Err(format!("expected entries {entries:?}, got {line}"));
        }
        if token(line, "ret=")? == "0" {
            lists.push(token(line, "out=")?);
            bos.drain(..count);
        }
    }
    if ops != expected || !lists.is_empty() {
        return Err(format!(
            "BO_LIST ops {ops:?}, expected {expected:?}, live {lists:?}"
        ));
    }
    Ok(())
}

/// Fails unless a record matches its scenario's reach and value expectations.
fn check_reach(record: &str, scenario: &Scenario) -> Result<(), String> {
    let mut ioctl_lines = 0;
    let mut failed = Vec::new();
    let mut observations = Vec::new();
    let expected_maps = expected_map_events(scenario.name);
    let mut maps = Vec::new();
    for line in record.lines() {
        if line.starts_with("ioctl ") {
            if expected_maps.contains(&MapEvent::Close) && line.starts_with("ioctl CLOSE ") {
                maps.push(MapEvent::Close);
            } else if scenario.name == VA_DROP
                && line.starts_with("ioctl VA ")
                && token(line, "op=")? == "2"
            {
                maps.push(MapEvent::VaUnmap);
            }
            let positive = scenario.name == POSITIVE_DEV_SCENARIO && ioctl_lines == 1;
            match (token(line, "ret=")?, token(line, "errno=")?, positive) {
                ("1", "0", true) | ("0", "0", false) => {}
                ("-1", errno, false) => {
                    let errno = errno
                        .parse::<i32>()
                        .map_err(|err| format!("record line {line:?}: {err}"))?;
                    failed.push((ioctl_lines, errno));
                }
                _ => return Err(format!("unexpected ioctl result in {line:?}")),
            }
            ioctl_lines += 1;
        } else if line.starts_with("mmap ") {
            let offset = token(line, "offset=")?;
            if !offset.parse::<u64>().is_ok_and(|n| n > u64::from(u32::MAX)) {
                return Err(format!("expected a wide mmap offset in {line:?}"));
            }
            let id = token(line, "id=")?;
            let errno = if id == "0" { "12" } else { "0" };
            if token(line, "errno=")? != errno {
                return Err(format!("expected errno={errno} in {line:?}"));
            }
            maps.push(MapEvent::Map(id));
        } else if line.starts_with("munmap ") {
            maps.push(MapEvent::Unmap(token(line, "id=")?));
        } else if let Some(observation) = line.strip_prefix("obs ") {
            observations.push(observation.split_whitespace().next().unwrap_or_default());
        } else {
            return Err(format!("unknown record line {line:?}"));
        }
    }
    if maps != expected_maps {
        return Err(format!("map events {maps:?}, expected {expected_maps:?}"));
    }
    if ioctl_lines != scenario.ioctl_lines {
        return Err(format!(
            "{ioctl_lines} ioctl lines, expected {}",
            scenario.ioctl_lines
        ));
    }
    let expected = expected_observations(scenario);
    if observations != expected {
        return Err(format!(
            "observation names {observations:?}, expected {expected:?}"
        ));
    }
    if failed != scenario.failed_lines {
        return Err(format!(
            "failed ioctl lines {failed:?}, expected {:?}",
            scenario.failed_lines
        ));
    }
    let values = observation_values(record);
    check_bo_inputs(record, scenario, &values)?;
    if uses_context(scenario.name) {
        check_ctx_inputs(record, scenario.name)?;
    }
    if scenario.name == EQUAL_MAX_SCENARIO {
        let offset = observation(&values, "info_virtual_address_offset")?;
        let max = observation(&values, "info_virtual_address_max")?;
        if offset != max {
            return Err(format!("VA max {max} differs from offset {offset}"));
        }
    }
    let fd_observations: Vec<&str> = if scenario.creates_winsys {
        [WS_CREATE_OBSERVATIONS, WS_DESTROY_OBSERVATIONS].concat()
    } else {
        Vec::new()
    };
    for (names, expect_zero) in [
        (scenario.expect_zero, true),
        (scenario.expect_nonzero, false),
        (fd_observations.as_slice(), false),
    ] {
        for &name in names {
            let value = observation(&values, name)?;
            if (value == "0x0") != expect_zero {
                let expected = if expect_zero { "0" } else { "non-zero" };
                return Err(format!("{name} is {value}, expected {expected}"));
            }
        }
    }
    Ok(())
}

fn check_output(c: &Record, scenario: &Scenario) -> Result<(), String> {
    const TRACE: &[u8] = b"[lg1xx-reject] va-unmap-failed:";
    check_prime(c, scenario.name)?;
    if scenario.creates_winsys && !c.stdout.windows(DEV_INFO.len()).any(|s| s == DEV_INFO) {
        return Err("missing DEV_INFO VA on C stdout".to_owned());
    }
    let expected = usize::from(matches!(scenario.name, VA_FREE_TRACE | VA_KEEP_TRACE));
    let count = c
        .stderr
        .windows(TRACE.len())
        .filter(|&s| s == TRACE)
        .count();
    if count != expected {
        return Err(format!(
            "{count} va-unmap-failed traces on C stderr, expected {expected}"
        ));
    }
    if uses_context(scenario.name) {
        let rings = match scenario.name {
            "ctx_lifetime" => 4,
            LAST_SUBMIT => 2,
            "ctx_free_fail" | "ctx_list" | "ctx_list_retry" | "ctx_list_destroy_fail" => 1,
            name => usize::from(!name.starts_with("ctx_")),
        };
        let stderr = String::from_utf8_lossy(&c.stderr);
        let alloc_fail = usize::from(scenario.name == "ctx_alloc_fail");
        let list_fail = usize::from(scenario.name == "ctx_list_retry");
        let traced = usize::from(scenario.name == FENCE_WAIT);
        let map_fail = match scenario.name {
            CS_DMA_RETRY => 2,
            "ctx_cpu_fail" | "ctx_mmap_fail" | CS_CREATE_RETRY | SUBMIT_LIVE => 1,
            _ => 0,
        };
        for (tag, wanted) in [
            (" ring: gfx=", rings),
            ("S4 bo map FAILED", map_fail),
            ("lg1xx: CTX(ALLOC) failed:", alloc_fail),
            ("lg1xx: ctx BO_LIST(CREATE) failed:", list_fail),
            ("lg1xx: WAIT_CS failed:", traced),
            ("[wait-trace] WAIT_CS call=", 7 * traced),
            (
                "[wait-trace] SUMMARY WAIT_CS total_calls=7 total_ms=0 timeout_count=2",
                traced,
            ),
            (
                "lg1xx: ctx BO_LIST(UPDATE) failed:",
                usize::from(scenario.name == SUBMIT_UPDATE_FAIL),
            ),
            (
                "lg1xx: CS failed:",
                usize::from(matches!(scenario.name, CS_SUBMIT_FAIL | LAST_SUBMIT)),
            ),
        ] {
            let seen = stderr.matches(tag).count();
            if seen != wanted {
                return Err(format!(
                    "{seen} occurrences of {tag:?} on C stderr, expected {wanted}"
                ));
            }
        }
    }
    Ok(())
}

fn prime_pair_handle(name: &str) -> Option<u32> {
    match name {
        PRIME_REPEAT | PRIME_WRAP | PRIME_DUP => Some(IMPORTED),
        PRIME_SELF => Some(FIRST_BO),
        _ => None,
    }
}

fn prime_close(handle: u32) -> String {
    format!("ioctl CLOSE fd=dup handle={handle} pad=0")
}

fn check_prime(c: &Record, name: &str) -> Result<(), String> {
    const OFFSET: u64 = 0x1_0001_0000 + 63 * 0x0100_0000;
    const OK: &str = "ret=0 errno=0";
    const FAIL: &str = "ret=-1 errno=5";
    let import =
        |fd, result: &str| format!("ioctl PRIME_IN fd=dup handle=0 flags=0 prime_fd={fd} {result}");
    let imported = |fd| import(fd, &format!("out={IMPORTED} {OK}"));
    let export = |handle: u32, result: &str| {
        format!("ioctl PRIME_OUT fd=dup handle={handle} flags=524288 prime_fd=0 {result}")
    };
    let query = |handle: u32, result: &str| {
        format!("ioctl GEM_OP fd=dup handle={handle} op=0 ptr=1 {result}")
    };
    let info = |handle, size: u64, alignment: u64| {
        query(
            handle,
            &format!("size={size} alignment={alignment} domains=4294967298 flags=8589934596 {OK}"),
        )
    };
    let mmap = |offset: u64, result: &str| {
        format!("ioctl MMAP fd=dup handle={IMPORTED} pad=0 offset={offset} {result}")
    };
    let close = |handle| format!("{} {OK}", prime_close(handle));
    let mut expected = match name {
        PRIME_REPEAT | PRIME_WRAP | PRIME_DUP => {
            let mut calls = vec![imported(903), info(IMPORTED, 65_536, 16_384)];
            if name != PRIME_WRAP {
                calls.extend_from_within(..);
            }
            calls
        }
        PRIME_SELF => vec![
            format!(
                "ioctl CREATE fd=dup size=65536 alignment=16384 domains=4 domain_flags=0 \
                 handle={FIRST_BO} {OK}"
            ),
            export(FIRST_BO, &format!("out=901 {OK}")),
            import(901, &format!("out={FIRST_BO} {OK}")),
            query(
                FIRST_BO,
                &format!("size=65536 alignment=16384 domains=4 flags=0 {OK}"),
            ),
        ],
        PRIME_IO => vec![
            imported(904),
            info(IMPORTED, 0x3_0001_0000, 16_384),
            info(IMPORTED, 0x3_0001_0000, 16_384),
            export(IMPORTED, &format!("out=901 {OK}")),
            close(IMPORTED),
        ],
        PRIME_IMPORT_FAIL => vec![import(-1, "ret=-1 errno=9")],
        PRIME_EXPORT_FAIL => vec![export(77, FAIL), close(77)],
        PRIME_INFO => vec![
            info(77, 0x1_0000_4000, 0x2_0000_0000),
            query(77, FAIL),
            close(77),
        ],
        PRIME_BACKFILL_FAIL => vec![imported(903), query(IMPORTED, FAIL), close(IMPORTED)],
        PRIME_PROBE => vec![
            imported(0),
            info(IMPORTED, 65_536, 16_384),
            mmap(OFFSET, OK),
            mmap(OFFSET, OK),
            close(IMPORTED),
        ],
        PRIME_PROBE_FAIL => vec![
            imported(903),
            info(IMPORTED, 65_536, 16_384),
            mmap(0, FAIL),
            close(IMPORTED),
        ],
        PRIME_ZERO => {
            let invalid = mmap(0, "ret=-1 errno=22");
            let attempts = format!(
                "{invalid}\nobs handle {IMPORTED:#x}\nobs empty 0x1\n\
                 {invalid}\nobs cached_failed 0x1\n{invalid}\nobs fresh_failed 0x1\n"
            );
            if !c.text.contains(&attempts) {
                return Err(format!("expected C map sequence {attempts:?}"));
            }
            vec![
                imported(905),
                info(IMPORTED, 0, 16_384),
                invalid.clone(),
                invalid.clone(),
                invalid,
                close(IMPORTED),
            ]
        }
        _ => return Ok(()),
    };
    if let Some(handle) = prime_pair_handle(name) {
        expected.push(close(handle));
        expected.push(format!("{} ret=-1 errno=2", prime_close(handle)));
    }
    check_prime_output(c, name, &expected)
}

fn check_prime_output(c: &Record, name: &str, expected: &[String]) -> Result<(), String> {
    let mut calls = c.text.lines().filter(|line| line.starts_with("ioctl "));
    let devices = if name == PRIME_DUP { 2 } else { 1 };
    for _ in 0..devices * CREATE_DESTROY.ioctl_lines {
        let next = calls.next();
        if !next.is_some_and(|line| line.starts_with("ioctl INFO ")) {
            return Err("missing INFO before PRIME calls".to_owned());
        }
    }
    let actual: Vec<_> = calls.collect();
    if actual != expected {
        return Err(format!("expected PRIME calls {expected:?}, got {actual:?}"));
    }
    if name == PRIME_ZERO {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&c.stderr);
    let probe = format!("S4 imported BO handle={IMPORTED} CPU map probe OK");
    let failed = format!("S4 imported BO handle={IMPORTED} has NO CPU mapping");
    for (tag, wanted) in [
        ("PRIME_HANDLE_TO_FD failed:", PRIME_EXPORT_FAIL),
        (probe.as_str(), PRIME_PROBE),
        ("GEM_MMAP(fresh) failed:", PRIME_PROBE_FAIL),
        (failed.as_str(), PRIME_PROBE_FAIL),
    ] {
        let seen = stderr.matches(tag).count();
        let count = usize::from(name == wanted);
        if seen != count {
            return Err(format!(
                "saw {tag:?} {seen} times on C stderr, expected {count}"
            ));
        }
    }
    Ok(())
}

fn sync_calls(name: &str) -> Vec<String> {
    const OK: &str = "ret=0 errno=0";
    const FAIL: &str = "ret=-1 errno=5";
    let create =
        |flags, result: &str| format!("ioctl SYNC_CREATE fd=dup handle=0 flags={flags} {result}");
    let signalled = |handle| create(1, &format!("out={handle} {OK}"));
    let destroy =
        |handle, result: &str| format!("ioctl SYNC_DESTROY fd=dup handle={handle} pad=0 {result}");
    let export = |handle, result: &str| {
        format!("ioctl SYNC_EXPORT fd=dup size=16 handle={handle} flags=1 sync_fd=0 pad=0 {result}")
    };
    let file = |handle, fd| export(handle, &format!("out={fd} {OK}"));
    let import = |fd, result: &str| {
        format!("ioctl SYNC_IMPORT fd=dup size=16 handle=0 flags=1 sync_fd={fd} pad=0 {result}")
    };
    let fence = |what, result: &str| {
        format!(
            "ioctl FENCE_EXPORT fd=dup ctx=71 ip=2 instance=0 ring=0 seq=4294967433 what={what} pad=0 {result}"
        )
    };
    match name {
        SYNC_BINARY => vec![
            create(0, &format!("out=501 {OK}")),
            destroy(501, OK),
            signalled(502),
            file(502, 601),
            destroy(502, OK),
            import(601, "ret=-1 errno=2"),
            signalled(503),
            file(503, 602),
            destroy(503, OK),
        ],
        SYNC_SYNTHETIC => vec![import(0, &format!("out=701 {OK}")), destroy(701, OK)],
        SYNC_CREATE_FAIL | FENCE_ZERO_CREATE_FAIL => vec![create(1, FAIL)],
        SYNC_EXPORT_FAIL | FENCE_ZERO_FAIL => {
            vec![signalled(501), export(501, FAIL), destroy(501, OK)]
        }
        SYNC_DESTROY_FAIL => vec![signalled(501), file(501, 601), destroy(501, FAIL)],
        SYNC_IMPORT_INVALID => vec![import(604, "ret=-1 errno=22")],
        FENCE_ZERO => vec![
            signalled(501),
            file(501, 601),
            destroy(501, OK),
            signalled(502),
            destroy(502, OK),
            signalled(503),
            file(503, 602),
            destroy(503, OK),
        ],
        FENCE_EXPORTS => vec![
            fence(2, &format!("out=803 {OK}")),
            fence(0, &format!("out=801 {OK}")),
            fence(1, &format!("out=802 {OK}")),
            destroy(801, OK),
        ],
        FENCE_FILE_FAIL => vec![fence(2, FAIL)],
        FENCE_OBJ_FAIL => vec![fence(0, FAIL)],
        FENCE_FD_FAIL => vec![fence(1, FAIL)],
        _ => vec![],
    }
}

fn expected_record<'a>(c: &'a Record, name: &str) -> Result<Cow<'a, str>, String> {
    if let Some(handle) = prime_pair_handle(name) {
        let close = prime_close(handle);
        let success = format!("{close} ret=0 errno=0\n");
        let survivor = format!("obs survivor {handle:#x}\n");
        let pair = "obs paired 0x1\n";
        let tail = format!("{pair}{success}{survivor}{close} ret=-1 errno=2\n");
        let (before, after) = c
            .text
            .split_once(&tail)
            .ok_or_else(|| format!("expected C close sequence {tail:?}"))?;
        return Ok(Cow::Owned(format!(
            "{before}{pair}{survivor}{success}{after}"
        )));
    }
    if name == PRIME_ZERO {
        let expected = c
            .text
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("ioctl MMAP "))
            .collect();
        return Ok(Cow::Owned(expected));
    }
    let calls = sync_calls(name);
    if calls.is_empty() {
        return Ok(Cow::Borrowed(&c.text));
    }
    let stderr = String::from_utf8_lossy(&c.stderr);
    for (tag, wanted) in [
        (
            "SYNCOBJ_CREATE",
            matches!(name, SYNC_CREATE_FAIL | FENCE_ZERO_CREATE_FAIL),
        ),
        (
            "SYNCOBJ_FD_TO_HANDLE",
            matches!(name, SYNC_BINARY | SYNC_IMPORT_INVALID),
        ),
        (
            "SYNCOBJ_HANDLE_TO_FD",
            matches!(name, SYNC_EXPORT_FAIL | FENCE_ZERO_FAIL),
        ),
        ("FENCE_TO_HANDLE(GET_SYNC_FILE_FD)", name == FENCE_FILE_FAIL),
        ("FENCE_TO_HANDLE(GET_SYNCOBJ)", name == FENCE_OBJ_FAIL),
        ("FENCE_TO_HANDLE(GET_SYNCOBJ_FD)", name == FENCE_FD_FAIL),
    ] {
        let seen = stderr.matches(&format!("lg1xx: {tag} failed:")).count();
        if seen != usize::from(wanted) {
            return Err(format!(
                "{seen} {tag} errors on C stderr, expected {}",
                usize::from(wanted)
            ));
        }
    }
    let mut expected = String::new();
    let mut calls = calls.iter();
    for line in c.text.split_inclusive('\n') {
        if line.starts_with("ioctl SYNC_") || line.starts_with("ioctl FENCE_EXPORT ") {
            let call = calls
                .next()
                .ok_or_else(|| format!("unexpected C call {line:?}"))?;
            if line.strip_suffix('\n') != Some(call.as_str()) {
                return Err(format!("expected C call {call:?}, got {line:?}"));
            }
            if let Some((prefix, rest)) = call.split_once(" size=16 ") {
                expected.push_str(prefix);
                expected.push_str(" size=24 point=0 ");
                expected.push_str(rest);
                expected.push('\n');
                continue;
            }
        }
        expected.push_str(line);
    }
    if let Some(missing) = calls.next() {
        return Err(format!("missing C call {missing:?}"));
    }
    Ok(Cow::Owned(expected))
}

fn zero_map_stderr(c: &Record) -> Result<Vec<u8>, String> {
    let fresh = "lg1xx: GEM_MMAP(fresh) failed: Invalid argument\n";
    let probe = format!(
        "lg1xx: S4 imported BO handle={IMPORTED} has NO CPU mapping (GEM_MMAP/mmap failed)\n"
    );
    let expected = format!(
        "{fresh}{probe}lg1xx: S4 bo map FAILED after 1 attempt(s): handle={IMPORTED} size=0x0 \
         errno=22 (Invalid argument); self-check: caller must not use this BO without a \
         valid CPU mapping\n{fresh}"
    );
    if c.stderr != expected.as_bytes() {
        return Err(format!(
            "expected C stderr {expected:?}, got {:?}",
            String::from_utf8_lossy(&c.stderr)
        ));
    }
    Ok(probe.into_bytes())
}

/// Checks the C scenario's reach and compares the records and both output streams.
fn compare_records(
    target: Target,
    scenario: &Scenario,
    c: &Record,
    rust: &Record,
    binary: &str,
) -> Result<(), Box<dyn Error>> {
    check_reach(&c.text, scenario).map_err(|err| {
        format!(
            "{} on {}: {} fails the reach check: {err}",
            scenario.name,
            target.name(),
            c.path.display()
        )
    })?;
    check_output(c, scenario)
        .map_err(|err| format!("{} on {}: {err}", scenario.name, target.name()))?;
    let expected = expected_record(c, scenario.name)
        .map_err(|err| format!("{} on {}: {err}", scenario.name, target.name()))?;
    let skew = expected.as_ref() != c.text;
    let label = if skew { "expected Rust" } else { "C" };
    if let Some(difference) = first_difference(&expected, &rust.text) {
        return Err(format!(
            "{} on {}: the records differ at line {}: {label} {:?}, Rust {:?}",
            scenario.name,
            target.name(),
            difference.line + 1,
            difference.left,
            difference.right
        )
        .into());
    }
    if expected.as_ref() != rust.text {
        return Err(format!(
            "{} on {}: record line endings differ",
            scenario.name,
            target.name()
        )
        .into());
    }
    let (stderr, stderr_label) = if scenario.name == PRIME_ZERO {
        let probe = zero_map_stderr(c)
            .map_err(|err| format!("{} on {}: {err}", scenario.name, target.name()))?;
        (Cow::Owned(probe), "expected Rust")
    } else {
        (Cow::Borrowed(c.stderr.as_slice()), "C")
    };
    for (stream, left, right, source) in [
        ("stdout", c.stdout.as_slice(), &rust.stdout, "C"),
        ("stderr", stderr.as_ref(), &rust.stderr, stderr_label),
    ] {
        if left != right.as_slice() {
            return Err(format!(
                "{} on {}: {stream} differs: {source} {:?}, Rust {:?}",
                scenario.name,
                target.name(),
                String::from_utf8_lossy(left),
                String::from_utf8_lossy(right)
            )
            .into());
        }
    }
    let note = if scenario.name == PRIME_ZERO {
        " with expected early rejection of zero-size maps"
    } else if prime_pair_handle(scenario.name).is_some() {
        " with one GEM_CLOSE after the last wrapper"
    } else if skew {
        " with expected syncobj size and point"
    } else {
        ""
    };
    eprintln!(
        "  {} on {} with {binary}: records match{note}",
        scenario.name,
        target.name()
    );
    Ok(())
}

/// True when a record line is the observation `name`.
fn is_observation(line: Option<&str>, name: &str) -> bool {
    line.and_then(|line| line.strip_prefix("obs "))
        .and_then(|rest| rest.split_whitespace().next())
        == Some(name)
}

/// Fails unless the negative record differs from the C record first at the expected observation.
fn check_negative(target: Target, c: &Record, neg: &Record) -> Result<(), Box<dyn Error>> {
    match first_difference(&c.text, &neg.text) {
        Some(difference)
            if is_observation(difference.left, NEG_FIRST_DIFFERENCE)
                && is_observation(difference.right, NEG_FIRST_DIFFERENCE) =>
        {
            eprintln!(
                "  negative control on {}: differs at {NEG_FIRST_DIFFERENCE} as designed",
                target.name()
            );
            Ok(())
        }
        Some(difference) => Err(format!(
            "negative control on {}: first difference at line {} (C {:?}, neg {:?}), \
             not at the {NEG_FIRST_DIFFERENCE} observation",
            target.name(),
            difference.line + 1,
            difference.left,
            difference.right
        )
        .into()),
        None => Err(format!(
            "negative control on {}: the {RUST_NEG_BINARY} record matches the C record",
            target.name()
        )
        .into()),
    }
}

/// Returns the observation names and values of a record.
fn observation_values(record: &str) -> Vec<(&str, &str)> {
    record
        .lines()
        .filter_map(|line| line.strip_prefix("obs "))
        .filter_map(|rest| rest.split_once(' '))
        .collect()
}

fn observation<'a>(values: &[(&str, &'a str)], name: &str) -> Result<&'a str, String> {
    values
        .iter()
        .find(|(observed, _)| *observed == name)
        .map(|(_, value)| *value)
        .ok_or_else(|| format!("no {name} observation for its value expectation"))
}

/// Fails when a device-info field reads the same with every INFO answered as with every INFO failed.
fn check_answers_differ_from_fallbacks(
    target: Target,
    answered: &Record,
    fallback: &Record,
) -> Result<(), Box<dyn Error>> {
    let fallback_values = observation_values(&fallback.text);
    for (name, value) in observation_values(&answered.text) {
        if !name.starts_with("info_") {
            continue;
        }
        let fallback_value = observation(&fallback_values, name)
            .map_err(|err| format!("{} on {}: {err}", fallback.path.display(), target.name()))?;
        if value == fallback_value {
            return Err(format!(
                "{name} on {}: the {ANSWERED_SCENARIO} answer {value} equals the \
                 {FALLBACK_SCENARIO} fallback or default {fallback_value}",
                target.name()
            )
            .into());
        }
    }
    Ok(())
}

fn check_generated_records(
    paths: &Paths,
    target: Target,
    flags: &[String],
    work: &Path,
    source: &Path,
) -> Result<(), Box<dyn Error>> {
    const EXPECTED: &str = "winsys-records: 300 lines\n";
    let dir = work.join(target.name());
    let object = dir.join("obj/winsys_records.o");
    let binary = dir.join("bin/winsys-records");
    let cc = target.cc(paths);
    compile(
        paths,
        target,
        &harness_flags(flags),
        NO_EXTRA_FLAGS,
        source,
        &object,
    )?;
    let mut link = Command::new(cc);
    link.arg("-pthread").arg(object).arg("-o").arg(&binary);
    capture_stdout(link)?;
    let stdout = capture_stdout(target.run_command(&binary, paths))?;
    if stdout != EXPECTED.as_bytes() {
        let actual = String::from_utf8_lossy(&stdout);
        return Err(format!("expected {EXPECTED:?}, got {actual:?}").into());
    }
    eprint!("  {}: {EXPECTED}", target.name());
    Ok(())
}

/// Builds, runs and compares every scenario on one target, then the negative control.
fn run_target(
    paths: &Paths,
    target: Target,
    flags: &[String],
    work: &Path,
    sources: &Path,
) -> Result<(), Box<dyn Error>> {
    let binaries = build_binaries(paths, target, flags, work, sources)?;
    let source = sources.join("winsys_records.c");
    check_generated_records(paths, target, flags, work, &source)
        .map_err(|err| format!("{} on {}: {err}", source.display(), target.name()))?;
    check_side(paths, target, &binaries.c, C_SIDE_SYMBOL, RUST_SIDE_SYMBOL)?;
    let mut candidates = vec![(RUST_BINARY, &binaries.rust)];
    if matches!(target, Target::LoongArch) {
        gallium::run(paths, flags, work, sources)?;
        let mesa = binaries
            .mesa
            .as_ref()
            .ok_or_else(|| format!("missing {MESA_BINARY}"))?;
        if mesa == &binaries.rust {
            return Err(format!("{MESA_BINARY} shares a path with {RUST_BINARY}").into());
        }
        candidates.push((MESA_BINARY, mesa));
    }
    for &(_, binary) in &candidates {
        check_side(paths, target, binary, RUST_SIDE_SYMBOL, C_SIDE_SYMBOL)?;
    }
    check_side(
        paths,
        target,
        &binaries.rust_neg,
        RUST_SIDE_SYMBOL,
        C_SIDE_SYMBOL,
    )?;
    let mut c_records = Vec::new();
    for scenario in SCENARIOS {
        let c = run_scenario(paths, target, work, &binaries.c, scenario)?;
        for &(name, binary) in &candidates {
            let rust = run_scenario(paths, target, work, binary, scenario)?;
            compare_records(target, scenario, &c, &rust, name)
                .map_err(|err| format!("{name}: {err}"))?;
        }
        c_records.push((scenario.name, c));
    }
    let c_record = |name: &str| {
        c_records
            .iter()
            .find(|(scenario, _)| *scenario == name)
            .map(|(_, record)| record)
            .ok_or_else(|| format!("no {name} scenario on {}", target.name()))
    };
    let fallback = c_record(FALLBACK_SCENARIO)?;
    check_answers_differ_from_fallbacks(target, c_record(ANSWERED_SCENARIO)?, fallback)?;
    let defaults = observation_values(&fallback.text);
    let answered = observation_values(&c_record(ANSWERED_SCENARIO)?.text);
    let check_fields =
        |scenario, reference: &[(&str, &str)], names: &[&str]| -> Result<(), String> {
            let values = observation_values(&c_record(scenario)?.text);
            for &name in names {
                let value = observation(&values, name)?;
                let expected = observation(reference, name)?;
                if value != expected {
                    return Err(format!(
                        "{scenario} on {}: {name} is {value}, expected {expected}",
                        target.name()
                    ));
                }
            }
            Ok(())
        };
    check_fields(
        ZERO_FIELDS_SCENARIO,
        &defaults,
        &[
            "info_virtual_address_offset",
            "info_virtual_address_alignment",
            "info_wave_front_size",
            "info_num_shader_visible_vgprs",
            "info_high_va_offset",
            "info_high_va_max",
            "info_gfx_ib_start_alignment",
            "info_gfx_ib_size_alignment",
            "info_gfx_available_rings",
        ],
    )?;
    check_fields(ZERO_VGPRS_SCENARIO, &answered, &["info_wave_front_size"])?;
    check_fields(
        ZERO_VGPRS_SCENARIO,
        &defaults,
        &["info_num_shader_visible_vgprs"],
    )?;
    let scenario = SCENARIOS
        .iter()
        .find(|scenario| scenario.name == NEG_SCENARIO)
        .ok_or_else(|| format!("no {NEG_SCENARIO} scenario for the negative control"))?;
    let c = c_record(NEG_SCENARIO)?;
    let neg = run_scenario(paths, target, work, &binaries.rust_neg, scenario)?;
    check_negative(target, c, &neg)?;
    if matches!(target, Target::LoongArch) {
        eprintln!(
            "winsys-difftest: {MESA_BINARY} matches {} scenarios on {}",
            SCENARIOS.len(),
            target.name()
        );
    }
    Ok(())
}

/// Writes the harness sources and runs every target in the work dir.
fn run_in(paths: &Paths, work: &Path) -> Result<(), Box<dyn Error>> {
    let sources = work.join("src");
    std::fs::create_dir_all(&sources)?;
    for (name, text) in [
        ("winsys_fake_kernel.h", FAKE_KERNEL_H),
        ("winsys_fake_kernel.c", FAKE_KERNEL_C),
        ("winsys_records.c", RECORDS_C),
        ("winsys_util_stub.c", UTIL_STUB_C),
        ("winsys_scenarios.c", SCENARIOS_C),
        ("winsys_va_threads.c", VA_THREADS_C),
        ("winsys_null_fd.c", NULL_FD_C),
        ("winsys_neg_wrap.c", NEG_WRAP_C),
    ] {
        let source = sources.join(name);
        std::fs::write(&source, text).map_err(|err| format!("{}: {err}", source.display()))?;
    }
    let common = mesa::flags(paths)?;
    for target in [Target::Host, Target::LoongArch] {
        let flags = mesa::for_target(paths, target, &common)?;
        run_target(paths, target, &flags, work, &sources)?;
    }
    Ok(())
}

/// Runs the winsys differential harness on the host and on `LoongArch`.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    device_info::check(paths)?;
    let work = paths
        .workspace
        .join(DIFFTEST_DIR)
        .join(format!("work-{}", std::process::id()));
    match run_in(paths, &work) {
        Ok(()) => {
            drop(std::fs::remove_dir_all(&work));
            eprintln!(
                "winsys-difftest: {} scenarios match on host and loongarch64",
                SCENARIOS.len()
            );
            Ok(())
        }
        Err(err) => Err(format!("{err}. The work dir is kept at {}", work.display()).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = "ioctl INFO fd=dup query=0x00 size=4 ret=0 errno=0\n\
                          obs va_0_alloc_1 0x300000000\n";

    fn scenario(
        ioctl_lines: usize,
        observations: &'static [&'static str],
        failed_lines: &'static [(usize, i32)],
    ) -> Scenario {
        Scenario {
            name: "test",
            fault: None,
            ioctl_lines,
            creates_winsys: false,
            observes_device_info: false,
            observations,
            failed_lines,
            expect_zero: &[],
            expect_nonzero: &[],
        }
    }

    #[test]
    fn null_fd_report_requires_the_winsys_null_access() {
        let report = "/src/lg1xx_winsys.c:493:13: runtime error: member access within null pointer of type 'struct lg1xx_winsys'\n";
        assert!(null_fd_report(Some(66), b"", report));
        assert!(!null_fd_report(Some(1), b"", report));
        assert!(!null_fd_report(Some(66), b"-1\n", report));
        assert!(!null_fd_report(Some(66), b"", &report.repeat(2)));
        for marker in ["lg1xx_winsys.c", "runtime error", "struct lg1xx_winsys"] {
            assert!(!null_fd_report(Some(66), b"", &report.replace(marker, "")));
        }
    }

    #[test]
    fn va_race_requires_one_race_in_the_c_manager() {
        let report = "WARNING: ThreadSanitizer: data race (pid=1)\nSUMMARY: ThreadSanitizer: data race /my src/lg1xx_vamgr.c:90:9 in lg1xx_vamgr_alloc\n";
        assert!(va_race(report));
        assert!(!va_race(&report.repeat(2)));
        for (found, other) in [
            ("lg1xx_vamgr.c", "winsys_va_threads.c"),
            ("data race (", "heap-use-after-free ("),
            ("SUMMARY", ""),
        ] {
            assert!(!va_race(&report.replace(found, other)));
        }
    }

    #[test]
    fn first_difference_passes_equal_records() {
        assert_eq!(first_difference(RECORD, RECORD), None);
    }

    #[test]
    fn first_difference_finds_a_one_byte_flip() {
        let flipped = RECORD.replace("0x300000000", "0x300000001");

        let actual = first_difference(RECORD, &flipped);

        assert_eq!(
            actual,
            Some(Difference {
                line: 1,
                left: Some("obs va_0_alloc_1 0x300000000"),
                right: Some("obs va_0_alloc_1 0x300000001"),
            })
        );
    }

    #[test]
    fn first_difference_finds_a_missing_line() {
        let shorter = "ioctl INFO fd=dup query=0x00 size=4 ret=0 errno=0\n";

        let actual = first_difference(RECORD, shorter);

        assert_eq!(
            actual,
            Some(Difference {
                line: 1,
                left: Some("obs va_0_alloc_1 0x300000000"),
                right: None,
            })
        );
    }

    #[test]
    fn parse_native_static_libs_reads_the_note() {
        let stderr = "   Compiling lg1xx-capi v0.1.0\n\
                      note: native-static-libs: -lgcc_s -lutil -lc\n\
                      \x20   Finished `dev` profile\n";

        let actual = parse_native_static_libs(stderr);

        assert_eq!(
            actual,
            Some(vec![
                "-lgcc_s".to_owned(),
                "-lutil".to_owned(),
                "-lc".to_owned()
            ])
        );
    }

    #[test]
    fn parse_native_static_libs_reports_a_missing_note() {
        assert_eq!(
            parse_native_static_libs("   Finished `dev` profile\n"),
            None
        );
    }

    #[test]
    fn pick_capi_archive_takes_the_capi_staticlib() {
        let stdout = concat!(
            r#"{"reason":"compiler-artifact","target":{"name":"rustix"},"filenames":["/t/librustix.rlib"]}"#,
            "\n",
            r#"{"reason":"build-finished","success":true}"#,
            "\n",
            r#"{"reason":"compiler-artifact","target":{"name":"lg1xx_capi"},"filenames":["/t/liblg1xx_capi.rlib","/t/liblg1xx_capi.a"]}"#,
            "\n",
        );

        let actual = pick_capi_archive(stdout);

        assert_eq!(actual, Ok(PathBuf::from("/t/liblg1xx_capi.a")));
    }

    #[test]
    fn pick_capi_archive_rejects_another_crate_or_no_archive() {
        let other_crate = r#"{"reason":"compiler-artifact","target":{"name":"rustix"},"filenames":["/t/librustix.a"]}"#;
        let no_archive = r#"{"reason":"compiler-artifact","target":{"name":"lg1xx_capi"},"filenames":["/t/liblg1xx_capi.rlib"]}"#;

        assert!(pick_capi_archive(other_crate).is_err());
        assert!(pick_capi_archive(no_archive).is_err());
    }

    fn define_literal<'a>(source: &'a str, name: &str) -> Option<&'a str> {
        source.lines().find_map(|line| {
            line.strip_prefix("#define ")?
                .strip_prefix(name)?
                .strip_prefix(' ')
                .map(str::trim)
        })
    }

    #[test]
    fn scenario_names_match_the_c_table() {
        let (_, rest) = SCENARIOS_C.split_once("scenarios[] = {").unwrap();
        let (table, _) = rest.split_once("};").unwrap();
        let c_names: Vec<&str> = table
            .trim()
            .trim_end_matches(',')
            .trim_end()
            .split_terminator('}')
            .map(|row| {
                let entry = row.trim().trim_start_matches(',').trim_start();
                let fields = entry.strip_prefix('{').unwrap().trim_start();
                fields.strip_prefix('"').unwrap().split_once('"').unwrap().0
            })
            .collect();
        let rust_names: Vec<&str> = SCENARIOS.iter().map(|scenario| scenario.name).collect();

        assert_eq!(c_names, rust_names);
    }

    #[test]
    fn high_va_offset_fallback_matches_the_c_va_base() {
        let paths = Paths::locate().unwrap();
        let winsys = std::fs::read_to_string(
            paths
                .repo
                .join(OVERLAY_DIR)
                .join(WINSYS_DIR)
                .join("lg1xx_winsys.c"),
        )
        .unwrap();

        let c_base = define_literal(&winsys, "LG1XX_VA_BASE");
        let fallback = define_literal(FAKE_KERNEL_H, "HIGH_VA_OFFSET_FALLBACK");

        assert!(c_base.is_some());
        assert_eq!(c_base, fallback);
    }

    #[test]
    fn high_va_max_fallback_is_the_vamgr_high_end_formula() {
        let paths = Paths::locate().unwrap();
        let winsys = std::fs::read_to_string(
            paths
                .repo
                .join(OVERLAY_DIR)
                .join(WINSYS_DIR)
                .join("lg1xx_winsys.c"),
        )
        .unwrap();

        let c_fallback = winsys
            .lines()
            .filter_map(|line| line.trim().strip_prefix("info->high_va_max = "))
            .find(|formula| formula.contains("info->high_va_offset"))
            .and_then(|formula| formula.strip_suffix(';'))
            .map(|formula| format!("({})", formula.replace("info->high_va_offset", "(offset)")));
        let fake_formula = define_literal(FAKE_KERNEL_H, "VAMGR_HIGH_END(offset)");

        assert!(c_fallback.is_some());
        assert_eq!(c_fallback.as_deref(), fake_formula);
    }

    #[test]
    fn device_info_observations_parses_the_27_fields() {
        let actual = device_info_observations();

        assert_eq!(actual.len(), 27);
        assert!(actual.iter().all(|name| name.starts_with("info_")
            && name.len() > "info_".len()
            && !name.contains([' ', ',', ')'])));
    }

    #[test]
    fn check_reach_accepts_the_expected_record() {
        let expected = scenario(1, &["va_0_alloc_1"], &[]);

        assert_eq!(check_reach(RECORD, &expected), Ok(()));
    }

    #[test]
    fn check_reach_names_a_wrong_count() {
        let expected = scenario(4, &["va_0_alloc_1"], &[]);

        let actual = check_reach(RECORD, &expected);

        assert_eq!(actual, Err("1 ioctl lines, expected 4".to_owned()));
    }

    #[test]
    fn check_reach_names_a_wrong_observation() {
        let expected = scenario(1, &["va_0_alloc_4000"], &[]);

        let actual = check_reach(RECORD, &expected);

        assert_eq!(
            actual,
            Err("observation names [\"va_0_alloc_1\"], expected [\"va_0_alloc_4000\"]".to_owned())
        );
    }

    #[test]
    fn check_reach_names_a_wrong_failed_line() {
        let failed = RECORD.replace("ret=0 errno=0", "ret=-1 errno=5");
        let expected = scenario(1, &["va_0_alloc_1"], &[(0, 22)]);

        let actual = check_reach(&failed, &expected);

        assert_eq!(
            actual,
            Err("failed ioctl lines [(0, 5)], expected [(0, 22)]".to_owned())
        );
    }

    #[test]
    fn check_reach_names_a_non_zero_value_expected_zero() {
        let expected = Scenario {
            expect_zero: &["va_0_alloc_1"],
            ..scenario(1, &["va_0_alloc_1"], &[])
        };

        let actual = check_reach(RECORD, &expected);

        assert_eq!(
            actual,
            Err("va_0_alloc_1 is 0x300000000, expected 0".to_owned())
        );
    }

    #[test]
    fn check_reach_names_a_zero_value_expected_non_zero() {
        let zero = RECORD.replace("0x300000000", "0x0");
        let expected = Scenario {
            expect_nonzero: &["va_0_alloc_1"],
            ..scenario(1, &["va_0_alloc_1"], &[])
        };

        let actual = check_reach(&zero, &expected);

        assert_eq!(
            actual,
            Err("va_0_alloc_1 is 0x0, expected non-zero".to_owned())
        );
    }

    #[test]
    fn check_reach_names_a_zero_fd_observation() {
        let record = format!(
            "obs ws_fd_dup 0x0\nobs ws_get_fd_same 0x1\nobs ws_fd_cloexec 0x1\n\
             {RECORD}obs ws_fd_closed 0x1\nobs ws_passed_fd_open 0x1\n"
        );
        let expected = Scenario {
            creates_winsys: true,
            ..scenario(1, &["va_0_alloc_1"], &[])
        };

        let actual = check_reach(&record, &expected);

        assert_eq!(
            actual,
            Err("ws_fd_dup is 0x0, expected non-zero".to_owned())
        );
    }

    #[test]
    fn answers_differ_from_fallbacks_names_an_equal_field() {
        let record = |text: &str| Record {
            path: PathBuf::from("test.rec"),
            text: text.to_owned(),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let answered = record("obs info_family 0x5001\nobs info_device_id 0x5002\n");
        let fallback = record("obs info_family 0x0\nobs info_device_id 0x5002\n");

        let actual = check_answers_differ_from_fallbacks(Target::Host, &answered, &fallback)
            .map_err(|err| err.to_string());

        assert_eq!(
            actual,
            Err(format!(
                "info_device_id on {}: the {ANSWERED_SCENARIO} answer 0x5002 equals the \
                 {FALLBACK_SCENARIO} fallback or default 0x5002",
                Target::Host.name()
            ))
        );
    }
}
