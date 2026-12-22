use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::slots::{IB_DWORDS, SLOT_DRAW1_CLEAR_R};

use super::{
    C_SIDE_SYMBOL, C_UNITS, MAP_WRAP_FLAG, NO_EXTRA_FLAGS, RUST_SIDE_SYMBOL, Target, WINSYS_DIR,
    check_side, compile, mesa, record_command,
};
use crate::parity::{DRV_DIR, MESA_BUILD, MESA_SRC};
use crate::{Paths, capture_stdout};

mod corner;
mod layout;

// lg1xx_state.c:208-229 puts two preamble and two DRAW words before the slots.
const RED: usize = SLOT_DRAW1_CLEAR_R + 4;
const TARGET: Target = Target::LoongArch;

fn clear(
    paths: &Paths,
    work: &Path,
    binary: &Path,
    red: f32,
) -> Result<(String, String), Box<dyn Error>> {
    let (mut command, record) = record_command(paths, TARGET, work, binary, &red.to_string())?;
    let dump = record.with_extension("ib");
    if let Err(err) = fs::remove_file(&dump)
        && err.kind() != ErrorKind::NotFound
    {
        return Err(format!("{}: {err}", dump.display()).into());
    }
    command
        .env("LG1XX_NO_SUBMIT", "1")
        .env("LG1XX_IB_DUMP_FILE", &dump);
    capture_stdout(command)?;
    let load_text =
        |path: &Path| fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    Ok((load_text(&record)?, load_text(&dump)?))
}

fn check_clear(record: &str, dump: &str, red: f32) -> Result<(), String> {
    for op in ["CTX", "CREATE", "CS"] {
        let prefix = format!("ioctl {op} ");
        if record.lines().any(|line| line.starts_with(&prefix)) != (op != "CS") {
            return Err(format!("unexpected ioctl {op} presence for red {red}"));
        }
    }
    if dump.lines().count() != IB_DWORDS {
        return Err(format!("expected {IB_DWORDS} IB words for red {red}"));
    }
    for (index, line) in dump.lines().enumerate() {
        let valid = line
            .strip_prefix(&format!("[{index:3}] 0x"))
            .filter(|hex| hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .is_some_and(|word| index != RED || word == red.to_bits());
        if !valid {
            return Err(format!("bad IB word {index} for red {red}: {line:?}"));
        }
    }
    Ok(())
}

pub(super) fn run(
    paths: &Paths,
    flags: &[String],
    work: &Path,
    sources: &Path,
) -> Result<(), Box<dyn Error>> {
    let source = sources.join("winsys_clear.c");
    fs::write(&source, include_str!("../winsys_clear.c"))
        .map_err(|err| format!("{}: {err}", source.display()))?;
    let target = work.join(TARGET.name());
    let obj = target.join("obj");
    let main = obj.join("winsys_clear.o");
    let gl = obj.join("winsys_corner.o");
    corner::prepare(sources)?;
    let mut flags = flags.to_vec();
    for dir in [
        DRV_DIR,
        "src/gallium/include",
        "src/gallium/auxiliary",
        "src/mesa",
        "src/compiler",
        "src/mesa/glapi",
    ] {
        flags.push(format!(
            "-I{}",
            paths.repo.join(MESA_SRC).join(dir).display()
        ));
    }
    compile(paths, TARGET, &flags, NO_EXTRA_FLAGS, &source, &main)?;
    compile(
        paths,
        TARGET,
        &flags,
        &[
            "-Isrc/mesa",
            "-Isrc/mesa/glapi",
            "-Isrc/compiler",
            "-Isrc/compiler/nir",
        ],
        &sources.join("winsys_corner.c"),
        &gl,
    )?;
    let (layout, layout_c) = layout::compile_objects(paths, &flags, sources, &obj)?;

    let c = target.join("bin/clear-c");
    let rust = target.join("bin/clear-mesa");
    let reference = C_UNITS.map(|unit| obj.join(format!("{unit}.o")));
    let candidate = [
        Path::new(WINSYS_DIR).join("liblg1xxwinsys.a"),
        mesa::archive(paths)?,
    ];
    for (binary, winsys, stand_in, defines, lacks) in [
        (
            &c,
            reference,
            Some(&layout_c),
            C_SIDE_SYMBOL,
            RUST_SIDE_SYMBOL,
        ),
        (&rust, candidate, None, RUST_SIDE_SYMBOL, C_SIDE_SYMBOL),
    ] {
        let mut link = Command::new(paths.cross_tool(Paths::CROSS_GXX));
        link.current_dir(paths.repo.join(MESA_BUILD))
            .args(["-pthread", MAP_WRAP_FLAG, "-Wl,--wrap=drmGetCap"])
            .arg(&main)
            .arg("-Wl,--wrap=lg1xx_draw_state_emit_ib")
            .arg(&gl)
            .arg(layout::WRAP_FLAG)
            .arg(&layout)
            .args(stand_in)
            .arg(obj.join("winsys_fake_kernel.o"))
            .arg("-Wl,--start-group")
            .arg(Path::new(DRV_DIR).join("liblg1xx.a"))
            .args(winsys)
            .args([
                "src/gallium/auxiliary/libgallium.a",
                "src/mesa/libmesa.a",
                "src/mesa/glapi/glapi/libglapi_bridge.a",
                "src/mesa/glapi/shared-glapi/libglapi.a",
                "src/compiler/glsl/libglsl.a",
                "src/compiler/glsl/glcpp/libglcpp.a",
                "src/compiler/spirv/libvtn.a",
                "src/compiler/nir/libnir.a",
                "src/compiler/libcompiler.a",
                "src/util/blake3/libblake3.a",
                "src/util/libmesa_util.a",
                "src/util/libmesa_util_simd.a",
                "src/c11/impl/libmesa_util_c11.a",
                "-Wl,--end-group",
                "-ldrm",
                "-ldl",
                "-lm",
                "-lz",
                "-lzstd",
                "-o",
            ])
            .arg(binary);
        capture_stdout(link).map_err(|err| format!("{}: {err}", source.display()))?;
        check_side(paths, TARGET, binary, defines, lacks)?;
    }
    compare_direct(paths, work, &c, &rust)?;
    layout::run(paths, work, &c, &rust)?;
    corner::run(paths, work, &c, &rust)
}

fn compare_direct(paths: &Paths, work: &Path, c: &Path, rust: &Path) -> Result<(), Box<dyn Error>> {
    let compare = |red| -> Result<String, Box<dyn Error>> {
        let (record, dump) = clear(paths, work, c, red)?;
        let (other_record, other_dump) = clear(paths, work, rust, red)?;
        if record != other_record {
            return Err(format!("Gallium clear records differ for red {red}").into());
        }
        if dump != other_dump {
            return Err(format!("Gallium clear IBs differ for red {red}").into());
        }
        check_clear(&record, &dump, red)?;
        Ok(dump)
    };
    let low = compare(0.25)?;
    let high = compare(0.875)?;
    for (index, (a, b)) in low.lines().zip(high.lines()).enumerate() {
        if (a != b) != (index == RED) {
            return Err(
                format!("changing red should affect only IB word {RED}, got {index}").into(),
            );
        }
    }
    eprintln!("winsys-difftest: Gallium clears match on LoongArch ({IB_DWORDS} words each)");
    Ok(())
}
