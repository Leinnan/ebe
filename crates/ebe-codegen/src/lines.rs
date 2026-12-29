//! The line table that a development build carries, from which the runtime names the file and
//! line of each frame of a panic, a heap report or a leak report. `core/backtrace.ebe` reads it
//! and describes the format.
//!
//! Each object file adds a record per function to a section that the linker concatenates. On
//! Windows nothing at run time knows the names of a program's functions, so a record there also
//! holds the symbol, and every function has one, in release builds too. The file names are the compiler's logical ones (`src/main.ebe`, `core/vec.ebe`), as in panic
//! locations, so an object is the same wherever its project is.

use object::write::{Object, Relocation, StandardSegment, SymbolId};
use object::{BinaryFormat, RelocationEncoding, RelocationFlags, RelocationKind, SectionKind};

/// What the table says about one function.
pub(crate) struct Function<'a> {
    pub symbol: SymbolId,
    /// The symbol's name.
    pub name: &'a str,
    pub file: &'a str,
    /// The line it starts on.
    pub line: u32,
    /// How many bytes of code it is.
    pub size: u64,
    /// Where each line's instructions start: (offset into the function, line), by offset.
    pub rows: &'a [(u32, u32)],
}

fn uleb(out: &mut Vec<u8>, mut value: u32) {
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The start of a payload that names the function, as the records of a PE program have it.
pub(crate) fn name_prefix(name: &str) -> Vec<u8> {
    let mut payload = Vec::new();
    uleb(&mut payload, name.len() as u32);
    payload.extend_from_slice(name.as_bytes());
    payload
}

/// Add the record of a function to `out`, with zeros where its address goes, and with `name`
/// where the runtime cannot learn it otherwise. `false` when the function has nothing to
/// record.
fn record(
    out: &mut Vec<u8>,
    name: Option<&str>,
    file: &str,
    line: u32,
    size: u64,
    rows: &[(u32, u32)],
) -> bool {
    let Ok(size) = u32::try_from(size) else { return false };
    let lines = line != 0 && !file.is_empty();
    if (!lines && name.is_none()) || size == 0 {
        return false;
    }
    // a name alone, for a function that no file holds
    let (file, rows) = if lines { (file, rows) } else { ("", &[][..]) };
    let mut payload = name.map(name_prefix).unwrap_or_default();
    uleb(&mut payload, file.len() as u32);
    payload.extend_from_slice(file.as_bytes());
    let (mut at, mut last) = (0u32, 0u32);
    // the code before the first instruction with a line of its own belongs to the first line
    let rows = std::iter::once((0, line)).chain(rows.iter().copied());
    for (offset, line) in rows {
        if line == 0 || line == last || offset < at || offset >= size {
            continue;
        }
        uleb(&mut payload, offset - at);
        let step = line as i32 - last as i32;
        uleb(&mut payload, ((step << 1) ^ (step >> 31)) as u32);
        (at, last) = (offset, line);
    }
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    out.resize(out.len().next_multiple_of(8), 0);
    true
}

/// Add the line table of `functions` to `object`. WebAssembly programs have none.
pub(crate) fn emit(object: &mut Object, functions: &[Function]) -> Result<(), String> {
    let format = object.format();
    let (segment, name): (&[u8], &[u8]) = match format {
        BinaryFormat::MachO => (b"__DATA", b"__ebe_lines"),
        BinaryFormat::Elf => (b"", b"ebe_lines"),
        // a PE section name has at most 8 bytes
        BinaryFormat::Coff => (b"", b"ebelines"),
        _ => return Ok(()),
    };
    let mut data = Vec::new();
    let mut addresses = Vec::new();
    for function in functions {
        let at = data.len();
        let name = (format == BinaryFormat::Coff).then_some(function.name);
        if record(&mut data, name, function.file, function.line, function.size, function.rows) {
            addresses.push((at as u64, function.symbol));
        }
    }
    if data.is_empty() {
        return Ok(());
    }
    // writable: the loader adds where the program was loaded to each address. The loader of
    // a PE program does that in read-only sections too, which the leak check then need not
    // leave out of the program's writable data.
    let kind =
        if format == BinaryFormat::Coff { SectionKind::ReadOnlyData } else { SectionKind::Data };
    let segment = if format == BinaryFormat::Elf {
        object.segment_name(StandardSegment::Data).to_vec()
    } else {
        segment.to_vec()
    };
    let section = object.add_section(segment, name.to_vec(), kind);
    object.set_section_data(section, data, 8);
    for (offset, symbol) in addresses {
        // ELF: against the function's section, so that a shared library binds its own code
        let (symbol, addend) = match object.symbol_section_and_offset(symbol) {
            Some((section_symbol, offset)) if format == BinaryFormat::Elf => {
                (section_symbol, offset as i64)
            }
            _ => (symbol, 0),
        };
        let flags = RelocationFlags::Generic {
            kind: RelocationKind::Absolute,
            encoding: RelocationEncoding::Generic,
            size: 64,
        };
        object
            .add_relocation(section, Relocation { offset, symbol, addend, flags })
            .map_err(|e| format!("cannot write the line table: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes that the decoder's tests in `core/backtrace_test.ebe` read.
    #[test]
    fn a_record_is_encoded_as_the_runtime_reads_it() {
        let mut out = Vec::new();
        assert!(record(
            &mut out,
            None,
            "src/a.ebe",
            3,
            400,
            &[(4, 4), (8, 4), (200, 2), (300, 1000)]
        ));
        let expected: &[u8] = &[
            0, 0, 0, 0, 0, 0, 0, 0, // the address, which a relocation fills in
            144, 1, 0, 0, // bytes of code
            20, 0, 0, 0, // bytes of payload
            9, b's', b'r', b'c', b'/', b'a', b'.', b'e', b'b', b'e', //
            0, 6, // line 3 from the start
            4, 2, // line 4 from byte 4
            196, 1, 3, // line 2 from byte 200
            100, 204, 15, // line 1000 from byte 300
            0, 0, 0, 0,
        ];
        assert_eq!(out, expected);
    }

    #[test]
    fn rows_outside_the_code_or_without_a_line_are_left_out() {
        let mut all = Vec::new();
        assert!(record(&mut all, None, "src/a.ebe", 3, 8, &[]));
        let mut some = Vec::new();
        assert!(record(&mut some, None, "src/a.ebe", 3, 8, &[(2, 0), (8, 9), (1000, 12)]));
        assert_eq!(all, some);
        let mut none = Vec::new();
        assert!(!record(&mut none, None, "src/a.ebe", 3, 0, &[]));
        assert!(!record(&mut none, None, "src/a.ebe", 0, 8, &[]));
        assert!(!record(&mut none, None, "", 3, 8, &[]));
        assert!(!record(&mut none, None, "src/a.ebe", 3, u64::from(u32::MAX) + 1, &[]));
        assert!(none.is_empty());
    }

    #[test]
    fn a_record_with_a_name_needs_no_line() {
        let mut out = Vec::new();
        assert!(record(&mut out, Some("_E0_0_f"), "", 0, 8, &[(2, 9)]));
        assert_eq!(
            &out[16..],
            [7, b'_', b'E', b'0', b'_', b'0', b'_', b'f', 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }
}
