//! The mip generation differential harness: the Rust `lg1xx-hw` surface helper
//! `mip_generate_layer` against the C `lg1xx_surface.h` `lg1xx_mip_generate_layer`,
//! byte for byte, on `LoongArch` under QEMU.
//!
//! `lg1xx-hw` is `no_std` with `forbid(unsafe_code)` and sits in the mesa
//! profile, which forbids build scripts, so the C header cannot be linked into
//! it. This harness lives in `xtask`, `forbid(unsafe_code)` too, so there is no
//! FFI: it generates a small C `main` that fills a parent-layer byte buffer from
//! a case table with a fixed pattern, calls the C `lg1xx_mip_generate_layer`,
//! prints the child-layer bytes, and the Rust side fills the same buffer, calls
//! the Rust `mip_generate_layer` and compares the child bytes in-process. The
//! comparison runs through the public `mip_generate_layer`, which reaches the
//! `pub(crate)` `read_4ub` and `write_4ub` mirrors, so it exercises the downscale
//! logic and both mirrors end to end against the real `libmesa_util`.
//!
//! The C `main` itself also runs the driver's `surface_shim_rs.c`, linked with the
//! `lg1xx-capi` archive of the Mesa build, for every format the driver
//! accepts and every geometry, with both layers in one map, and compares the whole
//! map with the C helper. Its last case writes past the end of a 79-byte map: C
//! writes the last texel, the shim skips it.
//!
//! The C helper calls `util_format_read_4ub` and `util_format_write_4ub`, declared
//! in `u_format.h` and defined in `u_format.c`, and the util chain behind them
//! resolves against the real
//! `libmesa_util.a`, a `LoongArch` thin archive the host `cc` cannot link, so the
//! harness cross-compiles with the dev env gcc, links `libmesa_util.a` and
//! `libmesa_util_c11.a` and runs under QEMU, the shape the unit 35a probe
//! validated. A host run is not possible, a recorded limitation.
//!
//! The case matrix covers the 17 color formats of the mirrored set and nine
//! layer geometries that reach every valid-texel count of the 2x2 window (0, 1,
//! 2 and 4), the all-invalid skip arm, and a thin narrow parent. The driver's
//! `lg1xx_generate_mipmap` skips compressed and depth/stencil formats, and the
//! util unpack function is only defined for non-block non-depth-stencil formats,
//! so the nine depth/stencil formats are not in the matrix. The format constants
//! are pinned against the C enum at compile time. The harness checks function
//! results only, not Gallium struct layouts or rendering on hardware.

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::surface;

use crate::{capture_stdout, parity, winsys_difftest};

/// The widest block of the mirrored format set, `R32G32B32A32_FLOAT` at 128
/// bits. The per-geometry row strides size against it, so every format fits.
const MAX_BLOCK_BYTES: u32 = 16;

/// The byte gap added past the tight row packing: of the widest format in the table cases,
/// of the case's own format in the shim cases.
const STRIDE_PAD: u32 = 16;

/// The fill value of the child buffer before the downscale, so a byte the helper
/// leaves untouched on one side but not the other fails the comparison.
const DST_SENTINEL: u8 = 0xAB;

/// The size of the map that holds both layers of a shim case. The largest case,
/// a 32-byte block from 8x8 to 4x4, needs 2736 bytes.
const SHIM_MAP_BYTES: usize = 4096;

/// The formats of Mesa 26.3.1, `PIPE_FORMAT_NONE` included, with the conversion
/// functions the driver needs.
const SHIM_FORMATS: usize = 190;

/// One layer geometry of the case matrix: a parent layer `sw` x `sh` downscaled
/// to a child layer `dw` x `dh`. The row strides and buffer sizes derive from
/// these four values through `row_stride`, `src_size` and `dst_size`.
struct Geometry {
    sw: u32,
    sh: u32,
    dw: u32,
    dh: u32,
}

/// The case matrix geometries. They reach every `nvalid` count of the 2x2 window
/// (0, 1, 2 and 4), the all-invalid skip arm, and a thin narrow parent.
const GEOMETRIES: &[Geometry] = &[
    Geometry {
        sw: 4,
        sh: 4,
        dw: 2,
        dh: 2,
    },
    Geometry {
        sw: 3,
        sh: 3,
        dw: 2,
        dh: 2,
    },
    Geometry {
        sw: 2,
        sh: 2,
        dw: 1,
        dh: 1,
    },
    Geometry {
        sw: 1,
        sh: 1,
        dw: 1,
        dh: 1,
    },
    Geometry {
        sw: 5,
        sh: 4,
        dw: 3,
        dh: 2,
    },
    Geometry {
        sw: 4,
        sh: 5,
        dw: 2,
        dh: 3,
    },
    Geometry {
        sw: 2,
        sh: 4,
        dw: 1,
        dh: 2,
    },
    Geometry {
        sw: 8,
        sh: 8,
        dw: 4,
        dh: 4,
    },
    Geometry {
        sw: 4,
        sh: 4,
        dw: 3,
        dh: 3,
    },
];

/// The 17 mirrored color formats, each named by its C enum
/// symbol. The values mirror the C `pipe_format` enum. The Rust copies are the
/// `PIPE_FORMAT_*` constants in `surface.rs`. The nine depth/stencil formats are left
/// out because the driver skips them and the util unpack is undefined for them.
const FORMATS: &[(&str, u32)] = &[
    ("PIPE_FORMAT_R32_FLOAT", surface::PIPE_FORMAT_R32_FLOAT),
    (
        "PIPE_FORMAT_R32G32_FLOAT",
        surface::PIPE_FORMAT_R32G32_FLOAT,
    ),
    (
        "PIPE_FORMAT_R32G32B32_FLOAT",
        surface::PIPE_FORMAT_R32G32B32_FLOAT,
    ),
    (
        "PIPE_FORMAT_R32G32B32A32_FLOAT",
        surface::PIPE_FORMAT_R32G32B32A32_FLOAT,
    ),
    ("PIPE_FORMAT_R16_FLOAT", surface::PIPE_FORMAT_R16_FLOAT),
    (
        "PIPE_FORMAT_R16G16_FLOAT",
        surface::PIPE_FORMAT_R16G16_FLOAT,
    ),
    (
        "PIPE_FORMAT_R16G16B16A16_FLOAT",
        surface::PIPE_FORMAT_R16G16B16A16_FLOAT,
    ),
    ("PIPE_FORMAT_R8_UNORM", surface::PIPE_FORMAT_R8_UNORM),
    ("PIPE_FORMAT_R8G8_UNORM", surface::PIPE_FORMAT_R8G8_UNORM),
    (
        "PIPE_FORMAT_R8G8B8_UNORM",
        surface::PIPE_FORMAT_R8G8B8_UNORM,
    ),
    (
        "PIPE_FORMAT_R8G8B8A8_UNORM",
        surface::PIPE_FORMAT_R8G8B8A8_UNORM,
    ),
    (
        "PIPE_FORMAT_R8G8B8A8_SNORM",
        surface::PIPE_FORMAT_R8G8B8A8_SNORM,
    ),
    (
        "PIPE_FORMAT_B8G8R8A8_UNORM",
        surface::PIPE_FORMAT_B8G8R8A8_UNORM,
    ),
    (
        "PIPE_FORMAT_B8G8R8X8_UNORM",
        surface::PIPE_FORMAT_B8G8R8X8_UNORM,
    ),
    (
        "PIPE_FORMAT_R8G8B8X8_UNORM",
        surface::PIPE_FORMAT_R8G8B8X8_UNORM,
    ),
    (
        "PIPE_FORMAT_R8G8B8A8_SRGB",
        surface::PIPE_FORMAT_R8G8B8A8_SRGB,
    ),
    (
        "PIPE_FORMAT_B8G8R8A8_SRGB",
        surface::PIPE_FORMAT_B8G8R8A8_SRGB,
    ),
];

const GEOM_STRUCT: &str = r"
struct lg1xx_geom {
    unsigned sw;
    unsigned sh;
    unsigned dw;
    unsigned dh;
    unsigned src_stride;
    unsigned dst_stride;
    unsigned dst_size;
};
";

const MAIN: &str = r#"
static unsigned char lg1xx_src[LG1XX_MAX_SRC];
static unsigned char lg1xx_dst[LG1XX_MAX_DST];
static unsigned char c_map[LG1XX_SHIM_MAP];
static unsigned char rust_map[LG1XX_SHIM_MAP];

static void
compare_maps(const char *name, unsigned g)
{
    unsigned j;

    for (j = 0; j < LG1XX_SHIM_MAP; j++) {
        if (c_map[j] != rust_map[j]) {
            fprintf(stderr, "shim %s geometry %u: map byte %u C %u, Rust %u\n", name, g, j,
                    (unsigned)c_map[j], (unsigned)rust_map[j]);
            exit(EXIT_FAILURE);
        }
    }
}

static void
fill_maps(void)
{
    unsigned j;

    for (j = 0; j < LG1XX_SHIM_MAP; j++) {
        c_map[j] = rust_map[j] = (unsigned char)(j * 37u + 11u);
    }
}

static void
check_shim(enum pipe_format format, unsigned g)
{
    const struct lg1xx_geom *geom = &lg1xx_geoms[g];
    const unsigned block = util_format_get_blocksize(format);
    const unsigned src_stride = geom->sw * block + STRIDE_PAD;
    const unsigned dst_stride = geom->dw * block + STRIDE_PAD;
    const unsigned dst = geom->sh * src_stride;
    const unsigned map_size = dst + (geom->dh - 1) * dst_stride + geom->dw * block;

    if (map_size > LG1XX_SHIM_MAP) {
        fprintf(stderr, "shim %s geometry %u needs %u bytes\n", util_format_name(format), g,
                map_size);
        exit(EXIT_FAILURE);
    }
    fill_maps();
    lg1xx_mip_generate_layer(c_map, src_stride, geom->sw, geom->sh, c_map + dst, dst_stride,
                             geom->dw, geom->dh, format);
    lg1xx_surface_mip_generate_layer(rust_map, map_size, 0, src_stride, geom->sw, geom->sh,
                                     dst, dst_stride, geom->dw, geom->dh, format);
    compare_maps(util_format_name(format), g);
}

static void
check_overrun(void)
{
    const enum pipe_format format = PIPE_FORMAT_R8G8B8A8_UNORM;

    fill_maps();
    lg1xx_mip_generate_layer(c_map, 16, 4, 4, c_map + 64, 8, 2, 2, format);
    if (c_map[79] == rust_map[79]) {
        fprintf(stderr, "shim overrun: C left byte 79 alone\n");
        exit(EXIT_FAILURE);
    }
    memcpy(c_map + 76, rust_map + 76, 4);
    lg1xx_surface_mip_generate_layer(rust_map, 79, 0, 16, 4, 4, 64, 8, 2, 2, format);
    compare_maps("overrun", 0);
    printf(" overrun\n");
}

int
main(void)
{
    unsigned g, f, i, j;
    unsigned shim_formats = 0, shim_cases = 0;

    for (i = 0; i < LG1XX_MAX_SRC; i++) {
        lg1xx_src[i] = (unsigned char)(i * 37u + 11u);
    }

    for (g = 0; g < sizeof(lg1xx_geoms) / sizeof(lg1xx_geoms[0]); g++) {
        const struct lg1xx_geom *geom = &lg1xx_geoms[g];
        for (f = 0; f < sizeof(lg1xx_formats) / sizeof(lg1xx_formats[0]); f++) {
            memset(lg1xx_dst, DST_SENTINEL, geom->dst_size);
            lg1xx_mip_generate_layer(lg1xx_src, geom->src_stride, geom->sw,
                                     geom->sh, lg1xx_dst, geom->dst_stride,
                                     geom->dw, geom->dh, lg1xx_formats[f]);
            printf("%u %u", g, f);
            for (j = 0; j < geom->dst_size; j++) {
                printf(" %u", (unsigned)lg1xx_dst[j]);
            }
            printf("\n");
        }
    }

    for (f = 0; f < PIPE_FORMAT_COUNT; f++) {
        if (!lg1xx_format_has_4ub(f)) {
            continue;
        }
        shim_formats++;
        for (g = 0; g < sizeof(lg1xx_geoms) / sizeof(lg1xx_geoms[0]); g++) {
            check_shim(f, g);
            shim_cases++;
        }
    }
    printf("shim %u %u", shim_formats, shim_cases);
    check_overrun();
    return fflush(stdout) == EOF || ferror(stdout);
}
"#;

/// The row stride for `n` texels of the widest block, plus the stride pad, so the
/// stride is larger than the tight packing of every format.
fn row_stride(n: u32) -> u32 {
    n * MAX_BLOCK_BYTES + STRIDE_PAD
}

/// The source buffer byte count for one geometry, larger than every read offset.
fn src_size(geom: &Geometry) -> usize {
    let sh = usize::try_from(geom.sh).unwrap_or(usize::MAX);
    let stride = usize::try_from(row_stride(geom.sw)).unwrap_or(usize::MAX);
    sh * stride + usize::try_from(STRIDE_PAD).unwrap_or(usize::MAX)
}

/// The destination buffer byte count for one geometry, larger than every write
/// offset.
fn dst_size(geom: &Geometry) -> usize {
    let dh = usize::try_from(geom.dh).unwrap_or(usize::MAX);
    let stride = usize::try_from(row_stride(geom.dw)).unwrap_or(usize::MAX);
    dh * stride + usize::try_from(STRIDE_PAD).unwrap_or(usize::MAX)
}

/// The fixed byte pattern, `(i * 37 + 11) mod 256`, matching the C
/// `unsigned` arithmetic for every index. The low byte comes from `to_le_bytes`,
/// so there is no `as` conversion and the result is host-endianness independent.
pub(crate) fn pattern(i: usize) -> u8 {
    let idx = u32::try_from(i).unwrap_or(u32::MAX);
    idx.wrapping_mul(37).wrapping_add(11).to_le_bytes()[0]
}

fn generate_main() -> Result<String, std::fmt::Error> {
    let mut source = String::from(
        "#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n\n#include \"pipe/p_state.h\"\n#include \"lg1xx_surface.h\"\n",
    );
    for (name, value) in FORMATS {
        writeln!(source, "_Static_assert({name} == {value}u, \"{name}\");")?;
    }
    let mut max_src = 0usize;
    let mut max_dst = 0usize;
    for geom in GEOMETRIES {
        max_src = max_src.max(src_size(geom));
        max_dst = max_dst.max(dst_size(geom));
    }
    writeln!(source, "\n#define LG1XX_MAX_SRC {max_src}")?;
    writeln!(source, "#define LG1XX_MAX_DST {max_dst}")?;
    writeln!(source, "#define LG1XX_SHIM_MAP {SHIM_MAP_BYTES}")?;
    writeln!(source, "#define STRIDE_PAD {STRIDE_PAD}u")?;
    writeln!(source, "#define DST_SENTINEL {DST_SENTINEL:#04x}u")?;
    source.push_str(GEOM_STRUCT);
    source.push_str("\nstatic const struct lg1xx_geom lg1xx_geoms[] = {\n");
    for geom in GEOMETRIES {
        writeln!(
            source,
            "    {{ {}, {}, {}, {}, {}, {}, {} }},",
            geom.sw,
            geom.sh,
            geom.dw,
            geom.dh,
            row_stride(geom.sw),
            row_stride(geom.dw),
            dst_size(geom)
        )?;
    }
    source.push_str("};\n\nstatic const unsigned lg1xx_formats[] = {\n");
    for (name, _) in FORMATS {
        writeln!(source, "    {name},")?;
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
    expected_g: u32,
    expected_f: u32,
    expected_dst: &[u8],
) -> Result<(), Box<dyn Error>> {
    let text =
        std::str::from_utf8(line).map_err(|err| format!("{case}: C line is not UTF-8: {err}"))?;
    let mut fields = text.split_whitespace();
    let c_g = parse_field(fields.next(), &format!("{case}: geometry index"))?;
    let c_f = parse_field(fields.next(), &format!("{case}: format index"))?;
    if c_g != u64::from(expected_g) || c_f != u64::from(expected_f) {
        return Err(
            format!("{case}: C case id {c_g} {c_f}, Rust {expected_g} {expected_f}").into(),
        );
    }
    let c_bytes: Vec<u64> = fields
        .map(|field| parse_field(Some(field), &format!("{case}: dst byte")))
        .collect::<Result<Vec<u64>, Box<dyn Error>>>()?;
    if c_bytes.len() != expected_dst.len() {
        return Err(format!(
            "{case}: C printed {} dst bytes, Rust {}",
            c_bytes.len(),
            expected_dst.len()
        )
        .into());
    }
    for (i, (c, r)) in c_bytes.iter().zip(expected_dst.iter()).enumerate() {
        if *c != u64::from(*r) {
            return Err(format!("{case}: dst byte {i} C {c}, Rust {r}").into());
        }
    }
    Ok(())
}

fn compare(bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut pos = 0;
    let mut count = 0;
    for (gi, geom) in GEOMETRIES.iter().enumerate() {
        let src_stride = row_stride(geom.sw);
        let dst_stride = row_stride(geom.dw);
        let s_size = src_size(geom);
        let d_size = dst_size(geom);
        let expected_g = u32::try_from(gi).unwrap_or(u32::MAX);
        for (fi, (format_name, format)) in FORMATS.iter().enumerate() {
            let src = (0..s_size).map(pattern).collect::<Vec<u8>>();
            let mut dst = vec![DST_SENTINEL; d_size];
            surface::mip_generate_layer(
                &src, src_stride, geom.sw, geom.sh, &mut dst, dst_stride, geom.dw, geom.dh, *format,
            );
            let case = format!(
                "geom {gi} ({sw}x{sh} -> {dw}x{dh}), {format_name}",
                sw = geom.sw,
                sh = geom.sh,
                dw = geom.dw,
                dh = geom.dh
            );
            let start = next_line(bytes, &mut pos).map_err(|err| format!("{case}: {err}"))?;
            let expected_f = u32::try_from(fi).unwrap_or(u32::MAX);
            check_case(&bytes[start..pos], &case, expected_g, expected_f, &dst)?;
            count += 1;
        }
    }
    let start = next_line(bytes, &mut pos).map_err(|err| format!("shim line: {err}"))?;
    let shim_line = std::str::from_utf8(&bytes[start..pos])?;
    let shim_cases = SHIM_FORMATS * GEOMETRIES.len();
    let expected = format!("shim {SHIM_FORMATS} {shim_cases} overrun\n");
    if shim_line != expected {
        return Err(format!("expected {expected:?}, got {shim_line:?}").into());
    }
    if pos != bytes.len() {
        return Err(format!("{} trailing C bytes", bytes.len() - pos).into());
    }
    eprintln!(
        "mipgen-difftest: {count} cases, {shim_cases} shim cases and the overrun case match on loongarch64 under QEMU"
    );
    Ok(())
}

fn build_and_run(paths: &crate::Paths, dir: &Path, main: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(main, generate_main()?)?;
    let bin = dir.join("mipgen");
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
        .join("target/mipgen-difftest")
        .join(format!("work-{}", std::process::id()));
    let main = dir.join("main.c");
    build_and_run(paths, &dir, &main)
        .and_then(|bytes| compare(&bytes))
        .map_err(|err| format!("mipgen-difftest ({}): {err}", main.display()))?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
