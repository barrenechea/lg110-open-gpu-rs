use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Paths;
use crate::closed_files::{self, CLOSED_DIR, CLOSED_FILES_TSV};
use crate::gen_isa::{FORMULAS_TSV, INSTBITS_TSV};
use crate::libdrm_difftest::LIBDRM;
use crate::parity::MESA_BUILD;
use crate::verify_core::contents::{
    COMPILE_COMMANDS, CONFIGURED_FILES, DDX, MIN_VENDOR_KERNEL_FILES, OPT_PATCHES, VENDOR_KERNEL,
};
use crate::verify_core::firmware::{FIRMWARE, PACKAGE};
use crate::verify_core::isa::{BODY_MAP, BSTRINS_PROOF, INSTBITS_ADDRESS, INSTBITS_SIZE, OPNAMES};
use crate::verify_core::sources::{
    DRIVER, INTEGRATION_PATCH, KERNEL, KERNEL_MAIN, MESON_OPTIONS, MIN_DRIVER_FILES,
    MIN_KERNEL_FILES, MIN_VULKAN_FILES, MIN_WINSYS_FILES, VULKAN, WINSYS,
};
use crate::verify_core::toolchain::{CROSS_GCC, INCLUDE_FOLDERS, SMOKE_SOURCE, SYSROOT, TBLGEN};
use crate::verify_core::{git_output, walk_files};

const TBLGEN_TEXT: &str = "LLVM (http://llvm.org/):\n  LLVM version 8.0.1\n  Optimized build.\n  Default target: x86_64-pc-linux-gnu\n  Host CPU: goldmont\n";
pub(super) const EM_LOONGARCH: u16 = 258;
const LINKED_FOLDERS: [&str; 7] = [
    "src",
    "build/env",
    "build/trees",
    "build/recipes",
    "bridge",
    "firmware",
    "vendor/kernel-gpl",
];
const COMPILE_COMMANDS_TEXT: &str = r#"[{"file": "../src/gallium/drivers/lg1xx/a.c"}, {"file": "../src/gallium/winsys/lg1xx/drm/b.c"}, {"directory": "."}]"#;
pub(super) const NO_OBJECT: &str = "1111111111111111111111111111111111111111";
const IGNORE_FILE: &str = ".gitignore";
const GIT_SETTINGS: &str = "[core]\n\texcludesFile = /dev/null\n\tattributesFile = /dev/null\n";
const FILES: [&str; 6] = [
    INSTBITS_TSV,
    OPNAMES,
    BODY_MAP,
    FORMULAS_TSV,
    BSTRINS_PROOF,
    CLOSED_FILES_TSV,
];
const PT_LOAD: u32 = 1;
const PT_NOTE: u32 = 4;
const ELF_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: u16 = 56;
const SEGMENT_START: u64 = 0x1000;
const TABLE_START: u64 = 0x1040;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ClosedFile {
    Real,
    Built(Box<Elf>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Entry {
    File(Vec<u8>),
    Program(Vec<u8>, u32),
    Folder,
    Link(String),
}

pub(super) type Entries = BTreeMap<String, Entry>;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tree {
    Real,
    Built(Entries),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fixture {
    pub(super) tree: Tree,
    pub(super) repo: PathBuf,
    pub(super) files: BTreeMap<&'static str, Vec<u8>>,
    pub(super) closed: ClosedFile,
    closed_name: String,
}

impl Fixture {
    pub(super) fn load(paths: &Paths) -> Result<Self, Box<dyn Error>> {
        let closed_name = closed_files::file_needed_by(&paths.repo, "A2")?;
        let mut files = BTreeMap::new();
        for file in FILES {
            files.insert(file, fs::read(paths.repo.join(file))?);
        }
        Ok(Self {
            tree: Tree::Built(build_tree(&paths.repo)?),
            repo: paths.repo.clone(),
            files,
            closed: ClosedFile::Built(Box::new(Elf::new()?)),
            closed_name,
        })
    }

    /// Adds the real libdrm folder and the ignore file of the repository.
    pub(super) fn with_libdrm(&self) -> Result<Self, Box<dyn Error>> {
        let mut fixture = self.clone();
        for path in walk_files(&self.repo.join(LIBDRM)) {
            let name = path.strip_prefix(&self.repo)?;
            let name = name.to_str().ok_or("a libdrm file name is not UTF-8")?;
            fixture.set(name, read_entry(&path)?)?;
        }
        fixture.set(IGNORE_FILE, read_entry(&self.repo.join(IGNORE_FILE))?)?;
        Ok(fixture)
    }

    pub(super) fn real_closed(&self) -> PathBuf {
        self.repo.join(CLOSED_DIR).join(&self.closed_name)
    }

    pub(super) fn write(&self, root: &Path) -> Result<(), Box<dyn Error>> {
        let closed = root.join(CLOSED_DIR);
        for directory in [&closed, &root.join("truth/isa"), &root.join("truth/rules")] {
            fs::create_dir_all(directory)?;
        }
        for (file, contents) in &self.files {
            fs::write(root.join(file), contents)?;
        }
        match &self.closed {
            ClosedFile::Real => symlink(self.real_closed(), closed.join(&self.closed_name))?,
            ClosedFile::Built(elf) => fs::write(closed.join(&self.closed_name), elf.build()?)?,
        }
        match &self.tree {
            Tree::Built(entries) => {
                write_entries(root, entries)?;
                start_repository(root)
            }
            Tree::Real => link_folders(root, &self.repo),
        }
    }

    pub(super) fn entries(
        &mut self,
        edit: impl FnOnce(&mut Entries),
    ) -> Result<(), Box<dyn Error>> {
        match &mut self.tree {
            Tree::Built(entries) => {
                edit(entries);
                Ok(())
            }
            Tree::Real => Err("the tree is not a built one".into()),
        }
    }

    pub(super) fn set(&mut self, name: &str, entry: Entry) -> Result<(), Box<dyn Error>> {
        self.entries(|entries| drop(entries.insert(name.to_owned(), entry)))
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        self.entries(|entries| drop(entries.remove(name)))
    }

    pub(super) fn remove_folder(&mut self, folder: &str) -> Result<(), Box<dyn Error>> {
        let prefix = format!("{folder}/");
        self.entries(|entries| entries.retain(|name, _| !name.starts_with(&prefix)))
    }

    pub(super) fn entry_bytes(&mut self, name: &str) -> Result<&mut Vec<u8>, Box<dyn Error>> {
        let Tree::Built(entries) = &mut self.tree else {
            return Err("the tree is not a built one".into());
        };
        match entries.get_mut(name) {
            Some(Entry::File(contents) | Entry::Program(contents, _)) => Ok(contents),
            _ => Err(format!("the fixture has no file {name}").into()),
        }
    }

    pub(super) fn bytes(&mut self, file: &str) -> Result<&mut Vec<u8>, Box<dyn Error>> {
        self.files
            .get_mut(file)
            .ok_or_else(|| format!("the fixture has no {file}").into())
    }

    /// Edits the lines of a text file.
    pub(super) fn lines(
        &mut self,
        file: &str,
        edit: impl FnOnce(&mut Vec<String>),
    ) -> Result<(), Box<dyn Error>> {
        let bytes = self.bytes(file)?;
        let mut lines: Vec<String> = std::str::from_utf8(bytes)?
            .lines()
            .map(str::to_owned)
            .collect();
        edit(&mut lines);
        *bytes = (lines.join("\n") + "\n").into_bytes();
        Ok(())
    }

    /// Edits the cells of the row of one opcode.
    pub(super) fn row(
        &mut self,
        file: &str,
        opcode: usize,
        edit: impl FnOnce(&mut Vec<String>),
    ) -> Result<(), Box<dyn Error>> {
        let prefix = format!("{opcode}\t");
        let mut found = false;
        self.lines(file, |lines| {
            if let Some(line) = lines.iter_mut().find(|line| line.starts_with(&prefix)) {
                let mut cells: Vec<String> = line.split('\t').map(str::to_owned).collect();
                edit(&mut cells);
                *line = cells.join("\t");
                found = true;
            }
        })?;
        if found {
            Ok(())
        } else {
            Err(format!("{file} has no row {opcode}").into())
        }
    }

    pub(super) fn set_cell(
        &mut self,
        file: &str,
        opcode: usize,
        column: usize,
        text: &str,
    ) -> Result<(), Box<dyn Error>> {
        self.row(file, opcode, |cells| text.clone_into(&mut cells[column]))
    }

    pub(super) fn elf(&mut self, edit: impl FnOnce(&mut Elf)) -> Result<(), Box<dyn Error>> {
        match &mut self.closed {
            ClosedFile::Built(elf) => {
                edit(elf);
                Ok(())
            }
            ClosedFile::Real => Err("the closed file is not a built one".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Segment {
    pub(super) kind: u32,
    pub(super) offset: u64,
    pub(super) address: u64,
    pub(super) file_size: u64,
    pub(super) memory_size: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Elf {
    pub(super) magic: [u8; 4],
    pub(super) class: u8,
    pub(super) data: u8,
    pub(super) program_headers_start: usize,
    pub(super) program_header_size: u16,
    pub(super) note: Segment,
    pub(super) above: Segment,
    pub(super) table: Segment,
    pub(super) later: Option<Segment>,
    pub(super) headers_past_end: usize,
    pub(super) words: Vec<u64>,
    pub(super) missing_bytes: usize,
}

impl Elf {
    /// Makes a small ELF file that maps the opcode table where the closed library does.
    fn new() -> Result<Self, Box<dyn Error>> {
        let before_table = TABLE_START - SEGMENT_START;
        let size = before_table + u64::try_from(INSTBITS_SIZE)?;
        Ok(Self {
            magic: *b"\x7fELF",
            class: 2,
            data: 1,
            program_headers_start: ELF_HEADER_SIZE,
            program_header_size: PROGRAM_HEADER_SIZE,
            note: Segment {
                kind: PT_NOTE,
                offset: 0,
                address: 0,
                file_size: 64,
                memory_size: 64,
            },
            above: Segment {
                kind: PT_LOAD,
                offset: 0,
                address: INSTBITS_ADDRESS + 0x10_0000,
                file_size: 64,
                memory_size: 64,
            },
            table: Segment {
                kind: PT_LOAD,
                offset: SEGMENT_START,
                address: INSTBITS_ADDRESS - before_table,
                file_size: size,
                memory_size: size,
            },
            later: None,
            headers_past_end: 0,
            words: lg1xx_isa::INSTBITS.to_vec(),
            missing_bytes: 0,
        })
    }

    /// Makes the segment of the table start at the table.
    pub(super) fn start_at_table(&mut self) {
        let before_table = INSTBITS_ADDRESS - self.table.address;
        self.table.address += before_table;
        self.table.offset += before_table;
        self.table.file_size -= before_table;
        self.table.memory_size -= before_table;
    }

    fn build(&self) -> Result<Vec<u8>, Box<dyn Error>> {
        let little = self.data == 1;
        let mut file = vec![0; usize::try_from(TABLE_START)?];
        file[..4].copy_from_slice(&self.magic);
        file[4] = self.class;
        file[5] = self.data;
        let headers_start = u64::try_from(self.program_headers_start)?;
        put(&mut file, 0x20, 8, headers_start, little);
        put(&mut file, 0x36, 2, self.program_header_size.into(), little);
        let segments: Vec<&Segment> = [&self.note, &self.above, &self.table]
            .into_iter()
            .chain(&self.later)
            .collect();
        let header_count = u64::try_from(segments.len() + self.headers_past_end)?;
        put(&mut file, 0x38, 2, header_count, little);
        for (index, segment) in segments.into_iter().enumerate() {
            let start = self.program_headers_start + index * usize::from(self.program_header_size);
            put(&mut file, start, 4, segment.kind.into(), little);
            put(&mut file, start + 8, 8, segment.offset, little);
            put(&mut file, start + 16, 8, segment.address, little);
            put(&mut file, start + 32, 8, segment.file_size, little);
            put(&mut file, start + 40, 8, segment.memory_size, little);
        }
        for word in &self.words {
            file.extend(word.to_le_bytes());
        }
        file.truncate(file.len() - self.missing_bytes);
        Ok(file)
    }
}

fn put(file: &mut [u8], offset: usize, width: usize, value: u64, little: bool) {
    let field = &mut file[offset..offset + width];
    if little {
        field.copy_from_slice(&value.to_le_bytes()[..width]);
    } else {
        field.copy_from_slice(&value.to_be_bytes()[8 - width..]);
    }
}

/// Makes the files besides the ISA tables with which no gate fails, each count at its limit.
fn build_tree(repo: &Path) -> Result<Entries, Box<dyn Error>> {
    let mut entries = Entries::new();
    for (folder, count) in [
        (DRIVER, MIN_DRIVER_FILES),
        (WINSYS, MIN_WINSYS_FILES),
        (VULKAN, MIN_VULKAN_FILES),
        (KERNEL, MIN_KERNEL_FILES - 1),
        (VENDOR_KERNEL, MIN_VENDOR_KERNEL_FILES),
    ] {
        entries.insert(format!("{folder}/inner/0"), Entry::File(Vec::new()));
        for index in 1..count {
            entries.insert(format!("{folder}/{index}"), Entry::File(Vec::new()));
        }
    }
    let patch = fs::read(repo.join(INTEGRATION_PATCH))?;
    let options = r#"[{"name": "a", "value": 1}, {"name": "vulkan-drivers", "value": []}, {"name": "b", "value": true}]"#;
    entries.extend([
        (format!("{KERNEL}/{KERNEL_MAIN}"), Entry::File(Vec::new())),
        (INTEGRATION_PATCH.to_owned(), Entry::File(patch)),
        (MESON_OPTIONS.to_owned(), Entry::File(options.into())),
        (
            TBLGEN.to_owned(),
            shell_script(&format!("cat <<'END'\n{TBLGEN_TEXT}END\n")),
        ),
        (CROSS_GCC.to_owned(), fake_gcc(EM_LOONGARCH)?),
        (format!("{OPT_PATCHES}/a.patch"), Entry::File(Vec::new())),
        (format!("{DDX}/inner/COPYING"), Entry::File(Vec::new())),
        (
            format!("{MESA_BUILD}/{COMPILE_COMMANDS}"),
            Entry::File(COMPILE_COMMANDS_TEXT.into()),
        ),
    ]);
    entries.extend(
        CONFIGURED_FILES.map(|file| (format!("{MESA_BUILD}/{file}"), Entry::File(Vec::new()))),
    );
    for (file, _) in PACKAGE {
        let name = format!("{FIRMWARE}/{file}");
        let contents = fs::read(repo.join(&name))?;
        entries.insert(name, Entry::File(contents));
    }
    entries.extend(INCLUDE_FOLDERS.map(|folder| (format!("{SYSROOT}/{folder}"), Entry::Folder)));
    Ok(entries)
}

pub(super) fn shell_script(code: &str) -> Entry {
    Entry::Program(format!("#!/bin/sh\n{code}").into_bytes(), 0o755)
}

/// Makes a compiler that accepts only the smoke program and writes an ELF header for a machine.
pub(super) fn fake_gcc(machine: u16) -> Result<Entry, Box<dyn Error>> {
    let mut octal = String::new();
    for byte in executable_header(machine) {
        write!(octal, "\\{byte:03o}")?;
    }
    Ok(shell_script(&format!(
        "[ \"$1 $2\" = '-O0 -o' ] || exit 1\n[ \"$(cat \"$4\"; echo end)\" = '{SMOKE_SOURCE}end' ] || exit 1\nprintf '{octal}' > \"$3\"\n"
    )))
}

/// Makes an ELF64 executable without segments and sections, one byte longer than its header.
pub(super) fn executable_header(machine: u16) -> Vec<u8> {
    let mut file = vec![0; ELF_HEADER_SIZE + 1];
    file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    put(&mut file, 0x10, 2, 2, true);
    put(&mut file, 0x12, 2, machine.into(), true);
    put(&mut file, 0x14, 4, 1, true);
    put(&mut file, 0x34, 2, 64, true);
    put(&mut file, 0x36, 2, PROGRAM_HEADER_SIZE.into(), true);
    put(&mut file, 0x3a, 2, 64, true);
    file
}

fn read_entry(path: &Path) -> Result<Entry, Box<dyn Error>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_symlink() {
        let target = fs::read_link(path)?;
        let target = target.to_str().ok_or("a link target is not UTF-8")?;
        return Ok(Entry::Link(target.to_owned()));
    }
    let contents = fs::read(path)?;
    let mode = metadata.permissions().mode() & 0o777;
    Ok(if mode & 0o111 == 0 {
        Entry::File(contents)
    } else {
        Entry::Program(contents, mode)
    })
}

fn write_entries(root: &Path, entries: &Entries) -> Result<(), Box<dyn Error>> {
    for (name, entry) in entries {
        let path = root.join(name);
        fs::create_dir_all(path.parent().ok_or("an entry has no folder")?)?;
        match entry {
            Entry::File(contents) => fs::write(path, contents)?,
            Entry::Program(contents, mode) => {
                fs::write(&path, contents)?;
                fs::set_permissions(path, fs::Permissions::from_mode(*mode))?;
            }
            Entry::Folder => fs::create_dir_all(path)?,
            Entry::Link(target) => symlink(target, path)?,
        }
    }
    Ok(())
}

fn link_folders(root: &Path, repo: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(root.join("build"))?;
    for folder in LINKED_FOLDERS {
        symlink(repo.join(folder), root.join(folder))?;
    }
    Ok(())
}

/// Makes the fixture a git repository of its own that takes no ignore or attributes file of the user.
fn start_repository(root: &Path) -> Result<(), Box<dyn Error>> {
    isolated_git(
        root,
        &["init", "-q", "--template=", "--object-format=sha1", "."],
    )?;
    OpenOptions::new()
        .append(true)
        .open(root.join(".git/config"))?
        .write_all(GIT_SETTINGS.as_bytes())?;
    for folder in [FIRMWARE, LIBDRM] {
        if root.join(folder).exists() {
            isolated_git(root, &["add", folder])?;
        }
    }
    Ok(())
}

/// Runs git without the settings of the user and the system.
pub(super) fn isolated_git(folder: &Path, arguments: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = git_output(isolated_git_command(folder).args(arguments))?;
    Ok(String::from_utf8(output)?)
}

/// Changes the git index with lines that `git update-index --index-info` reads.
pub(super) fn set_index_entries(root: &Path, entries: &str) -> Result<(), Box<dyn Error>> {
    let file = root.join("index-entries");
    fs::write(&file, entries)?;
    git_output(
        isolated_git_command(root)
            .args(["update-index", "--index-info"])
            .stdin(File::open(file)?),
    )
    .map(drop)
}

fn isolated_git_command(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1");
    command
}
