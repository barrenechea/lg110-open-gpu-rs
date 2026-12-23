use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::Paths;
use crate::closed_files::{self, CLOSED_DIR, CLOSED_FILES_TSV};
use crate::gen_isa::{FORMULAS_TSV, INSTBITS_TSV};
use crate::verify_core::isa::{BODY_MAP, BSTRINS_PROOF, INSTBITS_ADDRESS, INSTBITS_SIZE, OPNAMES};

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
pub(super) struct Fixture {
    pub(super) files: BTreeMap<&'static str, Vec<u8>>,
    pub(super) closed: ClosedFile,
    pub(super) real_closed: PathBuf,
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
            files,
            closed: ClosedFile::Built(Box::new(Elf::new()?)),
            real_closed: paths.repo.join(CLOSED_DIR).join(&closed_name),
            closed_name,
        })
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
            ClosedFile::Real => symlink(&self.real_closed, closed.join(&self.closed_name))?,
            ClosedFile::Built(elf) => fs::write(closed.join(&self.closed_name), elf.build()?)?,
        }
        Ok(())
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
