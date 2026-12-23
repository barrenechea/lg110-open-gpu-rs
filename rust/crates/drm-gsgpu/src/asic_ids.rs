use std::ffi::{CStr, CString, c_int, c_long};
use std::fs::File;
use std::io::Read as _;
use std::ptr;

use crate::drm::{debug_message, message, strerror};

const TABLE: &str = match option_env!("GSGPU_ASIC_ID_TABLE") {
    Some(path) => path,
    None => "/usr/share/libdrm/gsgpu.ids",
};

#[derive(Debug, PartialEq, Eq)]
enum Line {
    Name(CString),
    OtherDevice,
    Invalid,
}

/// Finds the product name of a device in the asic id table.
pub(crate) fn marketing_name(asic_id: u32, pci_rev_id: u32) -> Option<CString> {
    let mut table = Vec::new();
    match File::open(TABLE) {
        // The C keeps the lines before a read error (gsgpu_asic_id.c, `gsgpu_parse_asic_ids`).
        Ok(mut file) => drop(file.read_to_end(&mut table)),
        Err(err) => {
            let code = err.raw_os_error().unwrap_or(0);
            message([TABLE.as_bytes(), b": ", &strerror(code), b"\n"].concat());
            return None;
        }
    }
    let mut lines = table.split_inclusive(|byte| *byte == b'\n').map(c_line);
    let mut line_number = 1_usize;
    for line in lines.by_ref() {
        if !is_comment(line) {
            debug_message([TABLE.as_bytes(), b" version: ", line, b"\n"].concat());
            break;
        }
        line_number += 1;
    }
    for line in lines {
        match parse_line(line, asic_id, pci_rev_id) {
            Line::Name(name) => return Some(name),
            Line::OtherDevice => line_number += 1,
            Line::Invalid => {
                let place = format!("Invalid format: {TABLE}: line {line_number}: ");
                message([place.as_bytes(), line, b"\n"].concat());
                return None;
            }
        }
    }
    None
}

/// Cuts a line where its C string ends.
fn c_line(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.split(|byte| *byte == 0).next().unwrap_or(line)
}

fn is_comment(line: &[u8]) -> bool {
    line.is_empty() || line.starts_with(b"#")
}

fn parse_line(line: &[u8], asic_id: u32, pci_rev_id: u32) -> Line {
    if is_comment(line) {
        return Line::OtherDevice;
    }
    let mut fields = line
        .split(|byte| *byte == b',')
        .filter(|field| !field.is_empty());
    for expected in [asic_id, pci_rev_id] {
        match fields.next().and_then(parse_hex) {
            None => return Line::Invalid,
            Some(id) if id != expected => return Line::OtherDevice,
            Some(_) => {}
        }
    }
    fields
        .next()
        .map(|name| {
            let blanks = name.iter().take_while(|byte| matches!(byte, b' ' | b'\t'));
            name.split_at(blanks.count()).1
        })
        .filter(|name| !name.is_empty())
        .and_then(|name| CString::new(name).ok())
        .map_or(Line::Invalid, Line::Name)
}

/// Parses a whole field with the C `strtol` rules and keeps the low 32 bits.
fn parse_hex(field: &[u8]) -> Option<u32> {
    let field = CString::new(field).ok()?;
    let mut end = ptr::null_mut();
    // SAFETY: `field` is a NUL terminated string and `end` takes a pointer into it.
    let value: c_long = unsafe { libc::strtol(field.as_ptr(), &raw mut end, HEXADECIMAL) };
    // SAFETY: strtol points `end` into `field`, at its terminator at the latest.
    let rest = unsafe { CStr::from_ptr(end) };
    // INFALLIBLE: the mask leaves 32 bits.
    rest.is_empty()
        .then(|| u32::try_from(value & 0xffff_ffff).unwrap_or(u32::MAX))
}

const HEXADECIMAL: c_int = 16;

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Line {
        parse_line(line.as_bytes(), 0x7a25, 0x1)
    }

    #[test]
    fn parse_line_reads_ids_as_strtol_does() {
        let name = || Line::Name(CString::from(c"LG110"));

        assert_eq!(parse("7A25,\t1,\tLG110"), name());
        assert_eq!(parse(",, 0x7a25,,+1,LG110,more"), name());
        assert_eq!(parse("100007a25,1,LG110"), name());
        assert_eq!(parse("7A26,\t1,\tLG110"), Line::OtherDevice);
        assert_eq!(parse("7A25,\t2,\tLG110"), Line::OtherDevice);
        assert_eq!(parse("7A25 ,1,LG110"), Line::Invalid);
        assert_eq!(parse("7A25,1, \t"), Line::Invalid);
        assert_eq!(parse("7A25,1"), Line::Invalid);
        assert_eq!(parse(","), Line::Invalid);
    }

    #[test]
    fn c_line_ends_at_a_newline_or_nul() {
        assert_eq!(c_line(b"a\n"), b"a");
        assert_eq!(c_line(b"a\0b\n"), b"a");
        assert_eq!(c_line(b"\n"), b"");
    }
}
