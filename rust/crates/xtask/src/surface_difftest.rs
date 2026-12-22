//! The surface differential harness: the Rust `lg1xx-hw` surface helpers
//! `resource_level_offset` and `resource_level_layer_stride` against the C
//! `lg1xx_surface.h` helpers, byte for byte, on `LoongArch` under QEMU.
//!
//! `lg1xx-hw` is `no_std` with `forbid(unsafe_code)` and sits in the mesa
//! profile, which forbids build scripts, so the C header cannot be linked into
//! it. This harness lives in `xtask`, `forbid(unsafe_code)` too, so there is no
//! FFI: it generates a small C
//! `main` that fills a `pipe_resource` from a case table, calls both C
//! helpers, prints the byte offset and the layer stride of every case, and
//! the Rust side compares both u64 values in-process for the same case.
//!
//! The same `main` then walks every Mesa format over the same geometries and
//! levels and compares the driver's `surface_shim_rs.c`, linked with the
//! `lg1xx-capi` archive of the Mesa build, with the C helpers.
//!
//! The C helpers call `util_format_get_stride` and `util_format_get_2d_size`,
//! inline in `u_format.h`, and the util chain behind them resolves against the
//! real `libmesa_util.a`, a `LoongArch` thin archive the host `cc`
//! cannot link, so the harness cross-compiles with the dev env gcc, links
//! `libmesa_util.a` and `libmesa_util_c11.a` and runs under QEMU, the shape
//! the unit 35a probe validated. A host run is not possible, a recorded
//! limitation.
//!
//! The case matrix covers the 26 mirrored formats, nine geometries with odd
//! sizes, shrinking 3D depth, cube and array faces, and six levels from zero
//! to eight. The format constants are pinned against the C enum at compile
//! time. The harness checks function results only, not Gallium struct layouts
//! or rendering on hardware.

use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::surface;

use crate::{capture_stdout, parity, winsys_difftest};

/// A `pipe_texture_target` literal. C: `pipe/p_defines.h:108` to `:110`,
/// `PIPE_TEXTURE_2D` 2, `PIPE_TEXTURE_3D` 3 and `PIPE_TEXTURE_CUBE` 4. The
/// harness carries these because the `surface.rs` constants are private, and
/// a wrong value fails the comparison, because the C side uses the enum names.
const TARGET_2D: u32 = 2;
const TARGET_3D: u32 = 3;
const TARGET_CUBE: u32 = 4;

/// One resource geometry of the case matrix. The target carries its C enum
/// name for the generated table and its short name for the error text.
struct Geometry {
    width0: u32,
    height0: u32,
    depth0: u16,
    array_size: u16,
    target: u32,
}

/// The case matrix geometries. Baseline, odd sizes, minimum size, shrinking
/// 3D depth, 3D with an array size the helper ignores, cube with six faces,
/// cube with an array size the helper ignores, a larger size, and a 2D size
/// with array layers.
const GEOMETRIES: &[Geometry] = &[
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 1,
        array_size: 0,
        target: TARGET_2D,
    },
    Geometry {
        width0: 63,
        height0: 65,
        depth0: 1,
        array_size: 0,
        target: TARGET_2D,
    },
    Geometry {
        width0: 1,
        height0: 1,
        depth0: 1,
        array_size: 0,
        target: TARGET_2D,
    },
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 5,
        array_size: 0,
        target: TARGET_3D,
    },
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 5,
        array_size: 2,
        target: TARGET_3D,
    },
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 1,
        array_size: 0,
        target: TARGET_CUBE,
    },
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 1,
        array_size: 2,
        target: TARGET_CUBE,
    },
    Geometry {
        width0: 256,
        height0: 256,
        depth0: 1,
        array_size: 0,
        target: TARGET_2D,
    },
    Geometry {
        width0: 64,
        height0: 64,
        depth0: 1,
        array_size: 2,
        target: TARGET_2D,
    },
];

/// The mip levels of the case matrix. Level 0 is the zero-offset anchor.
const LEVELS: &[u32] = &[0, 1, 2, 3, 4, 8];

/// The 26 mirrored formats, each named by its C enum symbol. The values mirror
/// the C `pipe_format` enum. The Rust copies are the `PIPE_FORMAT_*` constants in
/// `surface.rs`.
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
    ("PIPE_FORMAT_S8_UINT", surface::PIPE_FORMAT_S8_UINT),
    ("PIPE_FORMAT_Z16_UNORM", surface::PIPE_FORMAT_Z16_UNORM),
    ("PIPE_FORMAT_Z32_UNORM", surface::PIPE_FORMAT_Z32_UNORM),
    ("PIPE_FORMAT_Z32_FLOAT", surface::PIPE_FORMAT_Z32_FLOAT),
    (
        "PIPE_FORMAT_Z24_UNORM_S8_UINT",
        surface::PIPE_FORMAT_Z24_UNORM_S8_UINT,
    ),
    (
        "PIPE_FORMAT_S8_UINT_Z24_UNORM",
        surface::PIPE_FORMAT_S8_UINT_Z24_UNORM,
    ),
    ("PIPE_FORMAT_Z24X8_UNORM", surface::PIPE_FORMAT_Z24X8_UNORM),
    ("PIPE_FORMAT_X8Z24_UNORM", surface::PIPE_FORMAT_X8Z24_UNORM),
    (
        "PIPE_FORMAT_Z32_FLOAT_S8X24_UINT",
        surface::PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
    ),
];

/// The C enum name and the short name of one target value.
fn target_names(target: u32) -> (&'static str, &'static str) {
    match target {
        TARGET_2D => ("PIPE_TEXTURE_2D", "2D"),
        TARGET_3D => ("PIPE_TEXTURE_3D", "3D"),
        TARGET_CUBE => ("PIPE_TEXTURE_CUBE", "CUBE"),
        _ => ("?", "?"),
    }
}

const GEOM_STRUCT: &str = r"
struct lg1xx_geom {
    unsigned width0;
    unsigned height0;
    uint16_t depth0;
    uint16_t array_size;
    unsigned target;
};
";

const MAIN: &str = r#"
static struct pipe_resource
resource(unsigned g)
{
    return (struct pipe_resource){
        .width0 = lg1xx_geoms[g].width0,
        .height0 = lg1xx_geoms[g].height0,
        .depth0 = lg1xx_geoms[g].depth0,
        .array_size = lg1xx_geoms[g].array_size,
        .target = lg1xx_geoms[g].target,
    };
}

static void
check_shim(const struct pipe_resource *res, unsigned g, unsigned level, const char *helper,
           uint64_t shim, uint64_t c)
{
    if (shim == c)
        return;
    fprintf(stderr, "format %u (%s), geom %u, level %u: %s C %llu, Rust %llu\n",
            (unsigned)res->format, util_format_name(res->format), g, level, helper,
            (unsigned long long)c, (unsigned long long)shim);
    exit(EXIT_FAILURE);
}

int
main(void)
{
    unsigned g, f, l;
    unsigned long long cases = 0;

    for (g = 0; g < sizeof(lg1xx_geoms) / sizeof(lg1xx_geoms[0]); g++) {
        struct pipe_resource res = resource(g);

        for (f = 0; f < sizeof(lg1xx_formats) / sizeof(lg1xx_formats[0]); f++) {
            res.format = lg1xx_formats[f];
            for (l = 0; l < sizeof(lg1xx_levels) / sizeof(lg1xx_levels[0]); l++) {
                unsigned level = lg1xx_levels[l];
                uint64_t offset = lg1xx_resource_level_offset(&res, level);
                uint64_t stride = lg1xx_resource_level_layer_stride(&res, level);

                printf("%llu %llu\n",
                       (unsigned long long)offset,
                       (unsigned long long)stride);
            }
        }
    }

    for (g = 0; g < sizeof(lg1xx_geoms) / sizeof(lg1xx_geoms[0]); g++) {
        struct pipe_resource res = resource(g);

        for (f = 0; f < PIPE_FORMAT_COUNT; f++) {
            res.format = f;
            for (l = 0; l < sizeof(lg1xx_levels) / sizeof(lg1xx_levels[0]); l++) {
                unsigned level = lg1xx_levels[l];

                check_shim(&res, g, level, "offset", lg1xx_surface_level_offset(&res, level),
                           lg1xx_resource_level_offset(&res, level));
                check_shim(&res, g, level, "stride",
                           lg1xx_surface_level_layer_stride(&res, level),
                           lg1xx_resource_level_layer_stride(&res, level));
                cases++;
            }
        }
    }
    printf("walk %u %llu\n", (unsigned)PIPE_FORMAT_COUNT, cases);
    return fflush(stdout) == EOF || ferror(stdout);
}
"#;

fn generate_main() -> Result<String, std::fmt::Error> {
    let mut source = String::from(
        "#include <stdio.h>\n#include <stdlib.h>\n\n#include \"pipe/p_state.h\"\n#include \"lg1xx_surface.h\"\n",
    );
    for (name, value) in FORMATS {
        writeln!(source, "_Static_assert({name} == {value}u, \"{name}\");")?;
    }
    source.push_str(GEOM_STRUCT);
    source.push_str("\nstatic const struct lg1xx_geom lg1xx_geoms[] = {\n");
    for geom in GEOMETRIES {
        let (target_c, _) = target_names(geom.target);
        writeln!(
            source,
            "    {{ {}, {}, {}, {}, {} }},",
            geom.width0, geom.height0, geom.depth0, geom.array_size, target_c
        )?;
    }
    source.push_str("};\n\nstatic const unsigned lg1xx_formats[] = {\n");
    for (name, _) in FORMATS {
        writeln!(source, "    {name},")?;
    }
    source.push_str("};\n\nstatic const unsigned lg1xx_levels[] = {");
    for level in LEVELS {
        write!(source, " {level},")?;
    }
    source.push_str(" };\n");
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

fn check_case(line: &[u8], case: &str, offset: u64, stride: u64) -> Result<(), Box<dyn Error>> {
    let text =
        std::str::from_utf8(line).map_err(|err| format!("{case}: C line is not UTF-8: {err}"))?;
    let mut fields = text.split_whitespace();
    let c_offset = parse_field(fields.next(), &format!("{case}: offset"))?;
    let c_stride = parse_field(fields.next(), &format!("{case}: stride"))?;
    if fields.next().is_some() {
        return Err(format!("{case}: extra C field after the stride").into());
    }
    if c_offset != offset {
        return Err(format!("{case}: offset C {c_offset}, Rust {offset}").into());
    }
    if c_stride != stride {
        return Err(format!("{case}: stride C {c_stride}, Rust {stride}").into());
    }
    Ok(())
}

fn check_walk(line: &[u8]) -> Result<u64, Box<dyn Error>> {
    let text = std::str::from_utf8(line).map_err(|err| format!("walk line: {err}"))?;
    let mut fields = text
        .strip_prefix("walk ")
        .ok_or_else(|| format!("expected the walk line, got {text:?}"))?
        .split_whitespace();
    let formats = parse_field(fields.next(), "PIPE_FORMAT_COUNT")?;
    let cases = parse_field(fields.next(), "walk cases")?;
    if fields.next().is_some() {
        return Err("extra field in the walk line".into());
    }
    let expected = formats * u64::try_from(GEOMETRIES.len() * LEVELS.len())?;
    if formats == 0 || cases != expected {
        return Err(
            format!("walked {cases} cases of {formats} formats, expected {expected}").into(),
        );
    }
    Ok(cases)
}

fn compare(bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut pos = 0;
    let mut count = 0;
    for (gi, geom) in GEOMETRIES.iter().enumerate() {
        let (target_c, target_name) = target_names(geom.target);
        for (format_name, format) in FORMATS {
            let res = surface::PipeResource {
                width0: geom.width0,
                height0: geom.height0,
                depth0: geom.depth0,
                array_size: geom.array_size,
                format: *format,
                target: geom.target,
                last_level: 0,
            }
            .layout();
            for &level in LEVELS {
                let offset = surface::resource_level_offset(&res, level);
                let stride = surface::resource_level_layer_stride(&res, level);
                let case = format!(
                    "geom {gi} ({target_c}, {w}x{h}x{d} arr {a} {target_name}), {format_name} level {level}",
                    w = geom.width0,
                    h = geom.height0,
                    d = geom.depth0,
                    a = geom.array_size
                );
                let start = next_line(bytes, &mut pos).map_err(|err| format!("{case}: {err}"))?;
                check_case(&bytes[start..pos], &case, offset, stride)?;
                count += 1;
            }
        }
    }
    let start = next_line(bytes, &mut pos).map_err(|err| format!("walk line: {err}"))?;
    let walked = check_walk(&bytes[start..pos])?;
    if pos != bytes.len() {
        return Err(format!("{} trailing C bytes", bytes.len() - pos).into());
    }
    eprintln!(
        "surface-difftest: {count} cases and {walked} shim cases match on loongarch64 under QEMU"
    );
    Ok(())
}

fn build_and_run(paths: &crate::Paths, dir: &Path, main: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(main, generate_main()?)?;
    let bin = dir.join("surface");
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
        .join("target/surface-difftest")
        .join(format!("work-{}", std::process::id()));
    let main = dir.join("main.c");
    let bytes = build_and_run(paths, &dir, &main)
        .map_err(|err| format!("surface-difftest ({}): {err}", main.display()))?;
    compare(&bytes)?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
