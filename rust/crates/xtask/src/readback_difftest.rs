use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::readback::{cb_gate_on, cb_read_parse_dw, cb_scan, cb_sentinel_settled};
use lg1xx_knobs::KnobRule;

use crate::{HOST_CC, Paths, capture_stdout, parity, winsys_difftest};

const DRIVER: &str = r#"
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

const PARSER_INPUTS: [&str; 26] = [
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
];

fn knob_default(name: &str) -> Result<u32, Box<dyn Error>> {
    match lg1xx_knobs::find(name).map(|knob| knob.rule) {
        Some(KnobRule::Uint(value) | KnobRule::StrictDword(value)) => Ok(u32::try_from(value)?),
        rule => Err(format!("{name} has no number as its default: {rule:?}").into()),
    }
}

/// Pins the C macros to the knob table and returns the frame length in dwords.
fn constants(c: &mut String) -> Result<u32, Box<dyn Error>> {
    let words = knob_default("LG1XX_CB_READ_N")?;
    for (name, value) in [
        (
            "LG1XX_CB_DEADLINE_MS",
            knob_default("LG1XX_CB_DEADLINE_MS")?,
        ),
        ("LG1XX_CB_POLL_MS", knob_default("LG1XX_CB_POLL_MS")?),
        ("LG1XX_CB_DWORDS", words),
    ] {
        writeln!(c, "_Static_assert(({name}) == {value}, \"{name}\");")?;
    }
    Ok(words)
}

fn helpers(c: &mut String, expected: &mut String, words: u32) -> std::fmt::Result {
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
    for input in PARSER_INPUTS {
        writeln!(c, "parse({input:?});")?;
        match cb_read_parse_dw(input.as_bytes()) {
            Some(value) => writeln!(expected, "parse {value}")?,
            None => writeln!(expected, "reject")?,
        }
    }
    let counts = [0, 1, words - 1, words];
    for sentinel in [0, CLEAR] {
        for ns in counts {
            for covered in counts {
                for nz in counts {
                    let args = format!("{ns}, {covered}, {nz}, {sentinel}u");
                    writeln!(
                        c,
                        "printf(\"settled %d\\n\", lg1xx_cb_sentinel_settled({args}));"
                    )?;
                    let settled = cb_sentinel_settled(ns, covered, nz, sentinel, words);
                    writeln!(expected, "settled {}", u8::from(settled))?;
                }
            }
        }
    }
    Ok(())
}

const CLEAR: u32 = 0xff33_6699;

fn scans(source: &mut String, expected: &mut String, words: u32) -> Result<(), Box<dyn Error>> {
    let len = usize::try_from(words)?;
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
            let mut dwords = frame.iter().copied();
            let scan = cb_scan(words, enabled.then_some(sentinel), |_| {
                dwords.next().unwrap_or_default()
            });
            let (nonzero, nsent, covered) = (scan.nonzero, scan.nsent, scan.covered);
            let ok = u8::from(scan.settled);
            let elapsed = u8::from(!scan.settled);
            writeln!(
                expected,
                "[cb-read] 全帧 非零={nonzero}/{words} (t={elapsed}ms)"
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
            writeln!(expected, "result {ok} {nonzero} {words} {elapsed} 1 {ok}")?;
        }
    }
    Ok(())
}

fn generate() -> Result<String, Box<dyn Error>> {
    let mut c = DRIVER.to_owned();
    let mut expected = String::new();
    let words = constants(&mut c)?;
    c.push_str(
        r#"int main(void) {
    if (unsetenv("LG1XX_CB_READ_OFF") || unsetenv("LG1XX_CB_READ_N"))
        return 1;
"#,
    );
    helpers(&mut c, &mut expected, words)?;
    scans(&mut c, &mut expected, words)?;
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

const SHIM_CASES: usize = 7 + 13 + 9 + 18 + 15 + 2 * PARSER_INPUTS.len();

const SMALL_FULL: &str = "msync 0 16384 1\n\
    [cb-read] 全帧 非零=4096/4096 (t=0ms)\n\
    [cb-read] px0=0x00000007 bytes=[7,0,0,0]\n\
    result 1 4096 4096 0 1 1\n";

/// What the shim prints after the map of each BO that is smaller than the C scan.
const BOUNDS: [(&str, &str); 8] = [
    ("", SMALL_FULL),
    (
        "",
        "msync 0 16384 1\n\
         usleep 1000\n\
         [cb-read] 全帧 非零=4095/4096 (t=1ms)\n\
         [cb-read] px0=0x00000007 bytes=[7,0,0,0]\n\
         result 0 4095 4096 1 1 0\n",
    ),
    (
        "",
        "msync 0 16384 1\n\
         [cb-read] 全帧 非零=4096/4096 (t=0ms)\n\
         [cb-read] sentinel=0xff336699 nsent=0 covered=4096 settled=1\n\
         [cb-read] px0=0x00000007 bytes=[7,0,0,0]\n\
         result 1 4096 4096 0 1 1\n",
    ),
    (
        "",
        "msync 12288 4096 1\n\
         [cb-read] 区域 off=4000 n=96 非零=96/96 (t=0ms)\n\
         [cb-read] 区域 px0=0x00000007 bytes=[7,0,0,0] off=4000\n\
         [cb-read] 区域 左上=0x00000007 中心=0x00000007 右下=0x00000007 (off=4000/4048/4095)\n\
         result 1 96 96 0 1 1\n",
    ),
    (
        "",
        "msync 0 16384 1\n\
         [cb-read] 区域 off=100 n=3996 非零=3996/3996 (t=0ms)\n\
         [cb-read] 区域 px0=0x00000007 bytes=[7,0,0,0] off=100\n\
         [cb-read] 区域 左上=0x00000007 中心=0x00000007 右下=0x00000007 (off=100/2098/4095)\n\
         result 1 3996 3996 0 1 1\n",
    ),
    (
        "[cb-read] LG1XX_CB_READ_OFF=4096 超出 CB BO（共 4096 dword），回落默认全帧\n",
        SMALL_FULL,
    ),
    (
        "[cb-read] LG1XX_CB_READ_OFF=4097 超出 CB BO（共 4096 dword），回落默认全帧\n",
        SMALL_FULL,
    ),
    ("", "result 0 0 0 0 1 0\n"),
];

/// Compiles the scenario program around one definition of the readback functions.
fn build_scenarios(
    paths: &Paths,
    main: &Path,
    definitions: &str,
    bin: &Path,
) -> Result<(), Box<dyn Error>> {
    let overlay = paths.repo.join(winsys_difftest::OVERLAY_DIR);
    let src = paths.repo.join(parity::MESA_SRC);
    let build = paths.repo.join(parity::MESA_BUILD);
    let inputs = PARSER_INPUTS.map(|input| format!("{input:?}")).join(",");
    let mut cc = Command::new(paths.cross_gcc());
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror"])
        .args(parity::MESA_C_DEFINES)
        .arg(format!("-DDEFINITIONS=\"{definitions}.c\""))
        .arg(format!("-DPARSER_INPUTS={inputs}"))
        .arg(format!("-DBOUNDS_CASES={}", BOUNDS.len()));
    for include in [
        overlay.join(parity::DRV_DIR),
        overlay.join("src/gallium/winsys"),
        src.join("include"),
        src.join("src"),
        build.join("src"),
        build.join("include"),
        paths.workspace.join(winsys_difftest::CAPI_INCLUDE_DIR),
    ] {
        cc.arg("-I").arg(include);
    }
    cc.arg(main).arg("-o").arg(bin);
    if definitions == winsys_difftest::READBACK_SHIM {
        cc.arg(winsys_difftest::archive(paths)?)
            .args(["-lm", "-lpthread", "-ldl"]);
    }
    capture_stdout(cc)?;
    Ok(())
}

/// Compares the driver readback in C and through the shim, call by call.
fn check_shim(paths: &Paths, dir: &Path) -> Result<(), Box<dyn Error>> {
    let main = dir.join("readback_shim.c");
    fs::write(&main, include_str!("readback_shim.c"))?;
    let reference = dir.join("reference");
    let shim = dir.join("shim");
    build_scenarios(paths, &main, "lg1xx_readback", &reference)?;
    build_scenarios(paths, &main, winsys_difftest::READBACK_SHIM, &shim)?;

    let expected = String::from_utf8(capture_stdout(paths.qemu_command(&reference))?)?;
    let actual = String::from_utf8(capture_stdout(paths.qemu_command(&shim))?)?;
    let cases = expected
        .lines()
        .filter(|line| line.starts_with("case "))
        .count();
    if cases != SHIM_CASES {
        return Err(format!("expected {SHIM_CASES} cases, C ran {cases}").into());
    }
    let mut case = "";
    let mut lines = actual.split_inclusive('\n');
    for want in expected.split_inclusive('\n') {
        if want.starts_with("case ") {
            case = want.trim_end();
        }
        let got = lines.next();
        if got != Some(want) {
            return Err(format!("{case}: C {want:?}, shim {got:?}").into());
        }
    }
    if let Some(extra) = lines.next() {
        return Err(format!("the shim prints more than C: {extra:?}").into());
    }

    for (number, (notice, rest)) in BOUNDS.iter().enumerate() {
        let mut command = paths.qemu_command(&reference);
        let status = command.arg(number.to_string()).output()?.status;
        if status.signal() != Some(SIGSEGV) {
            return Err(format!("bounds {number}: C did not pass the BO end: {status}").into());
        }
        let mut command = paths.qemu_command(&shim);
        command.arg(number.to_string());
        let actual = String::from_utf8(capture_stdout(command)?)?;
        let expected = format!("case bounds\nfence 1 42001000123\ndbar 0\nmap 1\n{notice}{rest}");
        if actual != expected {
            return Err(format!("bounds {number}: expected {expected:?}, got {actual:?}").into());
        }
    }
    Ok(())
}

const SIGSEGV: i32 = 11;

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
        eprintln!("readback-difftest: {target} constants and all cases match");
    }
    check_shim(paths, &dir).map_err(|err| format!("readback-difftest shim: {err}"))?;
    eprintln!(
        "readback-difftest: {SHIM_CASES} driver cases match, and the shim stays inside {} small BOs, on LoongArch under QEMU",
        BOUNDS.len()
    );
    drop(fs::remove_dir_all(dir));
    Ok(())
}
