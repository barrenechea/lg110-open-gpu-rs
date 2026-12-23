//! The parity corpus gate: the Rust and C++ compilers over the same serialized
//! NIR blobs, compared dword for dword.
//!
//! `cargo xtask parity-corpus` reads `rust/corpus/manifest.json`, verifies each
//! blob's sha256, builds a C++ replay that deserializes the blob and compiles it
//! through `lg1xx_aco_compile_nir`, builds the Rust replay (`rust/parity`, which
//! deserializes and compiles through `pipeline::compile_nir`), runs both under
//! `QEMU` on every entry and fails unless the dwords and the register counts
//! agree on 100% of the corpus. `cargo xtask corpus-capture` regenerates the
//! blobs and the manifest from the seed fixtures.
//!
//! Both halves deserialize the same checked-in blob with the zeroed-options form
//! the driver replay uses (`lg1xx_nir_load`, `lg1xx_compiler.c:1020` to `:1069`),
//! so the two sides are driven from one value and a divergence is a real compiler
//! difference, not a harness artifact.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::mesa_flags::{DRIVER_C, DRIVER_CXX, driver_flags};
use crate::{Paths, capture_stdout, cargo, gen_isa, run_command};

/// The corpus directory under the workspace, `rust/corpus`.
const CORPUS_DIR: &str = "corpus";
/// The manifest file name inside the corpus directory.
const MANIFEST: &str = "manifest.json";
/// The manifest format version this gate reads and writes.
const MANIFEST_VERSION: u64 = 1;
/// The blob file extension, shared with the C++ capture tool and pinned by a test.
const BLOB_EXT: &str = ".nirbin";
/// The compiled C++ parity tool, kept under the workspace target dir.
const PARITY_TOOL_DIR: &str = "target/parity";
/// The C++ tool source, shared by the capture and replay modes.
const PARITY_TOOL_SRC: &str = include_str!("parity_tool.cpp");

/// One seed fixture. The C++ tool source builds the same names, and a test pins
/// the two lists agree.
struct Fixture {
    name: &'static str,
    attr_src_formats: &'static [u32],
    knobs: &'static [(&'static str, &'static str)],
    passes_nir_validation: bool,
}

impl Fixture {
    fn blob(&self) -> String {
        format!("{}{BLOB_EXT}", self.name)
    }

    fn formats(&self) -> String {
        self.attr_src_formats
            .iter()
            .map(|format| format!("{format:x}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

const PIPE_FORMAT_R32G32B32_FLOAT: u32 = 23;
const PIPE_FORMAT_R32G32_FLOAT: u32 = 22;

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "p4-trivial-vs",
        attr_src_formats: &[],
        knobs: &[],
        passes_nir_validation: false,
    },
    Fixture {
        name: "p4-trivial-fs",
        attr_src_formats: &[],
        knobs: &[],
        passes_nir_validation: false,
    },
    Fixture {
        name: "alu-vs",
        attr_src_formats: &[PIPE_FORMAT_R32G32B32_FLOAT, PIPE_FORMAT_R32G32_FLOAT],
        knobs: &[],
        passes_nir_validation: true,
    },
    Fixture {
        name: "alu-fs",
        attr_src_formats: &[],
        knobs: &[],
        passes_nir_validation: true,
    },
];

/// The dev env Mesa source and build trees, relative to the repo root.
pub(crate) const MESA_SRC: &str = "build/trees/mesa-lg1xx-src";
pub(crate) const MESA_BUILD: &str = "build/trees/mesa-lg1xx-build";
pub(crate) const MESA_C_DEFINES: &[&str] = &[
    "-DHAVE_ENDIAN_H",
    "-DHAVE_FUNC_ATTRIBUTE_PACKED",
    "-DHAVE_PTHREAD",
    "-DHAVE_STRUCT_TIMESPEC",
];
/// The driver source dir under the Mesa source tree.
pub(crate) const DRV_DIR: &str = "src/gallium/drivers/lg1xx";
/// The ACO translation units compiled with the C++ cross compiler, the C++
/// reference objects.
const ACO_UNITS: &[&str] = &[
    "lg1xx_aco_ir",
    "lg1xx_aco_assembler",
    "lg1xx_aco_ra",
    "lg1xx_aco_scheduler",
    "lg1xx_aco_pipeline",
];
/// The ACO instruction selection unit, the C++ reference object.
const ACO_ISEL: &str = "lg1xx_aco/instruction_selection/lg1xx_aco_isel.cpp";
/// The C encoder, the byte-exact ISA table port, the C reference object.
const ENCODER_C: &str = "lg1xx_encoder.c";
/// The build-tree directories under the Mesa build tree that hold the C NIR
/// libraries, in link order. One owner for both the C++ tool link and the Rust
/// replay `RUSTFLAGS`, so a dev env library move fails one place, not two.
const NIR_LIB_DIRS: &[&str] = &[
    "src/compiler/nir",
    "src/compiler",
    "src/util",
    "src/util/blake3",
    "src/c11/impl",
];
/// The C NIR libraries both halves link, in the same order as [`NIR_LIB_DIRS`].
const NIR_LIBS: &[&str] = &["nir", "compiler", "mesa_util", "blake3", "mesa_util_c11"];

/// Builds the C++ parity tool: the ACO units, the isel unit, the C encoder and
/// the tool source, linked against the dev env cross libnir and its
/// dependencies, the shape the slice 13z-ii probe validated. Returns the
/// binary path.
fn build_parity_tool(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    let dir = paths.workspace.join(PARITY_TOOL_DIR);
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("parity_tool.cpp");
    std::fs::write(&src, PARITY_TOOL_SRC)?;

    let drv = paths.repo.join(MESA_SRC).join(DRV_DIR);
    let c = (paths.cross_gcc(), driver_flags(paths, DRIVER_C)?);
    let cxx = (
        paths.cross_tool(Paths::CROSS_GXX),
        driver_flags(paths, DRIVER_CXX)?,
    );

    let mut sources: Vec<PathBuf> = ACO_UNITS
        .iter()
        .map(|unit| drv.join("lg1xx_aco").join(format!("{unit}.cpp")))
        .collect();
    sources.extend([drv.join(ACO_ISEL), drv.join(ENCODER_C), src]);
    let mut objects = Vec::new();
    for source in sources {
        let object = dir
            .join(source.file_name().ok_or("source without a name")?)
            .with_extension("o");
        let (compiler, flags) = if source.extension().is_some_and(|ext| ext == "c") {
            &c
        } else {
            &cxx
        };
        let mut command = Command::new(compiler);
        command
            .current_dir(paths.repo.join(MESA_BUILD))
            .args(flags)
            .arg("-c")
            .arg(source)
            .arg("-o")
            .arg(&object);
        run_command(command)?;
        objects.push(object);
    }

    let bin = dir.join("parity-tool");
    link(&cxx.0, &objects, &paths.repo.join(MESA_BUILD), &bin)?;
    Ok(bin)
}

/// Links the objects against the dev env cross libnir and its dependencies,
/// the link set the slice 13z-ii probe validated. The five libraries are
/// acyclic and the order below is topological, so no --start-group is needed,
/// the same as the Rust replay link.
fn link(
    cxx: &Path,
    objects: &[PathBuf],
    mesa_build: &Path,
    bin: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(cxx);
    command.args(objects);
    for dir in NIR_LIB_DIRS {
        command.arg("-L").arg(mesa_build.join(dir));
    }
    for lib in NIR_LIBS {
        command.arg(format!("-l{lib}"));
    }
    command.arg("-o").arg(bin);
    run_command(command)?;
    Ok(())
}

fn clean_env(command: &mut Command) {
    command.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
}

struct Captured {
    fixture: &'static Fixture,
    blob: String,
    bytes: Vec<u8>,
}

fn capture_fresh(paths: &Paths, tool: &Path) -> Result<Vec<Captured>, Box<dyn Error>> {
    let scratch = paths
        .workspace
        .join(PARITY_TOOL_DIR)
        .join(format!("capture-{}", std::process::id()));
    if let Err(err) = std::fs::remove_dir_all(&scratch)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(err.into());
    }
    std::fs::create_dir(&scratch)?;
    let mut command = paths.qemu_command(tool);
    clean_env(&mut command);
    command.arg("capture").arg(&scratch);
    run_command(command)?;

    let mut captures = Vec::new();
    for fixture in FIXTURES {
        let blob = fixture.blob();
        let path = scratch.join(&blob);
        let bytes =
            std::fs::read(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        if bytes.is_empty() {
            return Err(format!("empty capture at {}", path.display()).into());
        }
        captures.push(Captured {
            fixture,
            blob,
            bytes,
        });
    }
    std::fs::remove_dir_all(scratch)?;
    Ok(captures)
}

/// Regenerates the corpus blobs and the manifest from the seed fixtures.
pub(crate) fn capture(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let tool = build_parity_tool(paths)?;
    let captures = capture_fresh(paths, &tool)?;
    let corpus = paths.workspace.join(CORPUS_DIR);
    std::fs::create_dir_all(&corpus)?;
    let mut entries = Vec::new();
    for capture in captures {
        let fixture = capture.fixture;
        std::fs::write(corpus.join(&capture.blob), &capture.bytes)?;
        entries.push(json!({
            "name": fixture.name,
            "blob": capture.blob,
            "sha256": gen_isa::sha256_hex(&capture.bytes),
            "attr_src_formats": fixture.attr_src_formats,
            "knobs": fixture.knobs,
        }));
    }
    let manifest = json!({ "version": MANIFEST_VERSION, "entries": entries });
    let manifest_path = corpus.join(MANIFEST);
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;
    eprintln!(
        "corpus-capture: wrote {} blobs and {MANIFEST}",
        FIXTURES.len()
    );
    Ok(())
}

/// Runs the parity corpus gate: verify the blobs, compile both halves on every
/// entry and compare.
pub(crate) fn run(paths: &Paths) -> Result<(), Box<dyn Error>> {
    let corpus = paths.workspace.join(CORPUS_DIR);
    let manifest_path = corpus.join(MANIFEST);
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&manifest_path)?)?;
    let version = manifest["version"]
        .as_u64()
        .ok_or("manifest has no version")?;
    if version != MANIFEST_VERSION {
        return Err(
            format!("manifest version {version}, this gate reads {MANIFEST_VERSION}").into(),
        );
    }
    let entries = manifest["entries"]
        .as_array()
        .ok_or("manifest has no entries array")?;

    let manifest_names: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    let fixture_names: Vec<&str> = FIXTURES.iter().map(|fixture| fixture.name).collect();
    if manifest_names != fixture_names {
        return Err(format!(
            "manifest entries {manifest_names:?} do not match the fixtures {fixture_names:?}"
        )
        .into());
    }

    for (i, entry) in entries.iter().enumerate() {
        let name = entry["name"].as_str().ok_or("entry without a name")?;
        let blob = entry["blob"]
            .as_str()
            .ok_or_else(|| format!("{name}: entry without a blob"))?;
        let want = entry["sha256"]
            .as_str()
            .ok_or_else(|| format!("{name}: entry without a sha256"))?;
        let bytes =
            std::fs::read(corpus.join(blob)).map_err(|err| format!("cannot read {blob}: {err}"))?;
        check_blob_sha256(name, want, &bytes)?;
        check_entry_metadata(entry, &FIXTURES[i])?;
    }

    let tool = build_parity_tool(paths)?;
    check_corpus_fresh(paths, &tool)?;
    let rust_replay = build_rust_replay(paths)?;

    let mut mismatches = 0;
    for fixture in FIXTURES {
        let name = fixture.name;
        let cxx_out = run_replay(&tool, paths, &corpus, fixture)?;
        let rs_out = run_replay(&rust_replay, paths, &corpus, fixture)?;

        if replays_agree(&cxx_out, &rs_out) {
            eprintln!("  {name}: parity");
        } else {
            mismatches += 1;
            eprintln!(
                "  MISMATCH {name}: invalid or differing replay output\n    cxx  {:?}\n    rust {:?}",
                String::from_utf8_lossy(&cxx_out),
                String::from_utf8_lossy(&rs_out)
            );
        }
    }

    if mismatches > 0 {
        return Err(format!("{mismatches} of {} corpus entries mismatch", entries.len()).into());
    }
    eprintln!(
        "parity-corpus: {}/{} entries match",
        entries.len(),
        entries.len()
    );
    Ok(())
}

/// Re-captures the corpus into a scratch dir and fails if any blob differs
/// from the checked-in corpus, so a changed fixture shape fails ci even when
/// nobody re-ran `corpus-capture`. The capture is deterministic, so a fresh
/// corpus and the checked-in one are byte-identical.
fn check_corpus_fresh(paths: &Paths, tool: &Path) -> Result<(), Box<dyn Error>> {
    let corpus = paths.workspace.join(CORPUS_DIR);
    for capture in capture_fresh(paths, tool)? {
        let blob = capture.blob;
        let checked = std::fs::read(corpus.join(&blob))
            .map_err(|err| format!("cannot read {blob}: {err}"))?;
        if capture.bytes != checked {
            return Err(format!(
                "{blob} differs from the checked-in corpus, re-run cargo xtask corpus-capture"
            )
            .into());
        }
    }
    Ok(())
}

/// `nir_deserialize` validates and aborts on failure (`nir_serialize.c:2391`),
/// and the empty p4 shapes fail. Validation is read-only.
fn replay_env(command: &mut Command, fixture: &Fixture) {
    clean_env(command);
    if !fixture.passes_nir_validation {
        command.env("NIR_DEBUG", "novalidate");
    }
    for (name, value) in fixture.knobs {
        command.env(name, value);
    }
}

fn run_replay(
    bin: &Path,
    paths: &Paths,
    corpus: &Path,
    fixture: &Fixture,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut command = paths.qemu_command(bin);
    replay_env(&mut command, fixture);
    command.arg(corpus.join(fixture.blob()));
    let formats = fixture.formats();
    if !formats.is_empty() {
        command.arg(formats);
    }
    capture_stdout(command)
}

/// Builds the Rust replay crate for the `LoongArch` target with the dev env
/// cross linker and the C NIR libraries through `RUSTFLAGS`, the link set the
/// slice 13z-ii probe validated. Returns the binary path.
fn build_rust_replay(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    let manifest_path = paths.workspace.join("parity/Cargo.toml");
    let target_dir = paths.workspace.join("target/parity-replay");
    let mut command = cargo(&paths.workspace, None, &["build", "--locked"]);
    command
        .arg("--manifest-path")
        .arg(&manifest_path)
        .arg("--target")
        .arg(Paths::LOONGARCH)
        .arg("--target-dir")
        .arg(&target_dir)
        .env(
            crate::target_env(Paths::LOONGARCH, "LINKER"),
            paths.cross_gcc(),
        )
        .env("RUSTFLAGS", rust_link_flags(paths));
    run_command(command)?;
    Ok(target_dir.join(Paths::LOONGARCH).join("debug/lg1xx-parity"))
}

/// The `RUSTFLAGS` link set for the Rust replay: the same libraries the C++
/// tool links, in the same topological order. rustc forwards each `-l` to the
/// linker, which resolves the archives in command-line order, and these five
/// are acyclic, so no --start-group is needed. cargo splits `RUSTFLAGS` on
/// whitespace and does not honour quotes, so a repo path containing a space
/// would split one `-L` flag in two (recorded as a watch item in
/// `RUST_PORT.md`).
fn rust_link_flags(paths: &Paths) -> String {
    let build = paths.repo.join(MESA_BUILD);
    let mut flags: Vec<String> = Vec::new();
    for dir in NIR_LIB_DIRS {
        flags.push(format!("-L{}", build.join(dir).display()));
    }
    for lib in NIR_LIBS {
        flags.push(format!("-l{lib}"));
    }
    flags.join(" ")
}

fn decimal(field: &str) -> Option<u32> {
    if field.starts_with('+') || (field.len() > 1 && field.starts_with('0')) {
        return None;
    }
    field.parse().ok()
}

fn replays_agree(cxx_out: &[u8], rs_out: &[u8]) -> bool {
    if cxx_out != rs_out {
        return false;
    }
    let Ok(output) = str::from_utf8(cxx_out) else {
        return false;
    };
    let Some((words, regs)) = output
        .strip_prefix("words ")
        .and_then(|s| s.strip_suffix('\n'))
        .and_then(|s| s.split_once("\nregs "))
    else {
        return false;
    };
    let Some((scalar, vector)) = regs.split_once(' ') else {
        return false;
    };
    let mut fields = words.split(' ');
    let Some(count) = fields.next().and_then(decimal) else {
        return false;
    };
    count > 0
        && decimal(scalar).is_some()
        && decimal(vector).is_some()
        && u32::try_from(fields.clone().count()) == Ok(count)
        && fields.all(|word| {
            word.len() == 8 && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// Checks one blob's bytes against the sha256 the manifest pins, returning the
/// error the gate reports on a mismatch.
fn check_blob_sha256(name: &str, want: &str, bytes: &[u8]) -> Result<(), String> {
    let got = gen_isa::sha256_hex(bytes);
    if got == want {
        Ok(())
    } else {
        Err(format!("{name}: blob sha256 {got}, manifest says {want}"))
    }
}

/// Checks one manifest entry's compile metadata against its seed fixture: the
/// blob name, the `attr_src_formats` and the env knobs must agree, so a stale or
/// hand-edited manifest fails the gate instead of running with the wrong inputs.
fn check_entry_metadata(entry: &Value, fixture: &Fixture) -> Result<(), Box<dyn Error>> {
    let name = entry["name"].as_str().unwrap_or("?");
    let blob = entry["blob"]
        .as_str()
        .ok_or_else(|| format!("{name}: entry without a blob"))?;
    let want_blob = fixture.blob();
    if blob != want_blob {
        return Err(format!("{name}: manifest blob {blob}, fixtures {want_blob}").into());
    }
    for (field, want) in [
        ("attr_src_formats", json!(fixture.attr_src_formats)),
        ("knobs", json!(fixture.knobs)),
    ] {
        let got = &entry[field];
        if *got != want {
            return Err(format!("{name}: manifest {field} {got}, fixtures {want}").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture names and stages the C++ tool source builds, in source
    /// order, read from its `FIXTURES[]` array.
    fn cpp_tool_fixtures() -> Vec<(&'static str, &'static str)> {
        let mut fixtures = Vec::new();
        let mut in_array = false;
        for line in PARITY_TOOL_SRC.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("static const Fixture FIXTURES[]") {
                in_array = true;
                continue;
            }
            if !in_array {
                continue;
            }
            if trimmed == "};" {
                break;
            }
            let Some(rest) = trimmed.strip_prefix("{ \"") else {
                continue;
            };
            let Some(name_end) = rest.find('"') else {
                continue;
            };
            let name = &rest[..name_end];
            let after_name = &rest[name_end + 1..];
            let Some(comma) = after_name.find(',') else {
                continue;
            };
            let stage_field = &after_name[comma + 1..];
            let stage = stage_field
                .find([',', '}'])
                .map_or(stage_field, |end| &stage_field[..end])
                .trim();
            fixtures.push((name, stage));
        }
        fixtures
    }

    #[test]
    fn fixture_names_and_stages_match_the_cpp_tool_source() {
        let cpp = cpp_tool_fixtures();
        let xtask: Vec<&'static str> = FIXTURES.iter().map(|fixture| fixture.name).collect();
        let cpp_names: Vec<&'static str> = cpp.iter().copied().map(|(name, _)| name).collect();
        assert_eq!(xtask, cpp_names);
        assert_eq!(
            cpp,
            vec![
                ("p4-trivial-vs", "MESA_SHADER_VERTEX"),
                ("p4-trivial-fs", "MESA_SHADER_FRAGMENT"),
                ("alu-vs", "MESA_SHADER_VERTEX"),
                ("alu-fs", "MESA_SHADER_FRAGMENT"),
            ]
        );
    }

    #[test]
    fn pipe_formats_match_the_cpp_tool_source() {
        for assertion in [
            format!("PIPE_FORMAT_R32G32B32_FLOAT == {PIPE_FORMAT_R32G32B32_FLOAT});"),
            format!("PIPE_FORMAT_R32G32_FLOAT == {PIPE_FORMAT_R32G32_FLOAT});"),
        ] {
            assert!(PARITY_TOOL_SRC.contains(&assertion), "{assertion}");
        }
    }

    #[test]
    fn blob_extension_matches_the_cpp_tool_source() {
        // The C++ capture tool names each blob with a "%s/%s<ext>" snprintf
        // format. Pull the extension it appends and pin it to BLOB_EXT so the
        // Rust and C++ halves cannot drift apart.
        let after_anchor = PARITY_TOOL_SRC
            .split_once("\"%s/%s")
            .map_or("", |(_, rest)| rest);
        let ext = after_anchor.split_once('"').map_or("", |(head, _)| head);
        assert_eq!(
            ext, BLOB_EXT,
            "the C++ tool blob extension differs from BLOB_EXT"
        );
    }

    #[test]
    fn replay_uses_only_explicit_knobs() {
        for (passes_nir_validation, expected) in [
            (true, vec![b"LG1XX_VTF=1".as_slice()]),
            (false, vec![b"LG1XX_VTF=1", b"NIR_DEBUG=novalidate"]),
        ] {
            let fixture = Fixture {
                name: "x",
                attr_src_formats: &[],
                knobs: &[("LG1XX_VTF", "1")],
                passes_nir_validation,
            };
            let mut command = Command::new("env");
            command.arg("-0").env("LG1XX_FS_UBO_FIX", "0");
            replay_env(&mut command, &fixture);
            let output = capture_stdout(command).unwrap();
            let mut vars: Vec<_> = output
                .split(|b| *b == 0)
                .filter(|line| !line.is_empty() && !line.starts_with(b"PATH="))
                .collect();
            vars.sort_unstable();
            assert_eq!(vars, expected);
        }
    }

    #[test]
    fn replays_agree_detects_a_one_word_divergence() {
        let same = b"words 2 00000000 abcdef01\nregs 0 4294967295\n";
        assert!(replays_agree(same, same));
        let different = b"words 2 00000001 abcdef01\nregs 0 4294967295\n";
        assert!(!replays_agree(same, different));
    }

    #[test]
    fn identical_invalid_replays_fail() {
        for bad in [
            b"".as_slice(),
            b"words 0\nregs 0 0\n",
            b"words 1 00000000\n",
            b"words 1 00000000\nregs 0 0",
            b"words 2 00000000\nregs 0 0\n",
            b"words 1 00000000 00000001\nregs 0 0\n",
            b"words 1 0000000\nregs 0 0\n",
            b"words 1 0000000g\nregs 0 0\n",
            b"words 1 0000000\xff\nregs 0 0\n",
            b"words 1 00000000\nregs 0\n",
            b"words 1 00000000\nregs 0 0 0\n",
            b"words 1 00000000\nregs +1 0\n",
            b"words 1 00000000\nregs 0 4294967296\n",
            b"words 1 00000000\nregs 0 0\n\n",
        ] {
            assert!(!replays_agree(bad, bad), "{bad:?}");
        }
    }

    #[test]
    fn check_blob_sha256_detects_a_corrupted_blob() {
        let bytes = b"a serialized nir blob";
        let good = gen_isa::sha256_hex(bytes);
        assert!(check_blob_sha256("f", &good, bytes).is_ok());
        assert!(check_blob_sha256("f", "00", bytes).is_err());
    }

    #[test]
    fn check_entry_metadata_pins_blob_formats_and_knobs_to_the_fixture() {
        const FORMATS: &[u32] = &[16, 32];
        const KNOBS: &[(&str, &str)] = &[("A", "1")];
        let fixture = Fixture {
            name: "x",
            attr_src_formats: FORMATS,
            knobs: KNOBS,
            passes_nir_validation: true,
        };
        let good = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&good, &fixture).is_ok());
        assert_eq!(fixture.formats(), "10,20");
        let bad_blob = json!({
            "name": "x",
            "blob": "y.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&bad_blob, &fixture).is_err());
        let bad_formats = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16],
            "knobs": [["A", "1"]]
        });
        assert!(check_entry_metadata(&bad_formats, &fixture).is_err());
        let bad_knobs = json!({
            "name": "x",
            "blob": "x.nirbin",
            "attr_src_formats": [16, 32],
            "knobs": []
        });
        assert!(check_entry_metadata(&bad_knobs, &fixture).is_err());
    }
}
