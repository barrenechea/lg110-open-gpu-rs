use std::error::Error;
use std::ffi::CStr;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::{surface, texture};

use crate::{capture_stdout, parity, winsys_difftest};

const DATA_SENTINEL: u32 = 0xaaaa_aaaa;
const NUMBER_SENTINEL: u32 = 0x5555_5555;

fn generate_main() -> Result<String, std::fmt::Error> {
    let mut source = format!(
        r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "lg1xx_texture.h"

#define DATA_SENTINEL {DATA_SENTINEL}u
#define NUMBER_SENTINEL {NUMBER_SENTINEL}u
"#
    );
    macro_rules! pin {
        ($module:ident, $($key:ident),+ $(,)?) => {
            $(
                writeln!(
                    source,
                    "_Static_assert({0} == {1}u, \"{0}\");",
                    stringify!($key),
                    $module::$key
                )?;
            )+
        };
    }
    pin!(
        texture,
        PIPE_TEX_WRAP_REPEAT,
        PIPE_TEX_WRAP_CLAMP,
        PIPE_TEX_WRAP_CLAMP_TO_EDGE,
        PIPE_TEX_WRAP_CLAMP_TO_BORDER,
        PIPE_TEX_WRAP_MIRROR_REPEAT,
        PIPE_TEX_WRAP_MIRROR_CLAMP,
        PIPE_TEX_WRAP_MIRROR_CLAMP_TO_EDGE,
        PIPE_TEX_WRAP_MIRROR_CLAMP_TO_BORDER,
        PIPE_TEX_MIPFILTER_NEAREST,
        PIPE_TEX_MIPFILTER_LINEAR,
        PIPE_TEX_MIPFILTER_NONE,
        PIPE_TEX_FILTER_NEAREST,
        PIPE_TEX_FILTER_LINEAR,
        LG1XX_TEX_DFMT_8_8_8_8,
        LG1XX_TEX_DFMT_32_32,
        LG1XX_TEX_DFMT_Z16,
        LG1XX_TEX_NFMT_UNORM,
        LG1XX_TEX_NFMT_FLOAT,
    );
    pin!(
        surface,
        PIPE_FORMAT_R32_FLOAT,
        PIPE_FORMAT_R32G32_FLOAT,
        PIPE_FORMAT_R32G32B32_FLOAT,
        PIPE_FORMAT_R32G32B32A32_FLOAT,
        PIPE_FORMAT_R16_FLOAT,
        PIPE_FORMAT_R16G16_FLOAT,
        PIPE_FORMAT_R16G16B16A16_FLOAT,
        PIPE_FORMAT_R8_UNORM,
        PIPE_FORMAT_R8G8_UNORM,
        PIPE_FORMAT_R8G8B8_UNORM,
        PIPE_FORMAT_R8G8B8A8_UNORM,
        PIPE_FORMAT_R8G8B8A8_SNORM,
        PIPE_FORMAT_B8G8R8A8_UNORM,
        PIPE_FORMAT_B8G8R8X8_UNORM,
        PIPE_FORMAT_R8G8B8X8_UNORM,
        PIPE_FORMAT_R8G8B8A8_SRGB,
        PIPE_FORMAT_B8G8R8A8_SRGB,
        PIPE_FORMAT_S8_UINT,
        PIPE_FORMAT_Z16_UNORM,
        PIPE_FORMAT_Z32_UNORM,
        PIPE_FORMAT_Z32_FLOAT,
        PIPE_FORMAT_Z24_UNORM_S8_UINT,
        PIPE_FORMAT_S8_UINT_Z24_UNORM,
        PIPE_FORMAT_Z24X8_UNORM,
        PIPE_FORMAT_X8Z24_UNORM,
        PIPE_FORMAT_Z32_FLOAT_S8X24_UINT,
    );
    source.push_str(DRIVER);
    Ok(source)
}

const DRIVER: &str = r#"
static void emit(const void *data, size_t size)
{
    if (fwrite(data, 1, size, stdout) != size)
        exit(EXIT_FAILURE);
}

static void word(uint32_t value)
{
    emit(&value, sizeof(value));
}

static void format_case(unsigned fmt)
{
    uint32_t data = DATA_SENTINEL, number = NUMBER_SENTINEL;
    lg1xx_texture_image_format(fmt, &data, &number);
    word(lg1xx_texture_format_mapped(fmt));
    word(data);
    word(number);
    word(lg1xx_texture_srd_format(fmt));
    const char *note = lg1xx_texture_format_spec_note(fmt);
    if (!note) {
        fprintf(stderr, "format_spec_note(%u) returned NULL\n", fmt);
        exit(EXIT_FAILURE);
    }
    emit(note, strlen(note) + 1);
}

static void levels(struct pipe_resource *resource)
{
    struct pipe_sampler_view view = { .texture = resource };
    for (unsigned first = 0; first <= UINT8_MAX; first++) {
        uint8_t row[UINT8_MAX + 1];
        view.u.tex.first_level = first;
        for (unsigned last = 0; last <= UINT8_MAX; last++) {
            view.u.tex.last_level = last;
            unsigned level = lg1xx_texture_last_level(&view);
            if (level > 15) {
                fprintf(stderr, "last_level(%u, %u, cap=%d) returned %u\n",
                        first, last, resource ? resource->last_level : -1, level);
                exit(EXIT_FAILURE);
            }
            row[last] = level;
        }
        emit(row, sizeof(row));
    }
}

int main(void)
{
    word(PIPE_FORMAT_COUNT);
    for (unsigned fmt = 0; fmt <= PIPE_FORMAT_COUNT; fmt++)
        format_case(fmt);
    format_case(UINT32_MAX);

    for (unsigned i = 0; i <= 9; i++) {
        unsigned raw = i == 9 ? UINT32_MAX : i;
        word(lg1xx_texture_wrap(raw));
        word(lg1xx_texture_mip_filter_word2(raw));
    }
    const unsigned filters[] = { PIPE_TEX_FILTER_NEAREST, PIPE_TEX_FILTER_LINEAR, UINT32_MAX };
    for (unsigned mag = 0; mag < 3; mag++)
        for (unsigned min = 0; min < 3; min++)
            word(lg1xx_texture_xy_filter_word2(filters[mag], filters[min]));

    word(lg1xx_texture_filter(NULL));
    for (unsigned bit = 0; bit <= 1; bit++) {
        struct pipe_sampler_state sampler = { .min_img_filter = bit };
        word(lg1xx_texture_filter(&sampler));
    }

    word(lg1xx_texture_last_level(NULL));
    word(lg1xx_texture_pow2_pad(NULL));
    levels(NULL);
    for (unsigned cap = 0; cap <= UINT8_MAX; cap++) {
        struct pipe_resource resource = { .last_level = cap };
        word(lg1xx_texture_pow2_pad(&resource));
        levels(&resource);
    }
    return fflush(stdout) == EOF || ferror(stdout);
}
"#;

fn word(bytes: &mut &[u8]) -> Result<u32, Box<dyn Error>> {
    let (value, rest) = bytes.split_first_chunk().ok_or("truncated C word")?;
    *bytes = rest;
    Ok(u32::from_ne_bytes(*value))
}

fn check(bytes: &mut &[u8], case: &str, rust: u32) -> Result<(), Box<dyn Error>> {
    let c = word(bytes).map_err(|err| format!("{case}: {err}"))?;
    if c != rust {
        return Err(format!("{case}: C {c:#x}, Rust {rust:#x}").into());
    }
    Ok(())
}

fn compare_formats(bytes: &mut &[u8]) -> Result<u32, Box<dyn Error>> {
    let count = word(bytes)?;
    if count == 0 {
        return Err("empty PIPE_FORMAT_COUNT".into());
    }
    for fmt in (0..=count).chain([u32::MAX]) {
        let mut data = DATA_SENTINEL;
        let mut number = NUMBER_SENTINEL;
        texture::image_format(fmt, &mut data, &mut number);
        for (name, value) in [
            ("format_mapped", u32::from(texture::format_mapped(fmt))),
            ("image_format.dfmt", data),
            ("image_format.nfmt", number),
            ("srd_format", texture::srd_format(fmt)),
        ] {
            check(bytes, &format!("{name}({fmt})"), value)?;
        }
        let note = CStr::from_bytes_until_nul(bytes)
            .map_err(|err| format!("format_spec_note({fmt}): {err}"))?;
        let rust = texture::format_spec_note(fmt);
        if note.to_bytes() != rust.as_bytes() {
            return Err(format!("format_spec_note({fmt}): C {note:?}, Rust {rust:?}").into());
        }
        *bytes = &bytes[note.to_bytes_with_nul().len()..];
    }
    Ok(count)
}

fn compare_levels(bytes: &mut &[u8], cap: Option<u8>) -> Result<(), Box<dyn Error>> {
    let resource = cap.map(|last_level| surface::PipeResource {
        width0: 0,
        height0: 0,
        depth0: 0,
        array_size: 0,
        format: 0,
        target: 0,
        last_level,
    });
    let texture = resource.as_ref();
    check(
        bytes,
        &format!("pow2_pad({cap:?})"),
        texture::pow2_pad(texture),
    )?;
    for first_level in 0..=u8::MAX {
        let (row, remaining) = bytes.split_first_chunk::<256>().ok_or_else(|| {
            format!("truncated last_level row for first={first_level}, cap={cap:?}")
        })?;
        *bytes = remaining;
        for (last_level, &value) in (0..=u8::MAX).zip(row) {
            let rust = texture::last_level(Some(texture::PipeSamplerView {
                first_level,
                last_level,
                texture,
            }));
            if rust != u32::from(value) {
                return Err(format!(
                    "last_level({first_level}, {last_level}, cap={cap:?}): C {value}, Rust {rust}"
                )
                .into());
            }
        }
    }
    Ok(())
}

fn compare(mut bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let count = compare_formats(&mut bytes)?;
    for raw in (0..=8).chain([u32::MAX]) {
        check(&mut bytes, &format!("wrap({raw})"), texture::wrap(raw))?;
        check(
            &mut bytes,
            &format!("mip_filter_word2({raw})"),
            texture::mip_filter_word2(raw),
        )?;
    }
    let filters = [
        texture::PIPE_TEX_FILTER_NEAREST,
        texture::PIPE_TEX_FILTER_LINEAR,
        u32::MAX,
    ];
    for mag in filters {
        for min in filters {
            check(
                &mut bytes,
                &format!("xy_filter_word2({mag}, {min})"),
                texture::xy_filter_word2(mag, min),
            )?;
        }
    }
    check(&mut bytes, "filter(NULL)", texture::filter(None))?;
    for min_img_filter in 0..=1 {
        let sampler = texture::PipeSamplerState { min_img_filter };
        check(
            &mut bytes,
            &format!("filter({min_img_filter})"),
            texture::filter(Some(sampler)),
        )?;
    }
    check(&mut bytes, "last_level(NULL)", texture::last_level(None))?;
    compare_levels(&mut bytes, None)?;
    for cap in 0..=u8::MAX {
        compare_levels(&mut bytes, Some(cap))?;
    }
    if !bytes.is_empty() {
        return Err(format!("{} trailing C bytes", bytes.len()).into());
    }
    eprintln!("texture-difftest: {count} Mesa formats, all texture cases match");
    Ok(())
}

fn build_and_run(paths: &crate::Paths, dir: &Path, main: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(main, generate_main()?)?;
    let bin = dir.join("driver");
    let driver = paths
        .repo
        .join(winsys_difftest::OVERLAY_DIR)
        .join(parity::DRV_DIR);
    let src = paths.repo.join(parity::MESA_SRC);
    let build = paths.repo.join(parity::MESA_BUILD);
    let mut cc = Command::new(crate::HOST_CC);
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror"])
        .args(parity::MESA_C_DEFINES);
    for include in [
        &driver,
        &src.join("src/gallium/include"),
        &src.join("include"),
        &src.join("src"),
        &build.join("src"),
        &build.join("include"),
    ] {
        cc.arg("-I").arg(include);
    }
    cc.arg(main)
        .arg(driver.join("lg1xx_texture.c"))
        .arg("-o")
        .arg(&bin);
    capture_stdout(cc)?;
    compare(&capture_stdout(Command::new(bin))?)
}

pub(crate) fn run(paths: &crate::Paths) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/texture-difftest")
        .join(format!("work-{}", std::process::id()));
    let main = dir.join("main.c");
    build_and_run(paths, &dir, &main)
        .map_err(|err| format!("texture-difftest ({}): {err}", main.display()))?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
