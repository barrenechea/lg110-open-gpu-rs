use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::Path;

use lg1xx_hw::slots::{
    IB_DWORDS, SLOT_CB_BASE_HI, SLOT_CB_SLICE, SLOT_CB_SRD_LO, SLOT_DRAW1_CLEAR_R,
    SLOT_EVENT1_VA_LO, SLOT_EVENT2_VA_LO, SLOT_RAST_CULL_BITS,
};
use lg1xx_hw::srd::CB_SRD_BASEHI_MASK;

use super::{RED, TARGET, record_command};
use crate::winsys_difftest::{FIRST_BO, token};
use crate::{Paths, capture_stdout};

const BO_KIB: [usize; 11] = [16, 192, 192, 16, 192, 192, 256, 64, 256, 16, 16];
const BACKED: [usize; 6] = [0, 3, 7, 8, 9, 10];

pub(super) fn prepare(sources: &Path) -> Result<(), Box<dyn Error>> {
    let demo = include_str!("../../../../../../demos/CORNER.c");
    let (setup, rest) = demo
        .split_once(r#"printf("=== B FBO 256x256 ===\n");"#)
        .and_then(|(_, body)| body.trim_start().strip_prefix('{'))
        .and_then(|body| body.split_once(r#"printf("  B FBO status="#))
        .ok_or("demos/CORNER.c: missing B FBO setup")?;
    let (red, blue) = rest
        .split_once(");")
        .and_then(|(_, body)| body.split_once(r#"printf("  B expect:"#))
        .and_then(|(body, _)| body.split_at_checked(body.find("glEnable(GL_SCISSOR_TEST)")?))
        .ok_or("demos/CORNER.c: missing B clear sequence")?;
    let clears = format!(
        "{setup}if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
       return false;
    {red}if (!checkpoint(1))
       return false;
    {blue}"
    );
    let mut bos = String::new();
    for i in BACKED {
        writeln!(bos, "{{ {i}, {} }},", BO_KIB[i] * 1024)?;
    }
    for (name, body) in [
        ("winsys_corner.c", include_str!("../../winsys_corner.c")),
        ("corner.inc", clears.as_str()),
        ("corner_bos.inc", bos.as_str()),
    ] {
        let path = sources.join(name);
        fs::write(&path, body).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn check_record(record: &str) -> Result<[u64; BO_KIB.len()], Box<dyn Error>> {
    let mut va = [0; BO_KIB.len()];
    let mut created = 0;
    let mut mapped = BACKED.into_iter();
    for line in record.lines() {
        if line.starts_with("ioctl CS ") || line.starts_with("ioctl PRIME_") {
            return Err(format!("CORNER unexpected ioctl: {line}").into());
        }
        let create = line.starts_with("ioctl CREATE ");
        let mmap = line.starts_with("ioctl MMAP ");
        if !(create || mmap || line.starts_with("ioctl VA ")) {
            continue;
        }
        let handle: u32 = token(line, "handle=")?.parse()?;
        let bad_handle = || format!("CORNER unexpected BO handle: {line}");
        let i = usize::try_from(handle.checked_sub(FIRST_BO).ok_or_else(bad_handle)?)?;
        let size = BO_KIB.get(i).ok_or_else(bad_handle)? * 1024;
        let valid = if create {
            created += 1;
            i + 1 == created && token(line, "size=")?.parse::<usize>()? == size
        } else if mmap {
            mapped.next() == Some(i)
        } else if token(line, "op=")? == "1" {
            va[i] = token(line, "va=")?.parse()?;
            va[i] != 0 && token(line, "size=")?.parse::<usize>()? == size
        } else {
            continue;
        };
        if !valid || !line.ends_with(" ret=0 errno=0") {
            return Err(format!("CORNER unexpected BO record: {line}").into());
        }
    }
    if created != BO_KIB.len() || mapped.next().is_some() {
        return Err("CORNER incomplete BO records".into());
    }
    Ok(va)
}

fn check_ib(bytes: &[u8], blue: bool, va: &[u64]) -> Result<(), String> {
    let mut words = [0; IB_DWORDS];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    let slots = &words[RED - SLOT_DRAW1_CLEAR_R..];
    let (rgba, scissor) = if blue {
        ([50, 50, 200, 255], [1 << 10, 0x0100_0000, 0x0100_0080])
    } else {
        ([200, 50, 50, 255], [0; 3])
    };
    let color = rgba.map(|v: u8| (f32::from(v) / 255.0).to_bits());
    if words[RED..RED + 4] != color {
        return Err(format!("wrong clear color: {:?}", &words[RED..RED + 4]));
    }
    let rect = [
        slots[SLOT_RAST_CULL_BITS] & (1 << 10),
        slots[SLOT_CB_BASE_HI],
        slots[SLOT_CB_SLICE],
    ];
    if rect != scissor {
        return Err(format!("wrong scissor: {rect:x?}"));
    }
    for (slot, mask, i) in [
        (SLOT_CB_SRD_LO, CB_SRD_BASEHI_MASK, 6),
        (SLOT_EVENT1_VA_LO, u32::MAX, 9),
        (SLOT_EVENT2_VA_LO, u32::MAX, 10),
    ] {
        let addr = u64::from(slots[slot]) | (u64::from(slots[slot + 1] & mask) << 32);
        if addr == 0 || addr != va[i] {
            return Err(format!(
                "slot {slot} has {addr:#x}, BO {i} has {:#x}",
                va[i]
            ));
        }
    }
    Ok(())
}

pub(super) fn run(paths: &Paths, work: &Path, c: &Path, rust: &Path) -> Result<(), Box<dyn Error>> {
    let stride = IB_DWORDS * 4 + BACKED.map(|i| BO_KIB[i]).iter().sum::<usize>() * 1024;
    let capture = |binary| -> Result<(String, Vec<u8>), Box<dyn Error>> {
        let (mut command, record) = record_command(paths, TARGET, work, binary, "corner")?;
        let snapshot = record.with_extension("snap");
        command
            .env("LG1XX_NO_SUBMIT", "1")
            .env("LG1XX_SCISSOR_CLEAR", "1")
            .env("LG1XX_IB_DUMP_FILE", "/dev/null")
            .env("MESA_SHADER_CACHE_DISABLE", "true")
            .env("LG1XX_TEST_SNAPSHOT", &snapshot);
        capture_stdout(command)?;
        let bytes = fs::read(&snapshot).map_err(|e| format!("{}: {e}", snapshot.display()))?;
        if bytes.len() != 2 * stride {
            return Err(format!(
                "{}: got {} bytes, expected {}",
                snapshot.display(),
                bytes.len(),
                2 * stride
            )
            .into());
        }
        let text = fs::read_to_string(&record).map_err(|e| format!("{}: {e}", record.display()))?;
        Ok((text, bytes))
    };
    let (record, bytes) = capture(c)?;
    let (other, candidate) = capture(rust)?;
    if record != other {
        return Err("CORNER records differ".into());
    }
    if let Some(offset) = bytes.iter().zip(&candidate).position(|(a, b)| a != b) {
        return Err(format!("CORNER snapshots differ at byte {offset}").into());
    }
    let va = check_record(&record)?;
    for (i, frame) in bytes.chunks_exact(stride).enumerate() {
        check_ib(frame, i == 1, &va).map_err(|e| format!("CORNER clear {}: {e}", i + 1))?;
    }
    eprintln!(
        "winsys-difftest: CORNER FBO clears match on LoongArch ({} bytes)",
        bytes.len()
    );
    Ok(())
}
