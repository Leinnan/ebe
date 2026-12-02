//! Static archives of a program's own object files, for the linker.
//!
//! Apple's linker spends most of a large program's link mapping the object files one by
//! one: 800 loose objects took 85 ms where the same objects in archives took 40 ms. So the
//! engine hands the linker archives, which it loads whole (`-force_load`, or
//! `--whole-archive`): every member is linked, exactly as the loose files were. Nothing
//! looks a symbol up in them, so they have no symbol table.
//!
//! The format is the BSD one on macOS, with each member's code at an 8-byte boundary (the
//! name is stored in front of the code and padded), and the System V one elsewhere.

use std::io::Write;
use std::path::Path;

/// Write an archive of `members` (their contents, in order) to `path`, streaming through a
/// buffered writer without allocating a contiguous copy of all objects.
pub fn write(path: &Path, members: &[impl AsRef<[u8]>]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut out = std::io::BufWriter::with_capacity(256 * 1024, file);
    out.write_all(b"!<arch>\n")?;
    let mut pos: usize = 8;
    let zeros = [0u8; 16];
    for (index, code) in members.iter().enumerate() {
        let code = code.as_ref();
        let name = format!("{index}.o");
        if cfg!(target_os = "macos") {
            // `#1/<n>`: the name is the first `n` bytes of the member
            let mut n = name.len() + 1;
            while !(pos + 60 + n).is_multiple_of(8) {
                n += 1;
            }
            write_header(&mut out, &format!("#1/{n}"), n + code.len())?;
            out.write_all(name.as_bytes())?;
            let pad = n - name.len();
            if pad <= zeros.len() {
                out.write_all(&zeros[..pad])?;
            } else {
                out.write_all(&vec![0u8; pad])?;
            }
            pos += 60 + n;
        } else {
            write_header(&mut out, &format!("{name}/"), code.len())?;
            pos += 60;
        }
        out.write_all(code)?;
        pos += code.len();
        if !pos.is_multiple_of(2) {
            out.write_all(b"\n")?;
            pos += 1;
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
    if cfg!(target_os = "macos") {
        for archive in archives {
            args.extend(["-Xlinker".to_string(), "-force_load".to_string(), "-Xlinker".to_string()]);
            args.push(archive.as_ref().to_string_lossy().into_owned());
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
        assert!(bytes.starts_with(b"!<arch>\n"));
        // the members can be listed by the system's `ar`
        let out = std::process::Command::new("ar").arg("t").arg(&path).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().collect::<Vec<_>>(), ["0.o", "1.o"]);
        let out = std::process::Command::new("ar").arg("p").arg(&path).arg("1.o").output().unwrap();
        assert_eq!(out.stdout, b"defgh");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
