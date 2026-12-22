//! The depth-stencil clear differential harness: the Rust `lg1xx-hw` surface
//! helpers `clear_zs_region_strided` and `clear_zs_region` against the C
//! `lg1xx_surface.h` `lg1xx_clear_zs_region_strided` and
//! `lg1xx_clear_zs_region`, byte for byte, on `LoongArch` under QEMU.
//!
//! `lg1xx-hw` is `no_std` with `forbid(unsafe_code)` and sits in the mesa
//! profile, which forbids build scripts, so the C header cannot be linked into
//! it. This harness lives in `xtask`, `forbid(unsafe_code)` too, so there is no
//! FFI: it generates a small C `main` that walks a case table, fills the
//! depth-stencil buffer with a byte pattern, calls the C
//! `lg1xx_clear_zs_region_strided` and prints the whole buffer. A case without
//! stride overrides then runs again through the thin `lg1xx_clear_zs_region`,
//! on a freshly filled buffer. The Rust side makes the same calls in the same
//! order and compares each whole buffer in-process. The C `main` itself also runs
//! every case through the driver's `surface_shim_rs.c`, linked with the
//! `lg1xx-capi` archive of the Mesa build, and compares the whole buffer with the
//! strided C result. Its last case clears past the end of a 31-byte map: C writes
//! the last row, the shim skips it. The pattern repeats only
//! every 256 bytes and no level 1 offset is a multiple of that, so stray writes
//! and merges from the wrong level show. The 24-bit formats and `Z32_FLOAT`
//! take the clear's own arms, so their `pack_z` arms are not reached.
//!
//! The clear reaches `util_format_description` in `libmesa_util.a`, a `LoongArch`
//! thin archive the host `cc` cannot link, and `lrint` and `llrint` from libm
//! through the util pack functions, so the harness cross-compiles with the dev env
//! gcc, links `libmesa_util.a`, `libmesa_util_c11.a` and `-lm`, and runs under QEMU.
//! A host run is not possible, a recorded limitation.
//!
//! The case matrix crosses the nine whitelisted depth-stencil formats with six
//! geometries and seven flag values. It sweeps seven depths per format with a
//! stencil wider than 8 bits. Its low byte differs from the other cases, so a
//! fixed stencil shows. It also adds a no-op control on a color format, a level
//! one texel wide, two views whose format differs from the resource format and a
//! color bit alone. The nine depth-stencil format constants, the
//! clear flags and the texture target are pinned against the C enums and macros
//! at compile time. The harness checks function results only, not Gallium struct
//! layouts or rendering on hardware.

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::surface;

use crate::{capture_stdout, mipgen_difftest::pattern, parity, winsys_difftest};

const PIPE_CLEAR_DEPTH: u32 = 1;
const PIPE_CLEAR_STENCIL: u32 = 2;
const PIPE_CLEAR_DEPTHSTENCIL: u32 = 3;
const PIPE_CLEAR_COLOR0: u32 = 4;

const TARGET_2D: u32 = 2;

const MAP_BYTES: usize = 4096;

const ZS_FORMATS: &[(&str, u32)] = &[
    ("PIPE_FORMAT_Z16_UNORM", surface::PIPE_FORMAT_Z16_UNORM),
    (
        "PIPE_FORMAT_Z24_UNORM_S8_UINT",
        surface::PIPE_FORMAT_Z24_UNORM_S8_UINT,
    ),
    ("PIPE_FORMAT_Z24X8_UNORM", surface::PIPE_FORMAT_Z24X8_UNORM),
    (
        "PIPE_FORMAT_S8_UINT_Z24_UNORM",
        surface::PIPE_FORMAT_S8_UINT_Z24_UNORM,
    ),
    ("PIPE_FORMAT_X8Z24_UNORM", surface::PIPE_FORMAT_X8Z24_UNORM),
    ("PIPE_FORMAT_S8_UINT", surface::PIPE_FORMAT_S8_UINT),
    ("PIPE_FORMAT_Z32_UNORM", surface::PIPE_FORMAT_Z32_UNORM),
    ("PIPE_FORMAT_Z32_FLOAT", surface::PIPE_FORMAT_Z32_FLOAT),
    (
        "PIPE_FORMAT_Z32_FLOAT_S8X24_UINT",
        surface::PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
    ),
];

struct Case {
    width0: u32,
    height0: u32,
    array_size: u16,
    res_format: u32,
    format: u32,
    format_name: &'static str,
    level: u32,
    first_layer: u32,
    last_layer: u32,
    clear_flags: u32,
    depth: f64,
    stencil: u32,
    dstx: u32,
    dsty: u32,
    width: u32,
    height: u32,
    stride_override: u32,
    layer_stride_override: u64,
}

const TIGHT: Case = Case {
    width0: 4,
    height0: 4,
    array_size: 0,
    res_format: surface::PIPE_FORMAT_Z24_UNORM_S8_UINT,
    format: surface::PIPE_FORMAT_Z24_UNORM_S8_UINT,
    format_name: "PIPE_FORMAT_Z24_UNORM_S8_UINT",
    level: 0,
    first_layer: 0,
    last_layer: 0,
    clear_flags: PIPE_CLEAR_DEPTHSTENCIL,
    depth: 0.25,
    stencil: 0xA5,
    dstx: 0,
    dsty: 0,
    width: 4,
    height: 4,
    stride_override: 0,
    layer_stride_override: 0,
};

const LAYERED: Case = Case {
    width0: 8,
    height0: 10,
    array_size: 3,
    ..TIGHT
};

const LEVEL_1: Case = Case {
    level: 1,
    first_layer: 1,
    last_layer: 2,
    ..LAYERED
};

const GEOMETRIES: &[Case] = &[
    TIGHT,
    LEVEL_1,
    Case {
        dstx: 1,
        dsty: 2,
        width: 3,
        height: 5,
        ..LAYERED
    },
    Case {
        dstx: 1,
        dsty: 2,
        width: 3,
        height: 3,
        stride_override: 80,
        layer_stride_override: 336,
        ..LEVEL_1
    },
    Case {
        stride_override: 80,
        ..LEVEL_1
    },
    Case {
        last_layer: 1,
        layer_stride_override: 336,
        ..LAYERED
    },
];

const CLEAR_FLAGS: &[u32] = &[
    PIPE_CLEAR_DEPTH,
    PIPE_CLEAR_STENCIL,
    PIPE_CLEAR_DEPTHSTENCIL,
    0,
    PIPE_CLEAR_COLOR0 | PIPE_CLEAR_DEPTH,
    PIPE_CLEAR_COLOR0 | PIPE_CLEAR_STENCIL,
    PIPE_CLEAR_COLOR0 | PIPE_CLEAR_DEPTHSTENCIL,
];

/// Builds the case matrix, walked in this order by both sides.
fn cases() -> Vec<Case> {
    let mut out = vec![Case {
        res_format: surface::PIPE_FORMAT_R8G8B8A8_UNORM,
        format: surface::PIPE_FORMAT_R8G8B8A8_UNORM,
        format_name: "PIPE_FORMAT_R8G8B8A8_UNORM",
        ..TIGHT
    }];

    for (format_name, format) in ZS_FORMATS {
        for geometry in GEOMETRIES {
            for clear_flags in CLEAR_FLAGS {
                out.push(Case {
                    res_format: *format,
                    format: *format,
                    format_name,
                    clear_flags: *clear_flags,
                    ..*geometry
                });
            }
        }

        for depth in [-0.5, -0.0, 0.0, 0.3, 0.85, 1.0, 1.5] {
            out.push(Case {
                res_format: *format,
                format: *format,
                format_name,
                depth,
                stencil: 0x15A,
                ..TIGHT
            });
        }
    }

    out.push(Case {
        res_format: surface::PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
        format: surface::PIPE_FORMAT_S8_UINT,
        format_name: "PIPE_FORMAT_S8_UINT",
        ..LEVEL_1
    });
    out.push(Case {
        width0: 1,
        height0: 8,
        res_format: surface::PIPE_FORMAT_Z16_UNORM,
        format: surface::PIPE_FORMAT_Z16_UNORM,
        format_name: "PIPE_FORMAT_Z16_UNORM",
        level: 1,
        width: 1,
        ..TIGHT
    });
    out.push(Case {
        format: surface::PIPE_FORMAT_Z24X8_UNORM,
        format_name: "PIPE_FORMAT_Z24X8_UNORM",
        clear_flags: PIPE_CLEAR_DEPTH,
        ..TIGHT
    });
    out.push(Case {
        clear_flags: PIPE_CLEAR_COLOR0,
        ..TIGHT
    });

    out
}

const CASE_STRUCT: &str = r"
struct lg1xx_case {
    unsigned width0;
    unsigned height0;
    unsigned short array_size;
    unsigned res_format;
    unsigned format;
    unsigned level;
    unsigned first_layer;
    unsigned last_layer;
    unsigned clear_flags;
    double depth;
    unsigned stencil;
    unsigned dstx;
    unsigned dsty;
    unsigned width;
    unsigned height;
    unsigned stride_override;
    unsigned long long layer_stride_override;
};
";

const MAIN: &str = r#"
static unsigned char lg1xx_map[MAP_BYTES];
static unsigned char c_map[MAP_BYTES];

static void
fill_map(void)
{
    unsigned j;

    for (j = 0; j < MAP_BYTES; j++) {
        lg1xx_map[j] = (unsigned char)(j * 37u + 11u);
    }
}

static void
print_map(unsigned c)
{
    unsigned j;

    printf("%u", c);
    for (j = 0; j < MAP_BYTES; j++) {
        printf(" %u", (unsigned)lg1xx_map[j]);
    }
    printf("\n");
}

static void
check_shim(unsigned c)
{
    unsigned j;

    for (j = 0; j < MAP_BYTES; j++) {
        if (lg1xx_map[j] != c_map[j]) {
            fprintf(stderr, "shim case %u: map byte %u C %u, Rust %u\n", c, j,
                    (unsigned)c_map[j], (unsigned)lg1xx_map[j]);
            exit(EXIT_FAILURE);
        }
    }
}

static void
check_overrun(unsigned c)
{
    const struct pipe_resource res = {
        .width0 = 4,
        .height0 = 4,
        .depth0 = 1,
        .target = PIPE_TEXTURE_2D,
        .format = PIPE_FORMAT_Z16_UNORM,
    };

    fill_map();
    lg1xx_clear_zs_region_strided(lg1xx_map, &res, res.format, 0, 0, 0, PIPE_CLEAR_DEPTH, 1.0,
                                  0, 0, 0, 4, 4, 0, 0);
    memcpy(c_map, lg1xx_map, MAP_BYTES);
    fill_map();
    if (c_map[31] == lg1xx_map[31]) {
        fprintf(stderr, "shim case %u: C left byte 31 alone\n", c);
        exit(EXIT_FAILURE);
    }
    memcpy(c_map + 24, lg1xx_map + 24, MAP_BYTES - 24);
    lg1xx_surface_clear_zs_region_strided(lg1xx_map, 31, &res, res.format, 0, 0, 0,
                                          PIPE_CLEAR_DEPTH, 1.0, 0, 0, 0, 4, 4, 0, 0);
    check_shim(c);
    printf(" overrun\n");
}

int
main(void)
{
    unsigned c;
    unsigned shims = 0;

    for (c = 0; c < sizeof(lg1xx_cases) / sizeof(lg1xx_cases[0]); c++) {
        const struct lg1xx_case *kase = &lg1xx_cases[c];
        struct pipe_resource res;

        memset(&res, 0, sizeof(res));
        res.width0 = kase->width0;
        res.height0 = kase->height0;
        res.depth0 = 1;
        res.array_size = kase->array_size;
        res.target = PIPE_TEXTURE_2D;
        res.format = kase->res_format;

        fill_map();
        lg1xx_clear_zs_region_strided(lg1xx_map, &res, kase->format, kase->level,
                                      kase->first_layer, kase->last_layer,
                                      kase->clear_flags, kase->depth, kase->stencil,
                                      kase->dstx, kase->dsty, kase->width,
                                      kase->height, kase->stride_override,
                                      kase->layer_stride_override);
        print_map(c);

        memcpy(c_map, lg1xx_map, MAP_BYTES);
        fill_map();
        lg1xx_surface_clear_zs_region_strided(lg1xx_map, MAP_BYTES, &res, kase->format,
                                              kase->level, kase->first_layer,
                                              kase->last_layer, kase->clear_flags,
                                              kase->depth, kase->stencil, kase->dstx,
                                              kase->dsty, kase->width, kase->height,
                                              kase->stride_override,
                                              kase->layer_stride_override);
        check_shim(c);
        shims++;

        if (!kase->stride_override && !kase->layer_stride_override) {
            fill_map();
            lg1xx_clear_zs_region(lg1xx_map, &res, kase->format, kase->level,
                                  kase->first_layer, kase->last_layer,
                                  kase->clear_flags, kase->depth, kase->stencil,
                                  kase->dstx, kase->dsty, kase->width,
                                  kase->height);
            print_map(c);
        }
    }
    printf("shim %u", shims);
    check_overrun(c);
    return fflush(stdout) == EOF || ferror(stdout);
}
"#;

fn generate_main() -> Result<String, std::fmt::Error> {
    let mut source = String::from(
        "#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n\n#include \"pipe/p_state.h\"\n#include \"lg1xx_surface.h\"\n",
    );
    for (name, value) in ZS_FORMATS {
        writeln!(source, "_Static_assert({name} == {value}u, \"{name}\");")?;
    }
    for (name, value) in [
        ("PIPE_CLEAR_DEPTH", PIPE_CLEAR_DEPTH),
        ("PIPE_CLEAR_STENCIL", PIPE_CLEAR_STENCIL),
        ("PIPE_CLEAR_DEPTHSTENCIL", PIPE_CLEAR_DEPTHSTENCIL),
        ("PIPE_CLEAR_COLOR0", PIPE_CLEAR_COLOR0),
        ("PIPE_TEXTURE_2D", TARGET_2D),
    ] {
        writeln!(source, "_Static_assert({name} == {value}u, \"{name}\");")?;
    }
    writeln!(source, "\n#define MAP_BYTES {MAP_BYTES}u")?;
    source.push_str(CASE_STRUCT);
    source.push_str("\nstatic const struct lg1xx_case lg1xx_cases[] = {\n");
    for case in cases() {
        writeln!(
            source,
            "    {{ {}, {}, {}, {}, {}, {}, {}, {}, {}, {:?}, {}, {}, {}, {}, {}, {}, {} }},",
            case.width0,
            case.height0,
            case.array_size,
            case.res_format,
            case.format_name,
            case.level,
            case.first_layer,
            case.last_layer,
            case.clear_flags,
            case.depth,
            case.stencil,
            case.dstx,
            case.dsty,
            case.width,
            case.height,
            case.stride_override,
            case.layer_stride_override
        )?;
    }
    source.push_str("};\n");
    source.push_str(MAIN);
    Ok(source)
}

fn next_line(bytes: &[u8], pos: &mut usize) -> Result<usize, Box<dyn Error>> {
    let end = bytes[*pos..]
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("truncated C output: a line has no newline")?;
    let start = *pos;
    *pos += end + 1;
    Ok(start)
}

fn parse_field(field: Option<&str>, what: &str) -> Result<u64, Box<dyn Error>> {
    let field = field.ok_or_else(|| format!("{what}: missing C value"))?;
    field
        .parse::<u64>()
        .map_err(|err| format!("{what}: C value {field:?} does not parse: {err}").into())
}

fn check_case(
    line: &[u8],
    case: &str,
    expected_id: u32,
    expected: &[u8],
) -> Result<(), Box<dyn Error>> {
    let text =
        std::str::from_utf8(line).map_err(|err| format!("{case}: C line is not UTF-8: {err}"))?;
    let mut fields = text.split_whitespace();
    let c_id = parse_field(fields.next(), &format!("{case}: case id"))?;
    if c_id != u64::from(expected_id) {
        return Err(format!("{case}: C case id {c_id}, Rust {expected_id}").into());
    }
    let c_bytes: Vec<u64> = fields
        .map(|field| parse_field(Some(field), &format!("{case}: map byte")))
        .collect::<Result<Vec<u64>, Box<dyn Error>>>()?;
    if c_bytes.len() != expected.len() {
        return Err(format!(
            "{case}: C printed {} map bytes, Rust {}",
            c_bytes.len(),
            expected.len()
        )
        .into());
    }
    for (i, (c, r)) in c_bytes.iter().zip(expected.iter()).enumerate() {
        if *c != u64::from(*r) {
            return Err(format!("{case}: map byte {i} C {c}, Rust {r}").into());
        }
    }
    Ok(())
}

fn compare(bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut pos = 0;
    let mut wrapper_runs = 0;
    let cases = cases();
    for (ci, case) in cases.iter().enumerate() {
        let res = surface::PipeResource {
            width0: case.width0,
            height0: case.height0,
            depth0: 1,
            array_size: case.array_size,
            format: case.res_format,
            target: TARGET_2D,
            last_level: 0,
        }
        .layout();
        let mut map = (0..MAP_BYTES).map(pattern).collect::<Vec<u8>>();
        surface::clear_zs_region_strided(
            &mut map,
            &res,
            case.format,
            case.level,
            case.first_layer,
            case.last_layer,
            case.clear_flags,
            case.depth,
            case.stencil,
            case.dstx,
            case.dsty,
            case.width,
            case.height,
            case.stride_override,
            case.layer_stride_override,
        );
        let case_name = format!(
            "case {ci} ({} on format {}, flags {}, depth {}, {}x{} at {},{} level {} layers {}..={}, strides {} and {})",
            case.format_name,
            case.res_format,
            case.clear_flags,
            case.depth,
            case.width,
            case.height,
            case.dstx,
            case.dsty,
            case.level,
            case.first_layer,
            case.last_layer,
            case.stride_override,
            case.layer_stride_override
        );
        let expected_id = u32::try_from(ci).unwrap_or(u32::MAX);
        let strided_run = format!("{case_name}, strided");
        let start = next_line(bytes, &mut pos).map_err(|err| format!("{strided_run}: {err}"))?;
        check_case(&bytes[start..pos], &strided_run, expected_id, &map)?;

        if case.stride_override == 0 && case.layer_stride_override == 0 {
            let mut map = (0..MAP_BYTES).map(pattern).collect::<Vec<u8>>();
            surface::clear_zs_region(
                &mut map,
                &res,
                case.format,
                case.level,
                case.first_layer,
                case.last_layer,
                case.clear_flags,
                case.depth,
                case.stencil,
                case.dstx,
                case.dsty,
                case.width,
                case.height,
            );
            let wrapper_run = format!("{case_name}, wrapper");
            let start =
                next_line(bytes, &mut pos).map_err(|err| format!("{wrapper_run}: {err}"))?;
            check_case(&bytes[start..pos], &wrapper_run, expected_id, &map)?;
            wrapper_runs += 1;
        }
    }
    let start = next_line(bytes, &mut pos).map_err(|err| format!("shim line: {err}"))?;
    let shim_line = std::str::from_utf8(&bytes[start..pos])?;
    let expected = format!("shim {} overrun\n", cases.len());
    if shim_line != expected {
        return Err(format!("expected {expected:?}, got {shim_line:?}").into());
    }
    if pos != bytes.len() {
        return Err(format!("{} trailing C bytes", bytes.len() - pos).into());
    }
    eprintln!(
        "clear-zs-difftest: {} strided, {wrapper_runs} wrapper and {} shim runs and the overrun case match on loongarch64 under QEMU",
        cases.len(),
        cases.len()
    );
    Ok(())
}

fn build_and_run(paths: &crate::Paths, dir: &Path, main: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(main, generate_main()?)?;
    let bin = dir.join("clearzs");
    let driver = paths
        .repo
        .join(winsys_difftest::OVERLAY_DIR)
        .join(parity::DRV_DIR);
    let src = paths.repo.join(parity::MESA_SRC);
    let build = paths.repo.join(parity::MESA_BUILD);
    let mut cc = Command::new(paths.cross_gcc());
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror"])
        .args(parity::MESA_C_DEFINES);
    for include in [
        &driver,
        &src.join("src/gallium/include"),
        &src.join("include"),
        &src.join("src"),
        &build.join("src"),
        &build.join("include"),
        &paths.workspace.join(winsys_difftest::CAPI_INCLUDE_DIR),
    ] {
        cc.arg("-I").arg(include);
    }
    cc.arg(main)
        .arg(driver.join(format!("{}.c", winsys_difftest::SURFACE_SHIM)))
        .arg(winsys_difftest::archive(paths)?)
        .arg("-o")
        .arg(&bin)
        .arg("-L")
        .arg(build.join("src/util"))
        .arg("-L")
        .arg(build.join("src/c11/impl"))
        .arg("-lmesa_util")
        .args(["-lmesa_util_c11", "-lm", "-lpthread", "-ldl"]);
    capture_stdout(cc)?;
    capture_stdout(paths.qemu_command(&bin))
}

pub(crate) fn run(paths: &crate::Paths) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/clear-zs-difftest")
        .join(format!("work-{}", std::process::id()));
    let main = dir.join("main.c");
    build_and_run(paths, &dir, &main)
        .and_then(|bytes| compare(&bytes))
        .map_err(|err| format!("clear-zs-difftest ({}): {err}", main.display()))?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
