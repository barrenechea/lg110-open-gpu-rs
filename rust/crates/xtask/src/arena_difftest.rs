use std::error::Error;
use std::fmt::{self, Write};
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use lg1xx_hw::arena::{self, Arena, vs_srd_allattr_chain};

use crate::{Paths, capture_stdout, parity, winsys_difftest};

const MAP_BYTES: usize = 64 * 1024;
const POISON: u32 = 0xa5a5_a5a5;
const BASE: u64 = 0x3_1234_0000;
const REFERENCE: &str = "lg1xx_arena";
const SHIM_CASES: usize = 227;
const BOUNDS: [(u32, &str); 2] = [
    (arena::ARENA_FS_OFFSET, "va 0x312342800 untouched 1\n"),
    (arena::ARENA_VS_OFFSET, "va 0x312342c00 untouched 1\n"),
];
const SIGSEGV: i32 = 11;

fn prelude() -> Result<String, fmt::Error> {
    let mut source = String::from("#include DEFINITIONS\n");
    macro_rules! pin {
        ($($key:ident),+ $(,)?) => {
            $(
                writeln!(
                    source,
                    "_Static_assert(LG1XX_{0} == {1}u, \"LG1XX_{0}\");",
                    stringify!($key),
                    arena::$key
                )?;
            )+
        };
    }
    pin!(
        ARENA_SHADER_CODE_OFFSET,
        ARENA_FS_OFFSET,
        ARENA_VS_OFFSET,
        ARENA_DESC_OFFSET,
        ARENA_VBO_DESC_OFFSET,
        ARENA_VBO_DESC_OFFSET2,
        ARENA_VBO_DESC_OFFSET3,
        ARENA_VBO_DESC_OFFSET4,
        ARENA_VBO_DESC_OFFSET5,
        ARENA_VBO_DESC_MAX,
        ARENA_IMG_SRD_OFFSET,
        ARENA_SAMP_SRD_OFFSET,
        TEX_UNIT_IMG_SRD_OFF,
        TEX_UNIT_SAMP_SRD_OFF,
        TEX_UNIT_IMG_SRD_DWORDS,
        TEX_UNIT_SAMP_SRD_DWORDS,
        TEX_UNIT_SRD_STRIDE,
    );
    writeln!(source, "static uint32_t map[{MAP_BYTES} / 4];")?;
    writeln!(source, "#define POISON {POISON}u")?;
    source.push_str(
        r#"
static void emit(const void *data, size_t size)
{
    if (fwrite(data, 1, size, stdout) != size)
        exit(EXIT_FAILURE);
}

static void address(uint64_t va)
{
    emit(&va, sizeof(va));
}

static void knob(const char *name, const char *value)
{
    if (value ? setenv(name, value, 1) : unsetenv(name)) {
        perror(name);
        exit(EXIT_FAILURE);
    }
}

static void knobs(const char *all, const char *chain, const char *sgpr)
{
    knob("LG1XX_VS_SRD_SGPR_ALLATTR", all);
    knob("LG1XX_VS_SRD_ALLATTR_CHAIN_ONLY", chain);
    knob("LG1XX_VS_SRD_ALLATTR_SGPR_ONLY", sgpr);
}

int main(void)
{
"#,
    );
    Ok(source)
}

struct Expected {
    name: String,
    bytes: Vec<u8>,
}

struct Batch {
    source: String,
    cases: Vec<Expected>,
}

impl Batch {
    fn case(
        &mut self,
        name: String,
        va: u64,
        call: impl FnOnce(&mut String, &mut Arena) -> Result<Option<u64>, fmt::Error>,
    ) -> Result<(), Box<dyn Error>> {
        let mut map = vec![POISON; MAP_BYTES / 4];
        let mut arena = Arena { map: &mut map, va };
        writeln!(
            self.source,
            "  {{\n    for (size_t i = 0; i < sizeof(map)/4; i++) map[i] = POISON;
    struct lg1xx_arena a = {{ .map = map, .size = sizeof(map), .va = {va:#x}ull }};
    address(lg1xx_arena_va(&a));"
        )?;
        let mut bytes = arena.va.to_ne_bytes().to_vec();
        if let Some(result) = call(&mut self.source, &mut arena)? {
            bytes.extend(result.to_ne_bytes());
        }
        self.source.push_str("    emit(map, sizeof(map));\n  }\n");
        bytes.extend(map.into_iter().flat_map(u32::to_ne_bytes));
        self.cases.push(Expected { name, bytes });
        Ok(())
    }

    fn shaders(&mut self) -> Result<(), Box<dyn Error>> {
        let code = [0x8123_4567, 0x7654_3210, 0xffff_0001, 0xbad0_cafe];
        let config = [0, 0x8000_0001, 2, 0xfeed_0003, 4, 5, 6, 7, 8, 9];
        writeln!(
            self.source,
            "    const uint32_t code[] = {};
    const struct lg1xx_shader sh = {{ .code = code, .config = {} }};",
            initializer(&code),
            initializer(&config),
        )?;
        for (offset, va, dwords) in [
            (arena::ARENA_FS_OFFSET, 0x1234_5678_9abc_d000, 1),
            (arena::ARENA_VS_OFFSET, u64::MAX - 0xfff, 3),
        ] {
            self.case(format!("write_shader({offset:#x})"), va, |src, a| {
                writeln!(
                    src,
                    "    struct lg1xx_shader part = sh;
    part.code_size = 4 * {dwords}; part.num_dwords = {dwords};
    address(lg1xx_arena_write_shader(&a, {offset}, &part));"
                )?;
                Ok(Some(a.write_shader(offset.into(), &code[..dwords])))
            })?;
        }
        let target = 0xfedc_ba98_7654_3210;
        for offset in [arena::ARENA_DESC_OFFSET, arena::ARENA_DESC_OFFSET + 16] {
            self.case(format!("write_shader_desc({offset:#x})"), BASE, |src, a| {
                writeln!(
                    src,
                    "    lg1xx_arena_write_shader_desc(&a, {offset}, {target:#x}ull, &sh);"
                )?;
                a.write_shader_desc(offset.into(), target, config[1], config[3]);
                Ok(None)
            })?;
        }
        Ok(())
    }

    fn rebases(&mut self) -> Result<(), Box<dyn Error>> {
        let start = 0x010c_0000;
        let end = start + (16 << 20);
        let input = [
            start + 16,
            1,
            POISON,
            start - 1,
            1,
            start,
            0xabcd_1201,
            end - 1,
            1,
            end,
            1,
            start + 4,
            2,
            start + 8,
            1,
            start + 12,
            1,
        ];
        let wrap = u64::MAX - 0xff;
        for (va, size) in [(0, 60), (0x3_0000_0000, 60), (wrap, 60), (wrap, 64)] {
            self.case(format!("rebase_imported({va:#x}, {size})"), va, |src, a| {
                writeln!(src, "    const uint32_t input[] = {};", initializer(&input))?;
                writeln!(
                    src,
                    "    memcpy(map, input, sizeof(input)); a.size = {size};"
                )?;
                src.push_str("    lg1xx_arena_rebase_imported(&a);\n");
                a.map[..input.len()].copy_from_slice(&input);
                Arena {
                    map: &mut a.map[..size / 4],
                    va,
                }
                .rebase_imported();
                Ok(None)
            })?;
        }
        Ok(())
    }

    fn vbos(&mut self) -> Result<(), Box<dyn Error>> {
        let indices = [0_u32, 1, 2, 3, 4, 5, 6, 7, 8];
        let bases = indices.map(|i| 0xdead_be80_8123_4000 + u64::from(i) * 0x1_0000_0010);
        let strides = indices.map(|i| 0xffff_8010 + 4 * i);
        let records = indices.map(|i| 0x8000_0100 - 16 * i);
        let formats = indices.map(|i| 0xabcd_0010 + i);
        writeln!(
            self.source,
            "    const uint64_t bases[] = {};
    const uint32_t strides[] = {}, records[] = {}, formats[] = {};",
            initializer(&bases),
            initializer(&strides),
            initializer(&records),
            initializer(&formats),
        )?;
        self.case("write_vbo_desc".into(), BASE, |src, a| {
            src.push_str("    knobs(NULL, NULL, NULL);\n");
            src.push_str("    lg1xx_arena_write_vbo_desc(&a, bases[0], strides[0], records[0], formats[0]);\n");
            a.write_vbo_descs(&bases, &strides, &records, &formats, 1, true);
            Ok(None)
        })?;
        for (options, counts) in [
            ([None, None, None], &[0, 1, 2, 3, 4, 8, 9][..]),
            ([Some("0off"), None, None], &[4, 8, 9]),
            ([None, None, Some("1")], &[4, 8, 9]),
            ([Some("0"), Some("1"), Some("1")], &[4, 8, 9]),
        ] {
            let [all, chain_only, sgpr_only] = options.map(|option| option.map(str::as_bytes));
            let chain = vs_srd_allattr_chain(all, chain_only, sgpr_only);
            let knobs = options
                .map(|option| option.map_or("NULL".into(), |text| format!("{text:?}")))
                .join(", ");
            for &count in counts {
                let name = format!("write_vbo_descs({count}, {knobs})");
                self.case(name, BASE, |src, a| {
                    writeln!(src, "    knobs({knobs});")?;
                    writeln!(src, "    lg1xx_arena_write_vbo_descs(&a, bases, strides, records, formats, {count});")?;
                    a.write_vbo_descs(&bases, &strides, &records, &formats, count, chain);
                    Ok(None)
                })?;
            }
        }
        Ok(())
    }

    fn compare(&self, side: &str, mut output: &[u8]) -> Result<(), Box<dyn Error>> {
        for Expected { name, bytes } in &self.cases {
            let Some((actual, rest)) = output.split_at_checked(bytes.len()) else {
                return Err(
                    format!("{side} {name}: truncated output at byte {}", output.len()).into(),
                );
            };
            if let Some(i) = actual.iter().zip(bytes).position(|(c, rust)| c != rust) {
                let prefix = bytes.len() - MAP_BYTES;
                let location = if i >= prefix {
                    format!("map byte {:#x}", i - prefix)
                } else if i < 8 {
                    format!("va byte {i}")
                } else {
                    format!("write_shader return byte {}", i - 8)
                };
                return Err(format!(
                    "{side} {name}: {location}: C ABI {:#x}, Rust core {:#x}",
                    actual[i], bytes[i]
                )
                .into());
            }
            output = rest;
        }
        if !output.is_empty() {
            return Err(format!("{side}: {} trailing bytes", output.len()).into());
        }
        eprintln!("arena-difftest: {} {side} cases match", self.cases.len());
        Ok(())
    }
}

fn initializer(values: &[impl fmt::LowerHex]) -> String {
    let words: Vec<_> = values.iter().map(|word| format!("{word:#x}ull")).collect();
    format!("{{ {} }}", words.join(", "))
}

/// Compiles a program around one C definition of the arena functions.
fn build(
    paths: &Paths,
    cross: bool,
    main: &Path,
    definitions: &str,
    bin: &Path,
) -> Result<(), Box<dyn Error>> {
    let overlay = paths.repo.join(winsys_difftest::OVERLAY_DIR);
    let src = paths.repo.join(parity::MESA_SRC);
    let build = paths.repo.join(parity::MESA_BUILD);
    let mut cc = if cross {
        Command::new(paths.cross_gcc())
    } else {
        Command::new(crate::HOST_CC)
    };
    cc.args(["-std=gnu11", "-O2", "-Wall", "-Werror"])
        .args(["-ffunction-sections", "-Wl,--gc-sections"])
        .args(parity::MESA_C_DEFINES)
        .arg(format!("-DDEFINITIONS=\"{definitions}.c\""));
    for include in [
        overlay.join(parity::DRV_DIR),
        overlay.join("src/gallium/winsys"),
        src.join("src/gallium/include"),
        src.join("include"),
        src.join("src"),
        build.join("src"),
        build.join("include"),
        paths.workspace.join(winsys_difftest::CAPI_INCLUDE_DIR),
    ] {
        cc.arg("-I").arg(include);
    }
    cc.arg(main).arg("-o").arg(bin);
    if definitions == winsys_difftest::ARENA_SHIM {
        cc.arg(winsys_difftest::archive(paths)?)
            .args(["-lm", "-lpthread", "-ldl"]);
    }
    capture_stdout(cc)?;
    Ok(())
}

/// Compares the arena bytes of the Rust core, the C reference and the driver shim.
fn check_bytes(paths: &Paths, dir: &Path) -> Result<(), Box<dyn Error>> {
    let mut batch = Batch {
        source: prelude()?,
        cases: Vec::new(),
    };
    batch.shaders()?;
    batch.rebases()?;
    batch.vbos()?;
    batch
        .source
        .push_str("    return fflush(stdout) == EOF || ferror(stdout);\n}\n");
    let main = dir.join("main.c");
    fs::write(&main, &batch.source)?;
    let reference = dir.join("bytes-reference");
    build(paths, false, &main, REFERENCE, &reference)?;
    batch.compare("host reference", &capture_stdout(Command::new(reference))?)?;
    let shim = dir.join("bytes-shim");
    build(paths, true, &main, winsys_difftest::ARENA_SHIM, &shim)?;
    batch.compare(
        "LoongArch shim",
        &capture_stdout(paths.qemu_command(&shim))?,
    )
}

/// Compares creation, destruction, the options, the warning and the arena end in C
/// and through the shim.
fn check_calls(paths: &Paths, dir: &Path) -> Result<(), Box<dyn Error>> {
    let main = dir.join("arena_shim.c");
    fs::write(&main, include_str!("arena_shim.c"))?;
    let reference = dir.join("calls-reference");
    let shim = dir.join("calls-shim");
    build(paths, true, &main, REFERENCE, &reference)?;
    build(paths, true, &main, winsys_difftest::ARENA_SHIM, &shim)?;
    let output = |bin: &Path, mode: &str| -> Result<String, Box<dyn Error>> {
        let mut command = paths.qemu_command(bin);
        command.arg(mode);
        Ok(String::from_utf8(capture_stdout(command)?)?)
    };

    let mut cases = 0;
    for mode in ["calls", "gate-off"] {
        let expected = output(&reference, mode)?;
        let actual = output(&shim, mode)?;
        let mut case = "";
        let mut lines = actual.lines();
        for want in expected.lines() {
            if want.starts_with("case ") {
                case = want;
                cases += 1;
            }
            let got = lines.next();
            if got != Some(want) {
                return Err(format!("{mode} {case}: C {want:?}, shim {got:?}").into());
            }
        }
        if let Some(extra) = lines.next() {
            return Err(format!("{mode}: the shim prints more than C: {extra:?}").into());
        }
        if mode == "calls" {
            for answer in ["chain 1 1", "chain 0 0"] {
                if !expected.lines().any(|line| line == answer) {
                    return Err(format!("no option row of the C printed {answer:?}").into());
                }
            }
        }
    }
    if cases != SHIM_CASES {
        return Err(format!("expected {SHIM_CASES} cases, C ran {cases}").into());
    }

    for (offset, expected) in BOUNDS {
        let mode = offset.to_string();
        let mut command = paths.qemu_command(&reference);
        let status = command.arg(&mode).output()?.status;
        if status.signal() != Some(SIGSEGV) {
            return Err(format!("bounds {offset:#x}: C did not pass the end: {status}").into());
        }
        let actual = output(&shim, &mode)?;
        if actual != expected {
            return Err(
                format!("bounds {offset:#x}: expected {expected:?}, got {actual:?}").into(),
            );
        }
    }
    eprintln!(
        "arena-difftest: {SHIM_CASES} driver cases match, and the shim stays inside the arena for {} large shaders, on LoongArch under QEMU",
        BOUNDS.len()
    );
    Ok(())
}

pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let dir = paths
        .workspace
        .join("target/arena-difftest")
        .join(format!("work-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    check_bytes(paths, &dir)
        .and_then(|()| check_calls(paths, &dir))
        .map_err(|err| format!("arena-difftest ({}): {err}", dir.display()))?;
    drop(fs::remove_dir_all(dir));
    Ok(())
}
