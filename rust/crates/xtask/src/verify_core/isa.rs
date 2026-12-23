use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use super::{Outcome, Record, Verdict};
use crate::closed_files::{self, CLOSED_DIR};
use crate::gen_isa::{FORMULAS_TSV, INSTBITS_TSV, OPCODE_COUNT};

pub(crate) const OPNAMES: &str = "truth/isa/opnames.txt";
pub(crate) const BODY_MAP: &str = "truth/isa/opcode_body_map.tsv";
pub(crate) const BSTRINS_PROOF: &str = "truth/isa/verify_bstrins_semantics.py";
pub(crate) const INSTBITS_ADDRESS: u64 = 0x1f8_f530;
const BSTRINS_WORDS: [&str; 3] = ["0xe8102001", "0xf8100003", "0x1122330011667788"];
pub(crate) const INSTBITS_SIZE: usize = OPCODE_COUNT * size_of::<u64>();
const DISTINCT_BODIES: usize = 79;
const PT_LOAD: u32 = 1;

type NumberedRow<'a> = (i128, Vec<&'a str>);

#[derive(Debug)]
struct InstBits {
    number: i128,
    bits: i128,
    name: String,
}

/// Runs gates A1 to B3.
pub(super) fn gates(repo: &Path) -> Vec<Record> {
    let (shape, rows) = match read_instbits(repo) {
        Ok(rows) => (Ok(instbits_shape(&rows)), rows),
        Err(err) => (Err(err), Vec::new()),
    };
    [
        ("A1-instbits-shape", shape),
        ("A2-instbits-recompute", instbits_recompute(repo, &rows)),
        ("A3-name-consistency", name_consistency(repo, &rows)),
        ("B1-body-map-shape", body_map_shape(repo)),
        ("B2-formula-shape", formula_shape(repo, &rows)),
        ("B3-bstrins-semantics", bstrins_semantics(repo)),
    ]
    .map(|(id, outcome)| Record { id, outcome })
    .into()
}

fn read_instbits(repo: &Path) -> Result<Vec<InstBits>, Box<dyn Error>> {
    let text = read_text(&repo.join(INSTBITS_TSV))?;
    let mut rows = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let [number, bits, name, ..] = cells(line).as_slice() {
            rows.push(InstBits {
                number: parse_decimal(number)?,
                bits: parse_hexadecimal(bits)?,
                name: (*name).to_owned(),
            });
        }
    }
    Ok(rows)
}

fn instbits_shape(rows: &[InstBits]) -> (Verdict, String) {
    let contiguous = is_opcode_range(rows.iter().map(|row| row.number));
    let detail = format!("rows={} contiguous={}", rows.len(), python_bool(contiguous));
    (Verdict::pass_if(contiguous), detail)
}

fn instbits_recompute(repo: &Path, rows: &[InstBits]) -> Outcome {
    let file = closed_files::file_needed_by(repo, "A2")?;
    let table = read_at_address(
        &repo.join(CLOSED_DIR).join(&file),
        INSTBITS_ADDRESS,
        INSTBITS_SIZE,
    )?;
    let (words, _) = table.as_chunks::<8>();
    let mut mismatched = 0;
    for row in rows {
        let index = if row.number < 0 {
            row.number + i128::try_from(words.len())?
        } else {
            row.number
        };
        let word = words
            .get(usize::try_from(index)?)
            .ok_or("a row is outside the table")?;
        if row.bits != i128::from(u64::from_le_bytes(*word)) {
            mismatched += 1;
        }
    }
    Ok((
        Verdict::pass_if(rows.len() == OPCODE_COUNT && mismatched == 0),
        format!(
            "recomputed {}/{OPCODE_COUNT} from {CLOSED_DIR}/{file} @{INSTBITS_ADDRESS:#x}, mismatch={mismatched}",
            rows.len()
        ),
    ))
}

fn name_consistency(repo: &Path, rows: &[InstBits]) -> Outcome {
    let text = read_text(&repo.join(OPNAMES))?;
    let names: HashMap<i128, &str> = numbered_rows(&text)?
        .iter()
        .filter_map(|(number, cells)| Some((*number, *cells.get(1)?)))
        .collect();
    let mut missing = 0;
    let mut mismatched = 0;
    for row in rows {
        match names.get(&row.number) {
            None => missing += 1,
            Some(name) if *name != row.name => mismatched += 1,
            Some(_) => {}
        }
    }
    Ok((
        Verdict::pass_if(rows.len() == OPCODE_COUNT && missing == 0 && mismatched == 0),
        format!(
            "rows={} opnames={} missing={missing} mismatched={mismatched}",
            rows.len(),
            names.len()
        ),
    ))
}

fn body_map_shape(repo: &Path) -> Outcome {
    let text = read_text(&repo.join(BODY_MAP))?;
    let rows = numbered_rows(&text)?;
    let bodies: HashSet<&str> = rows
        .iter()
        .map(|(_, cells)| cells.get(2).copied())
        .collect::<Option<_>>()
        .ok_or("a row has no body")?;
    let contiguous = is_opcode_range(rows.iter().map(|(number, _)| *number));
    Ok((
        Verdict::pass_if(contiguous && bodies.len() == DISTINCT_BODIES),
        format!(
            "rows={} distinct_bodies={} (expected {OPCODE_COUNT}/{DISTINCT_BODIES})",
            rows.len(),
            bodies.len()
        ),
    ))
}

fn formula_shape(repo: &Path, instbits: &[InstBits]) -> Outcome {
    let text = read_text(&repo.join(FORMULAS_TSV))?;
    let rows = numbered_rows(&text)?;
    let contiguous = is_opcode_range(rows.iter().map(|(number, _)| *number));
    let bits: HashMap<i128, i128> = instbits.iter().map(|row| (row.number, row.bits)).collect();
    let mut mismatched = 0;
    let mut missing = 0;
    for (number, cells) in &rows {
        let token = cells
            .iter()
            .skip(3)
            .find_map(|cell| cell.strip_prefix("InstBits="));
        let Some(token) = token else {
            missing += 1;
            continue;
        };
        let value = token.split('=').next().unwrap_or_default();
        let matches = bits
            .get(number)
            .is_some_and(|bits| parse_hexadecimal(value).is_ok_and(|value| value == *bits));
        if !matches {
            mismatched += 1;
        }
    }
    Ok((
        Verdict::pass_if(contiguous && mismatched == 0 && missing == 0),
        format!(
            "rows={} contiguous={} InstBits mismatched={mismatched} missing_token={missing}",
            rows.len(),
            python_bool(contiguous)
        ),
    ))
}

fn bstrins_semantics(repo: &Path) -> Outcome {
    let script = repo.join(BSTRINS_PROOF);
    let directory = script.parent().ok_or("the script has no folder")?;
    let output = Command::new("python3")
        .arg(&script)
        .current_dir(directory)
        .output()?;
    let status = output
        .status
        .code()
        .or_else(|| output.status.signal().map(|signal| -signal))
        .ok_or("the script has no exit status")?;
    let printed = [output.stdout, output.stderr].concat();
    let printed = String::from_utf8_lossy(&printed);
    let found = BSTRINS_WORDS.iter().all(|word| printed.contains(word));
    Ok((
        Verdict::pass_if(status == 0 && found),
        format!(
            "rc={status} all 3 oracle constants found={}",
            python_bool(found)
        ),
    ))
}

/// Reads a text file lossily, with each carriage return as a line end.
fn read_text(path: &Path) -> Result<String, Box<dyn Error>> {
    let raw = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(String::from_utf8_lossy(&raw).replace('\r', "\n"))
}

fn cells(line: &str) -> Vec<&str> {
    line.split('\t').collect()
}

fn numbered_rows(text: &str) -> Result<Vec<NumberedRow<'_>>, Box<dyn Error>> {
    text.lines()
        .map(cells)
        .filter_map(|cells| {
            let number = cells.first().filter(|number| is_digits(number))?;
            Some(parse_decimal(number).map(|number| (number, cells)))
        })
        .collect()
}

fn is_digits(cell: &str) -> bool {
    !cell.is_empty() && cell.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_opcode_range(numbers: impl Iterator<Item = i128>) -> bool {
    numbers.eq((0..).take(OPCODE_COUNT))
}

fn parse_decimal(text: &str) -> Result<i128, Box<dyn Error>> {
    parse_integer(text, 10)
}

fn parse_hexadecimal(text: &str) -> Result<i128, Box<dyn Error>> {
    parse_integer(text, 16)
}

/// Parses an integer in the forms Python's `int` takes.
fn parse_integer(text: &str, radix: u32) -> Result<i128, Box<dyn Error>> {
    let invalid = || format!("invalid number {text:?}");
    let trimmed = text.trim();
    let (negative, unsigned) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.trim_prefix('+')),
    };
    let digits = if radix == 16 {
        unsigned
            .strip_prefix("0x")
            .or_else(|| unsigned.strip_prefix("0X"))
            .unwrap_or(unsigned)
    } else {
        unsigned
    };
    if digits.starts_with(['+', '-']) {
        return Err(invalid().into());
    }
    let magnitude = i128::from_str_radix(digits, radix).map_err(|_| invalid())?;
    Ok(if negative { -magnitude } else { magnitude })
}

const fn python_bool(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}

/// Reads the bytes that an ELF64 file maps at an address.
fn read_at_address(path: &Path, address: u64, size: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    let file = File::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let [m0, m1, m2, m3, class, data] = read_array(&file, 0)?;
    if [m0, m1, m2, m3] != *b"\x7fELF" {
        return Err("not ELF".into());
    }
    if class != 2 {
        return Err("not ELF64".into());
    }
    let little = data == 1;
    let headers = u64::from_le_bytes(read_field(&file, little, 0x20)?);
    let header_size = u16::from_le_bytes(read_field(&file, little, 0x36)?);
    let header_count = u16::from_le_bytes(read_field(&file, little, 0x38)?);
    let end = u128::from(address) + u128::try_from(size)?;
    for index in 0..header_count {
        let header = u64::from(index)
            .checked_mul(u64::from(header_size))
            .and_then(|offset| offset.checked_add(headers))
            .ok_or("a program header is past the end")?;
        let segment = Segment::read(&file, little, header)?;
        if segment.kind == PT_LOAD
            && segment.address <= address
            && end <= u128::from(segment.address) + u128::from(segment.memory_size)
        {
            let offset = segment
                .offset
                .checked_add(address - segment.address)
                .ok_or("the table is past the end")?;
            let mut bytes = vec![0; size];
            file.read_exact_at(&mut bytes, offset)?;
            return Ok(bytes);
        }
    }
    Err(format!("address {address:#x} is in no PT_LOAD").into())
}

#[derive(Debug)]
struct Segment {
    kind: u32,
    offset: u64,
    address: u64,
    memory_size: u64,
}

impl Segment {
    fn read(file: &File, little: bool, start: u64) -> Result<Self, Box<dyn Error>> {
        let field = |offset: u64| start.checked_add(offset).ok_or("a field is past the end");
        Ok(Self {
            kind: u32::from_le_bytes(read_field(file, little, field(0)?)?),
            offset: u64::from_le_bytes(read_field(file, little, field(8)?)?),
            address: u64::from_le_bytes(read_field(file, little, field(16)?)?),
            memory_size: u64::from_le_bytes(read_field(file, little, field(40)?)?),
        })
    }
}

/// Reads the bytes of a header field in little endian order.
fn read_field<const N: usize>(
    file: &File,
    little: bool,
    offset: u64,
) -> Result<[u8; N], Box<dyn Error>> {
    let mut bytes = read_array(file, offset)?;
    if !little {
        bytes.reverse();
    }
    Ok(bytes)
}

fn read_array<const N: usize>(file: &File, offset: u64) -> Result<[u8; N], Box<dyn Error>> {
    let mut bytes = [0; N];
    file.read_exact_at(&mut bytes, offset)?;
    Ok(bytes)
}
