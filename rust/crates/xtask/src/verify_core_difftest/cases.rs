use std::error::Error;
use std::path::Path;

use super::fixture::{ClosedFile, Fixture};
use super::{contents_cases, dev_env_cases, firmware_cases, libdrm_cases, tree_cases};
use crate::closed_files::CLOSED_FILES_TSV;
use crate::gen_isa::{FORMULAS_TSV, INSTBITS_TSV, OPCODE_COUNT};
use crate::verify_core::isa::{BODY_MAP, BSTRINS_PROOF, INSTBITS_ADDRESS, OPNAMES};
use Expected::{Fails, Raises};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Expected {
    Passes,
    Fails,
    Raises,
    Skips,
    Warns,
}

pub(super) type Changed = Result<(), Box<dyn Error>>;
type Edit = fn(&mut Fixture) -> Changed;
type Step = fn(&Path) -> Changed;
pub(super) type Verdicts = &'static [(&'static str, Expected)];

#[derive(Debug, Clone, Copy)]
pub(super) enum Change {
    None,
    Edit(Edit),
    Step(Step),
}

#[derive(Debug)]
pub(super) struct Case {
    pub(super) name: &'static str,
    pub(super) expected: Vec<(&'static str, Expected)>,
    pub(super) change: Change,
    pub(super) required: &'static [&'static str],
    pub(super) has_fixed_records: bool,
    pub(super) has_libdrm: bool,
}

const LAST: usize = OPCODE_COUNT - 1;
pub(super) const ALL_PASS: Verdicts = &[];
const NO_ROWS: Verdicts = &[("A1", Raises), ("A2", Fails), ("A3", Fails), ("B2", Fails)];
const ONE_ROW_LESS: Verdicts = &[("A1", Fails), ("A2", Fails), ("A3", Fails), ("B2", Fails)];
const WRONG_BITS: Verdicts = &[("A2", Fails), ("B2", Fails)];

pub(super) fn case(name: &'static str, expected: Verdicts, edit: Edit) -> Case {
    changed_case(name, expected, Change::Edit(edit))
}

/// Makes a case that changes the files or the git index after the Mesa source is assembled.
pub(super) fn step_case(name: &'static str, expected: Verdicts, step: Step) -> Case {
    changed_case(name, expected, Change::Step(step))
}

fn unedited(name: &'static str) -> Case {
    changed_case(name, ALL_PASS, Change::None)
}

pub(super) fn changed_case(name: &'static str, expected: Verdicts, change: Change) -> Case {
    Case {
        name,
        expected: expected.to_vec(),
        change,
        required: &[],
        has_fixed_records: false,
        has_libdrm: false,
    }
}

/// Lists the cases with the verdicts the Python script must give.
pub(super) fn all(original: &Fixture) -> Vec<Case> {
    let mut cases = vec![
        unedited("built ELF"),
        case(
            "real closed file",
            if original.real_closed().exists() {
                ALL_PASS
            } else {
                &[("A2", Raises)]
            },
            |fixture| {
                fixture.closed = ClosedFile::Real;
                Ok(())
            },
        ),
    ];
    cases.extend(instbits_rows());
    cases.extend(instbits_numbers());
    cases.extend(opnames());
    cases.extend(body_map());
    cases.extend(formulas());
    cases.extend(elf_header());
    cases.extend(elf_segments());
    cases.extend(bstrins_proof());
    cases.extend(closed_table());
    cases.extend(tree_cases::all(original));
    cases.extend(firmware_cases::all());
    cases.extend(contents_cases::all());
    cases.extend(libdrm_cases::all());
    cases.extend(dev_env_cases::all());
    cases.extend(required_gates());
    cases
}

fn instbits_rows() -> Vec<Case> {
    vec![
        case("instbits: last row removed", ONE_ROW_LESS, |fixture| {
            fixture.lines(INSTBITS_TSV, |lines| drop(lines.pop()))
        }),
        case("instbits: two rows swapped", &[("A1", Fails)], |fixture| {
            fixture.lines(INSTBITS_TSV, |lines| lines.swap(10, 20))
        }),
        case("instbits: row with two cells", ONE_ROW_LESS, |fixture| {
            fixture.row(INSTBITS_TSV, 7, |cells| cells.truncate(2))
        }),
        case("instbits: row with a fourth cell", ALL_PASS, |fixture| {
            fixture.row(INSTBITS_TSV, 7, |cells| cells.push("more".to_owned()))
        }),
        case("instbits: CRLF line ends", ALL_PASS, |fixture| {
            replace_line_ends(fixture, INSTBITS_TSV, "\r\n")
        }),
        case("instbits: lone CR line ends", ALL_PASS, |fixture| {
            replace_line_ends(fixture, INSTBITS_TSV, "\r")
        }),
        case(
            "instbits: space after a name",
            &[("A3", Fails)],
            |fixture| fixture.row(INSTBITS_TSV, 7, |cells| cells[2].push(' ')),
        ),
        case(
            "instbits: name that is not UTF-8",
            &[("A3", Fails)],
            |fixture| {
                let bytes = fixture.bytes(INSTBITS_TSV)?;
                let end = bytes.len() - 2;
                bytes[end] = 0xff;
                Ok(())
            },
        ),
        case("instbits: number twice", ONE_ROW_LESS, |fixture| {
            fixture.lines(INSTBITS_TSV, |lines| {
                lines.push(format!("{LAST}\t0x1\tV_XOR_B32_e64_vi"));
            })
        }),
        case("instbits: file missing", NO_ROWS, |fixture| {
            fixture.files.remove(INSTBITS_TSV);
            Ok(())
        }),
    ]
}

fn instbits_numbers() -> Vec<Case> {
    vec![
        case("instbits: number forms", ALL_PASS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, 5, 0, " 5")?;
            fixture.set_cell(INSTBITS_TSV, 6, 0, "+6")?;
            fixture.set_cell(INSTBITS_TSV, 7, 1, "0X0")?;
            fixture.set_cell(INSTBITS_TSV, LAST, 1, "d1150000")
        }),
        case(
            "instbits: number -1",
            &[("A1", Fails), ("A3", Fails), ("B2", Fails)],
            |fixture| fixture.set_cell(INSTBITS_TSV, LAST, 0, "-1"),
        ),
        case(
            "instbits: number 3669",
            &[("A1", Fails), ("A2", Raises), ("A3", Fails), ("B2", Fails)],
            |fixture| fixture.set_cell(INSTBITS_TSV, LAST, 0, "3669"),
        ),
        case("instbits: number that is not one", NO_ROWS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, LAST, 0, "0x3668")
        }),
        case("instbits: value that is not hex", NO_ROWS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, LAST, 1, "0xg")
        }),
        case("instbits: value of 65 bits", WRONG_BITS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, 0, 1, "0x10000000000000000")
        }),
        case("instbits: value below 0", WRONG_BITS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, 0, 1, "-0x1")
        }),
        case("instbits: two values changed", WRONG_BITS, |fixture| {
            fixture.set_cell(INSTBITS_TSV, 0, 1, "0x1")?;
            fixture.set_cell(INSTBITS_TSV, LAST, 1, "0x1")
        }),
    ]
}

fn opnames() -> Vec<Case> {
    const FAILS: Verdicts = &[("A3", Fails)];
    vec![
        case("opnames: two names changed", FAILS, |fixture| {
            fixture.set_cell(OPNAMES, 6, 1, "OTHER")?;
            fixture.set_cell(OPNAMES, 7, 1, "OTHER")
        }),
        case("opnames: two names missing", FAILS, |fixture| {
            fixture.lines(OPNAMES, |lines| drop(lines.drain(6..8)))
        }),
        case("opnames: number twice", FAILS, |fixture| {
            fixture.lines(OPNAMES, |lines| lines.push("7\tOTHER".to_owned()))
        }),
        case("opnames: number with a sign", FAILS, |fixture| {
            fixture.set_cell(OPNAMES, 7, 0, "+7")
        }),
        case("opnames: number after a space", FAILS, |fixture| {
            fixture.set_cell(OPNAMES, 7, 0, " 7")
        }),
        case("opnames: row with one cell", FAILS, |fixture| {
            fixture.row(OPNAMES, 7, |cells| cells.truncate(1))
        }),
        case("opnames: row with a third cell", ALL_PASS, |fixture| {
            fixture.row(OPNAMES, 7, |cells| cells.push("more".to_owned()))
        }),
        case(
            "opnames: row with an empty first cell",
            ALL_PASS,
            |fixture| fixture.lines(OPNAMES, |lines| lines.push("\tMORE".to_owned())),
        ),
        case("opnames: added row", ALL_PASS, |fixture| {
            fixture.lines(OPNAMES, |lines| lines.push("3669\tMORE".to_owned()))
        }),
    ]
}

fn body_map() -> Vec<Case> {
    const FAILS: Verdicts = &[("B1", Fails)];
    vec![
        case("body map: body renamed", FAILS, |fixture| {
            fixture.set_cell(BODY_MAP, 0, 2, "0xdeadbeef")
        }),
        case("body map: two bodies merged", FAILS, |fixture| {
            let mut first = String::new();
            fixture.row(BODY_MAP, 0, |cells| first.clone_from(&cells[2]))?;
            let mut last = String::new();
            fixture.row(BODY_MAP, LAST, |cells| last.clone_from(&cells[2]))?;
            fixture.lines(BODY_MAP, |lines| {
                for line in lines {
                    *line = line.replace(&format!("\t{last}\t"), &format!("\t{first}\t"));
                }
            })
        }),
        case("body map: comment and empty line", ALL_PASS, |fixture| {
            fixture.lines(BODY_MAP, |lines| {
                lines.insert(0, "# comment".to_owned());
                lines.insert(5, String::new());
            })
        }),
        case("body map: two rows swapped", FAILS, |fixture| {
            fixture.lines(BODY_MAP, |lines| lines.swap(10, 20))
        }),
        case("body map: last row removed", FAILS, |fixture| {
            fixture.lines(BODY_MAP, |lines| drop(lines.pop()))
        }),
        case("body map: number with a sign", FAILS, |fixture| {
            fixture.set_cell(BODY_MAP, 7, 0, "+7")
        }),
        case(
            "body map: row with an empty first cell",
            ALL_PASS,
            |fixture| fixture.lines(BODY_MAP, |lines| lines.push("\tMORE\t0x0".to_owned())),
        ),
        case(
            "body map: row with two cells",
            &[("B1", Raises)],
            |fixture| fixture.row(BODY_MAP, 7, |cells| cells.truncate(2)),
        ),
    ]
}

fn formulas() -> Vec<Case> {
    const FAILS: Verdicts = &[("B2", Fails)];
    vec![
        case("formulas: wrong InstBits", FAILS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 0, 3, "InstBits=0x1")
        }),
        case("formulas: no InstBits", FAILS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, LAST, 3, "none")?;
            fixture.set_cell(FORMULAS_TSV, 0, 3, "none")
        }),
        case("formulas: sign after 0x", FAILS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 0, 3, "InstBits=0x+0")
        }),
        case("formulas: second InstBits wrong", ALL_PASS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 0, 4, "InstBits=0x1")
        }),
        case("formulas: text after a second =", ALL_PASS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 0, 3, "InstBits=0x0=2")
        }),
        case("formulas: InstBits in the third cell", FAILS, |fixture| {
            fixture.row(FORMULAS_TSV, 0, |cells| cells.swap(2, 3))
        }),
        case(
            "formulas: InstBits in the fifth cell",
            ALL_PASS,
            |fixture| fixture.row(FORMULAS_TSV, 0, |cells| cells.swap(3, 4)),
        ),
        case("formulas: text before InstBits", FAILS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 0, 3, "XInstBits=0x0")
        }),
        case(
            "formulas: row with an empty first cell",
            ALL_PASS,
            |fixture| fixture.lines(FORMULAS_TSV, |lines| lines.push("\tMORE\t0x0".to_owned())),
        ),
        case("formulas: row with two cells", FAILS, |fixture| {
            fixture.row(FORMULAS_TSV, 0, |cells| cells.truncate(2))
        }),
        case("formulas: number with a sign", FAILS, |fixture| {
            fixture.set_cell(FORMULAS_TSV, 7, 0, "+7")
        }),
        case("formulas: two rows swapped", FAILS, |fixture| {
            fixture.lines(FORMULAS_TSV, |lines| lines.swap(10, 20))
        }),
        case("formulas: last row removed", FAILS, |fixture| {
            fixture.lines(FORMULAS_TSV, |lines| drop(lines.pop()))
        }),
    ]
}

fn elf_header() -> Vec<Case> {
    const RAISES: Verdicts = &[("A2", Raises)];
    vec![
        case("ELF: wrong magic", RAISES, |fixture| {
            fixture.elf(|elf| elf.magic[3] = b'G')
        }),
        case("ELF: class 1", RAISES, |fixture| {
            fixture.elf(|elf| elf.class = 1)
        }),
        case("ELF: data byte 2", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.data = 2)
        }),
        case("ELF: data byte 0", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.data = 0)
        }),
        case("ELF: program headers of 64 bytes", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.program_header_size = 64)
        }),
        case("ELF: program headers at 128", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.program_headers_start = 128)
        }),
        case(
            "ELF: more headers than the file holds",
            ALL_PASS,
            |fixture| fixture.elf(|elf| elf.headers_past_end = 1000),
        ),
        case("ELF: high half of a word", &[("A2", Fails)], |fixture| {
            fixture.elf(|elf| elf.words[0] |= 1 << 63)
        }),
        case("ELF: file cut in the table", RAISES, |fixture| {
            fixture.elf(|elf| elf.missing_bytes = 1)
        }),
    ]
}

fn elf_segments() -> Vec<Case> {
    const RAISES: Verdicts = &[("A2", Raises)];
    vec![
        case("ELF: address in no segment", RAISES, |fixture| {
            fixture.elf(|elf| elf.table.address = INSTBITS_ADDRESS + 0x20_0000)
        }),
        case("ELF: segment one byte short", RAISES, |fixture| {
            fixture.elf(|elf| {
                elf.table.file_size -= 1;
                elf.table.memory_size -= 1;
            })
        }),
        case("ELF: file size one byte short", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.table.file_size -= 1)
        }),
        case("ELF: memory size one byte short", RAISES, |fixture| {
            fixture.elf(|elf| elf.table.memory_size -= 1)
        }),
        case("ELF: segment of 2^64-1 bytes", ALL_PASS, |fixture| {
            fixture.elf(|elf| elf.table.memory_size = u64::MAX)
        }),
        case("ELF: segment starts at the table", ALL_PASS, |fixture| {
            fixture.elf(super::fixture::Elf::start_at_table)
        }),
        case("ELF: second segment for the address", ALL_PASS, |fixture| {
            fixture.elf(|elf| {
                let mut later = elf.table.clone();
                later.offset = 0;
                elf.later = Some(later);
            })
        }),
        case("ELF: note covers the address", ALL_PASS, |fixture| {
            fixture.elf(|elf| {
                elf.note.address = elf.table.address;
                elf.note.memory_size = elf.table.memory_size;
            })
        }),
    ]
}

fn bstrins_proof() -> Vec<Case> {
    const FAILS: Verdicts = &[("B3", Fails)];
    vec![
        case("proof: exits with 1", FAILS, |fixture| {
            append(fixture, "import sys\nsys.exit(1)\n")
        }),
        case("proof: killed by a signal", FAILS, |fixture| {
            append(
                fixture,
                "import os, sys\nsys.stdout.flush()\nos.kill(os.getpid(), 9)\n",
            )
        }),
        case("proof: first word missing", FAILS, |fixture| {
            print_without(fixture, "0xe8102001")
        }),
        case("proof: second word missing", FAILS, |fixture| {
            print_without(fixture, "0xf8100003")
        }),
        case("proof: third word missing", FAILS, |fixture| {
            print_without(fixture, "0x1122330011667788")
        }),
        case("proof: prints on stderr", ALL_PASS, |fixture| {
            prepend(fixture, "import sys\nsys.stdout = sys.stderr\n")
        }),
        case("proof: opens a file next to it", ALL_PASS, |fixture| {
            append(fixture, "open('instbits.tsv').close()\n")
        }),
        case(
            "proof: output that is not UTF-8",
            &[("B3", Raises)],
            |fixture| append(fixture, "import sys\nsys.stdout.buffer.write(b'\\xff')\n"),
        ),
        case("proof: script missing", FAILS, |fixture| {
            fixture.files.remove(BSTRINS_PROOF);
            Ok(())
        }),
    ]
}

fn closed_table() -> Vec<Case> {
    const RAISES: Verdicts = &[("A2", Raises)];
    vec![
        case("closed files: table missing", RAISES, |fixture| {
            fixture.files.remove(CLOSED_FILES_TSV);
            Ok(())
        }),
        case("closed files: last row removed", RAISES, |fixture| {
            fixture.lines(CLOSED_FILES_TSV, |lines| drop(lines.pop()))
        }),
        case("closed files: CRLF line ends", RAISES, |fixture| {
            replace_line_ends(fixture, CLOSED_FILES_TSV, "\r\n")
        }),
    ]
}

fn required_gates() -> Vec<Case> {
    const TWO_FAIL: Verdicts = &[("A3", Fails), ("B1", Fails)];
    let break_two: Edit = |fixture| {
        fixture.set_cell(OPNAMES, 7, 1, "OTHER")?;
        fixture.set_cell(BODY_MAP, 0, 2, "0xdeadbeef")
    };
    let mut cases: Vec<Case> = [
        &[][..],
        &["A1"],
        &["B1"],
        &["A1", "B1"],
        &["B1", "A3"],
        &["B1", "B1"],
        &["Z9"],
        &["A1-instbits-shape"],
    ]
    .into_iter()
    .map(|required| Case {
        required,
        ..case("required gates, two fail", TWO_FAIL, break_two)
    })
    .collect();
    cases.extend(
        [&[][..], &["A1"], &["X1"], &["X2"], &["X3"]]
            .into_iter()
            .map(|required| Case {
                required,
                has_fixed_records: true,
                ..libdrm_cases::libdrm_case("fixed records", ALL_PASS, Change::None)
            }),
    );
    cases.push(Case {
        has_fixed_records: true,
        ..case("fixed records, two fail", TWO_FAIL, break_two)
    });
    cases
}

fn replace_line_ends(
    fixture: &mut Fixture,
    file: &str,
    line_end: &str,
) -> Result<(), Box<dyn Error>> {
    let bytes = fixture.bytes(file)?;
    *bytes = std::str::from_utf8(bytes)?
        .replace('\n', line_end)
        .into_bytes();
    Ok(())
}

fn append(fixture: &mut Fixture, code: &str) -> Result<(), Box<dyn Error>> {
    fixture.bytes(BSTRINS_PROOF)?.extend(code.bytes());
    Ok(())
}

fn prepend(fixture: &mut Fixture, code: &str) -> Result<(), Box<dyn Error>> {
    let bytes = fixture.bytes(BSTRINS_PROOF)?;
    *bytes = [code.as_bytes(), bytes].concat();
    Ok(())
}

/// Makes the proof script leave a word out of all it prints.
fn print_without(fixture: &mut Fixture, word: &str) -> Result<(), Box<dyn Error>> {
    prepend(
        fixture,
        &format!("import builtins\ndef print(text): builtins.print(text.replace('{word}', ''))\n"),
    )
}
