//! The LG110 log sink.
//!
//! This crate is the sanctioned stdout and stderr emission the winsys and compiler
//! diagnostics write through, and the driver diagnostics will write through it at
//! the P7 driver port (`RUST_PORT.md` 6.5). The workspace denies
//! `clippy::print_stdout`, and `lg1xx-winsys` and `lg1xx-compiler-nir` also deny
//! `clippy::print_stderr`, so the C `printf` and `fprintf` diagnostics port
//! through the functions here instead of the print macros. The C reference
//! writes the winsys failure diagnostics with `fprintf(stderr, ...)` and the
//! success and info lines with `printf(...)`, and the per-draw stdout lines are
//! greppable features, so the two emission targets are stderr and stdout.
//!
//! The rule parameters and the knob table stay in `lg1xx-knobs`, and this crate only
//! emits. Unit 16f lands the log sink and moves the winsys diagnostics onto it.

use std::fmt;
use std::io::{self, Write};

/// The emission core: write one formatted line to a writer with a single write,
/// the function the [`stderr`] and [`stdout`] paths share. std stderr has no
/// buffer, so `write_fmt` would write each piece of the format on its own
/// (<https://github.com/rust-lang/rust/issues/64413>) and other output could land
/// inside the line.
///
/// # Errors
///
/// Returns the writer error.
pub(crate) fn emit(w: &mut impl Write, args: fmt::Arguments<'_>) -> io::Result<()> {
    w.write_all(args.to_string().as_bytes())
}

/// Emit one line to stderr, the C `fprintf(stderr, ...)` path. The C return
/// value is discarded, matching the C callers.
pub fn stderr(args: fmt::Arguments<'_>) {
    drop(emit(&mut io::stderr(), args));
}

/// Emit one line to stdout, the C `printf(...)` path. The C return value is
/// discarded, matching the C callers.
pub fn stdout(args: fmt::Arguments<'_>) {
    drop(emit(&mut io::stdout(), args));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The emission core writes the formatted line to the writer byte for byte.
    /// Negative control: a divergent write fails the `assert_eq`, proven by
    /// making the emit core skip the write so the buffer stays empty.
    #[test]
    fn emit_writes_the_formatted_line_to_the_writer() {
        let mut buf = Vec::new();
        assert!(
            emit(
                &mut buf,
                format_args!("lg1xx: {} failed: {}\n", "VM", "ENOENT")
            )
            .is_ok(),
            "the write to a Vec succeeds"
        );
        assert_eq!(
            String::from_utf8(buf).ok().as_deref(),
            Some("lg1xx: VM failed: ENOENT\n")
        );
    }

    struct WriteCounter(usize);

    impl Write for WriteCounter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0 += 1;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn emit_writes_a_line_of_several_pieces_once() {
        let mut writer = WriteCounter(0);
        let name = String::from("VM");
        assert!(emit(&mut writer, format_args!("lg1xx: {name} failed: {}\n", 2)).is_ok());
        assert_eq!(writer.0, 1);
    }
}
