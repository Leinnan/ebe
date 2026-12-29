//! Static archives of a program's own object files, for the linker.
//!
//! Apple's linker spends most of a large program's link mapping the object files one by
//! one: 800 loose objects took 85 ms where the same objects in archives took 40 ms. So the
//! engine hands the linker archives, which it loads whole (`-force_load`, or
//! `--whole-archive`): every member is linked, exactly as the loose files were. Nothing
//! looks a symbol up in them, so they have no symbol table.
//!
//! The format is Darwin's BSD variant for macOS and iOS, with the names and objects padded
//! so each starts or ends on the required 8-byte boundary, and System V elsewhere. On Windows
//! programs are linked from archives only with lld-link, which reads System V archives of
//! COFF objects whole (`/WHOLEARCHIVE`) without a symbol table.

use std::io::Write;
use std::path::Path;

/// Write an archive of `members` (their contents, in order) to `path`, streaming through a
/// buffered writer without allocating a contiguous copy of all objects.
pub fn write(path: &Path, members: &[impl AsRef<[u8]>]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut out = std::io::BufWriter::with_capacity(256 * 1024, file);
    out.write_all(b"!<arch>\n")?;
    let mut pos: usize = 8;
    let zeros = [0u8; 8];
    let newlines = [b'\n'; 8];
    let darwin = ebe_sema::target::current().is_apple();
    for (index, code) in members.iter().enumerate() {
        let code = code.as_ref();
        let name = format!("{index}.o");
        if darwin {
            // `#1/<n>`: the name is the first `n` bytes of the member
            let name_end = pos + 60 + name.len() + 1;
            let n = name_end.next_multiple_of(8) - (pos + 60);
            let padded_code_size = code.len().next_multiple_of(8);
            write_header(&mut out, &format!("#1/{n}"), n + padded_code_size)?;
            out.write_all(name.as_bytes())?;
            out.write_all(&zeros[..n - name.len()])?;
            out.write_all(code)?;
            // Darwin counts the padding at the end of the object in the member size.
            out.write_all(&newlines[..padded_code_size - code.len()])?;
            pos += 60 + n + padded_code_size;
        } else {
            write_header(&mut out, &format!("{name}/"), code.len())?;
            out.write_all(code)?;
            if !code.len().is_multiple_of(2) {
                out.write_all(b"\n")?;
            }
        }
    }
    out.flush()
}

fn write_header(out: &mut impl Write, name: &str, size: usize) -> std::io::Result<()> {
    let text = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{size:<10}`\n", 0, 0, 0, 644);
    debug_assert_eq!(text.len(), 60);
    out.write_all(text.as_bytes())
}

/// Arguments for the C compiler driver that link every member of each archive.
pub fn whole_archive_args(archives: &[impl AsRef<Path>]) -> Vec<String> {
    let mut args = Vec::new();
    if archives.is_empty() {
        return args;
    }
    let target = ebe_sema::target::current();
    if target.is_apple() {
        for archive in archives {
            args.extend([
                "-Xlinker".to_string(),
                "-force_load".to_string(),
                "-Xlinker".to_string(),
            ]);
            args.push(archive.as_ref().to_string_lossy().into_owned());
        }
    } else if target.is_windows() {
        // lld-link's (and Microsoft's) spelling, through clang
        for archive in archives {
            args.push(format!("-Wl,/WHOLEARCHIVE:{}", archive.as_ref().to_string_lossy()));
        }
    } else {
        args.push("-Wl,--whole-archive".to_string());
        args.extend(archives.iter().map(|a| a.as_ref().to_string_lossy().into_owned()));
        args.push("-Wl,--no-whole-archive".to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    #[test]
    fn members_are_laid_out_as_ar_reads_them() {
        let dir = std::env::temp_dir().join(format!("ebe-archive-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.a");
        super::write(&path, &[b"abc".to_vec(), b"defgh".to_vec()]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let archive = object::read::archive::ArchiveFile::parse(bytes.as_slice()).unwrap();
        let mut members = archive.members();
        for (name, expected) in [(b"0.o", b"abc".as_slice()), (b"1.o", b"defgh".as_slice())] {
            let member = members.next().unwrap().unwrap();
            assert_eq!(member.name(), name);
            let data = member.data(bytes.as_slice()).unwrap();
            if ebe_sema::target::current().is_apple() {
                assert!(member.file_range().0.is_multiple_of(8));
                assert_eq!(data.len(), expected.len().next_multiple_of(8));
                assert!(data[expected.len()..].iter().all(|byte| *byte == b'\n'));
            } else {
                assert_eq!(data.len(), expected.len());
            }
            assert_eq!(&data[..expected.len()], expected);
        }
        assert!(members.next().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
