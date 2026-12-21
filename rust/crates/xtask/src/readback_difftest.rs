use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::mem::offset_of;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::readback::{
    CB_BYTES, CB_DEADLINE_MS, CB_DWORDS, CB_POLL_MS, CbReadResult, cb_gate_on, cb_read_parse_dw,
    cb_scan, cb_sentinel_settled,
};

use crate::{HOST_CC, Paths, capture_stdout, parity, winsys_difftest};

const DRIVER: &str = r#"
#include <stddef.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
#ifndef __loongarch__
#define __builtin_loongarch_dbar(x) ((void)(x))
#endif
#define msync(p, n, flags) ((void)(p), (void)(n), (void)(flags))
#define usleep(t) ((void)(t))
#include "lg1xx_readback.c"
#undef msync
#undef usleep

struct lg1xx_bo { int dummy; };
static uint32_t frame[LG1XX_CB_DWORDS + 1];
int64_t os_time_get_nano(void) { return 0; }
bool lg1xx_fence_wait(struct lg1xx_fence *f, uint64_t timeout) { return true; }
void *lg1xx_bo_map(struct lg1xx_bo *bo) { return frame; }

static void parse(const char *input) {
    unsigned value = 0;
    if (lg1xx_cb_read_parse_dw(input, &value))
        printf("parse %u\n", value);
    else
        puts("reject");
}

typedef struct lg1xx_cb_read_result Result;
static void scan(uint32_t base, uint32_t first, uint32_t last, bool enabled, uint32_t sentinel) {
    struct lg1xx_bo bo = {0};
    Result out = {1, 1, 1, true, true};
    for (unsigned i = 0; i < LG1XX_CB_DWORDS; ++i)
        frame[i] = base;
    frame[0] = first;
    frame[LG1XX_CB_DWORDS - 1] = last;
    frame[LG1XX_CB_DWORDS] = 1;
    bool ok = lg1xx_cb_read_impl(&bo, NULL, 1, 1, enabled, sentinel, &out);
    printf("result %d %u %u %u %d %d\n", ok, out.nonzero, out.total,
           out.elapsed_ms, out.fence_ok, out.settled);
}
"#;

fn layout(c: &mut String) -> std::fmt::Result {
    for (name, value) in [
        ("LG1XX_CB_BYTES", CB_BYTES),
        ("LG1XX_CB_DWORDS", CB_DWORDS),
        ("LG1XX_CB_POLL_MS", CB_POLL_MS),
        ("LG1XX_CB_DEADLINE_MS", CB_DEADLINE_MS),
    ] {
        writeln!(c, "_Static_assert(({name}) == {value}, \"{name}\");")?;
    }
    for (expr, value) in [
        ("sizeof(Result)", size_of::<CbReadResult>()),
        ("_Alignof(Result)", align_of::<CbReadResult>()),
    ] {
        writeln!(c, "_Static_assert({expr} == {value}, \"{expr}\");")?;
    }
    for (name, offset, ty) in [
        ("nonzero", offset_of!(CbReadResult, nonzero), "unsigned"),
        ("total", offset_of!(CbReadResult, total), "unsigned"),
        (
            "elapsed_ms",
            offset_of!(CbReadResult, elapsed_ms),
            "unsigned",
        ),
        ("fence_ok", offset_of!(CbReadResult, fence_ok), "bool"),
        ("settled", offset_of!(CbReadResult, settled), "bool"),
    ] {
        writeln!(
            c,
            "_Static_assert(offsetof(Result, {name}) == {offset}, \"{name} offset\");\n\
             _Static_assert(_Generic(&((Result *)0)->{name}, {ty} *: 1, default: 0), \"{name} type\");"
        )?;
    }
    Ok(())
}

fn helpers(c: &mut String, expected: &mut String) -> std::fmt::Result {
    for gate in [
        None,
        Some(""),
        Some("0"),
        Some("01"),
        Some("false"),
        Some(" "),
        Some("1"),
    ] {
        let arg = gate.map_or_else(|| "NULL".to_owned(), |s| format!("{s:?}"));
        writeln!(c, "printf(\"gate %d\\n\", lg1xx_cb_gate_on({arg}));")?;
        writeln!(
            expected,
            "gate {}",
            u8::from(cb_gate_on(gate.map(str::as_bytes)))
        )?;
    }
    for input in [
        "",
        " ",
        "+",
        "-",
        "0",
        "010",
        "09",
        "  +42",
        "\t12",
        "12 ",
        "1a",
        "-0",
        "-1",
        "0x",
        "0XAf",
        "0x12z",
        " 0x10",
        "+0x10",
        "4294967295",
        "4294967296",
        "0xffffffff",
        "0x100000000",
        "-18446744073709551615",
        "18446744073709551616",
        "-18446744073709551617",
        "0x10000000000000000",
    ] {
        writeln!(c, "parse({input:?});")?;
        match cb_read_parse_dw(input) {
            Some(value) => writeln!(expected, "parse {value}")?,
            None => writeln!(expected, "reject")?,
        }
    }
    let counts = [0, 1, CB_DWORDS - 1, CB_DWORDS];
    for sentinel in [0, CLEAR] {
        for ns in counts {
            for covered in counts {
                for nz in counts {
                    let args = format!("{ns}, {covered}, {nz}, {sentinel}u");
                    writeln!(
                        c,
                        "printf(\"settled %d\\n\", lg1xx_cb_sentinel_settled({args}));"
                    )?;
                    let settled = cb_sentinel_settled(ns, covered, nz, sentinel);
                    writeln!(expected, "settled {}", u8::from(settled))?;
                }
            }
        }
    }
    Ok(())
}

const CLEAR: u32 = 0xff33_6699;

fn scans(source: &mut String, expected: &mut String) -> Result<(), Box<dyn Error>> {
    let len = usize::try_from(CB_DWORDS)?;
    for (base, first, last) in [
        (0, 0, 0),
        (CLEAR, CLEAR, CLEAR),
        (7, 7, 7),
        (CLEAR, CLEAR, 0),
        (CLEAR, CLEAR, CLEAR & 0x00ff_ffff),
        (0, 0xff00_0000, 0),
        (0, 0, 7),
        (7, CLEAR, 0),
    ] {
        let mut frame = vec![base; len + 1];
        frame[0] = first;
        frame[len - 1] = last;
        frame[len] = 1;
        for (enabled, sentinel) in [(false, 0), (true, 0), (true, CLEAR)] {
            writeln!(
                source,
                "scan({base}u, {first}u, {last}u, {enabled}, {sentinel}u);"
            )?;
            let (nonzero, nsent, covered) = cb_scan(&frame, sentinel, enabled);
            let settled = if enabled {
                cb_sentinel_settled(nsent, covered, nonzero, sentinel)
            } else {
                if (nsent, covered) != (0, 0) {
                    return Err(
                        format!("legacy scan returned nsent={nsent} covered={covered}").into(),
                    );
                }
                nonzero == CB_DWORDS
            };
            let out = CbReadResult {
                nonzero,
                total: CB_DWORDS,
                elapsed_ms: u32::from(!settled),
                fence_ok: true,
                settled,
            };
            let elapsed = out.elapsed_ms;
            let ok = u8::from(settled);
            writeln!(
                expected,
                "[cb-read] 全帧 非零={nonzero}/{CB_DWORDS} (t={elapsed}ms)"
            )?;
            if enabled {
                writeln!(
                    expected,
                    "[cb-read] sentinel=0x{sentinel:08x} nsent={nsent} covered={covered} settled={ok}"
                )?;
            }
            let [b, g, r, a] = first.to_le_bytes();
            writeln!(
                expected,
                "[cb-read] px0=0x{first:08x} bytes=[{b},{g},{r},{a}]"
            )?;
            writeln!(
                expected,
                "result {ok} {} {} {elapsed} {} {}",
                out.nonzero,
                out.total,
                u8::from(out.fence_ok),
                u8::from(out.settled)
            )?;
        }
    }
    Ok(())
}

fn generate() -> Result<String, Box<dyn Error>> {
    let mut c = DRIVER.to_owned();
    let mut expected = String::new();
    layout(&mut c)?;
    c.push_str(
        r#"int main(void) {
    if (unsetenv("LG1XX_CB_READ_OFF") || unsetenv("LG1XX_CB_READ_N"))
        return 1;
"#,
    );
    helpers(&mut c, &mut expected)?;
    scans(&mut c, &mut expected)?;
    c.push_str("return 0;\n}\n\0");
    c.push_str(&expected);
    Ok(c)
}

pub(crate) fn print_source() -> Result<(), Box<dyn Error>> {
    io::stdout().lock().write_all(generate()?.as_bytes())?;
    Ok(())
}

fn check(paths: &Paths, main: &Path, cross: bool) -> Result<(), Box<dyn Error>> {
    let batch = if cross {
        String::from_utf8(capture_stdout(paths.cross_cargo(&[
            "run",
            "--quiet",
            "--locked",
            "--package",
            "xtask",
            "--target",
            Paths::LOONGARCH,
            "--",
            "readback-source",
        ]))?)?
    } else {
        generate()?
    };
    let (source, expected) = batch.split_once('\0').ok_or("missing readback separator")?;
    fs::write(main, source)?;
    let bin = main.with_extension("bin");
    let overlay = paths.repo.join(winsys_difftest::OVERLAY_DIR);
    let mut cc = if cross {
        Command::new(paths.cross_gcc())
    } else {
        Command::new(HOST_CC)
    };
    cc.args([
        "-std=gnu11",
        "-O2",
        "-Wall",
        "-Werror",
        "-Wmissing-field-initializers",
    ]);
    for include in [
        overlay.join(parity::DRV_DIR),
        overlay.join("src/gallium/winsys"),
        paths.repo.join(parity::MESA_SRC).join("src"),
    ] {
        cc.arg("-I").arg(include);
    }
    cc.arg(main).arg("-o").arg(&bin);
    capture_stdout(cc)?;
    let run = if cross {
        paths.qemu_command(&bin)
    } else {
        Command::new(bin)
    };
    let actual = capture_stdout(run)?;
    if actual != expected.as_bytes() {
        let actual = String::from_utf8(actual)?;
        let mut lines = actual.split_inclusive('\n');
        let mut wanted = expected.split_inclusive('\n');
        for line in 1.. {
            let got = lines.next();
            let want = wanted.next();
            if got != want {
                return Err(format!("line {line}: C {got:?}, Rust {want:?}").into());
            }
        }
    }
    Ok(())
}

pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/readback-difftest")
        .join(format!("work-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let main = dir.join("main.c");
    for (target, cross) in [("host", false), ("LoongArch", true)] {
        check(paths, &main, cross)
            .map_err(|err| format!("readback-difftest {target} ({}): {err}", main.display()))?;
        eprintln!("readback-difftest: {target} layout and all cases match");
    }
    drop(fs::remove_dir_all(dir));
    Ok(())
}
