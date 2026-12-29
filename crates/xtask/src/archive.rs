//! Archives that are the same for the same files: entries in order, one time for all of
//! them, no owner. `.tar.gz` for macOS and Linux, `.zip` for Windows.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::util::Result;

/// The files and directories under `dir`, relative to it, sorted.
fn entries(dir: &Path) -> Result<Vec<(PathBuf, bool)>> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, bool)>) -> Result<()> {
        let mut children: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|e| e.ok())
            .collect();
        children.sort_by_key(|e| e.file_name());
        for child in children {
            let path = child.path();
            let relative = path.strip_prefix(base).unwrap().to_path_buf();
            let is_dir = child.file_type().map_err(|e| e.to_string())?.is_dir();
            out.push((relative, is_dir));
            if is_dir {
                walk(base, &path, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

fn unix_name(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.parent().is_some_and(|p| p.ends_with("bin"))
}

/// Pack `dir` as `<top>/...` into a gzipped tar file.
pub fn write_tar_gz(dir: &Path, top: &str, out: &Path, mtime: u64) -> Result<()> {
    let file =
        std::fs::File::create(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let gz = flate2::GzBuilder::new().mtime(0).write(file, flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    tar.mode(tar::HeaderMode::Deterministic);
    let header = |size: u64, mode: u32, kind: tar::EntryType| {
        let mut h = tar::Header::new_gnu();
        h.set_size(size);
        h.set_mode(mode);
        h.set_mtime(mtime);
        h.set_uid(0);
        h.set_gid(0);
        h.set_entry_type(kind);
        h
    };
    let mut top_header = header(0, 0o755, tar::EntryType::Directory);
    tar.append_data(&mut top_header, format!("{top}/"), std::io::empty())
        .map_err(|e| e.to_string())?;
    for (relative, is_dir) in entries(dir)? {
        let name = format!("{top}/{}", unix_name(&relative));
        let path = dir.join(&relative);
        if is_dir {
            let mut h = header(0, 0o755, tar::EntryType::Directory);
            tar.append_data(&mut h, format!("{name}/"), std::io::empty())
                .map_err(|e| e.to_string())?;
        } else {
            let file =
                std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let size = file.metadata().map_err(|e| e.to_string())?.len();
            let mode = if is_executable(&path) { 0o755 } else { 0o644 };
            let mut h = header(size, mode, tar::EntryType::Regular);
            tar.append_data(&mut h, &name, file).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    let gz = tar.into_inner().map_err(|e| e.to_string())?;
    gz.finish().map_err(|e| e.to_string())?.flush().map_err(|e| e.to_string())
}

/// Pack `dir` as `<top>/...` into a zip file.
pub fn write_zip(dir: &Path, top: &str, out: &Path) -> Result<()> {
    use zip::write::SimpleFileOptions;
    let file =
        std::fs::File::create(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    // the oldest time zip knows, the same for every file
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9))
        .last_modified_time(zip::DateTime::default());
    zip.add_directory(format!("{top}/"), options.unix_permissions(0o755))
        .map_err(|e| e.to_string())?;
    for (relative, is_dir) in entries(dir)? {
        let name = format!("{top}/{}", unix_name(&relative));
        if is_dir {
            zip.add_directory(format!("{name}/"), options.unix_permissions(0o755))
                .map_err(|e| e.to_string())?;
        } else {
            let path = dir.join(&relative);
            let mode = if is_executable(&path) { 0o755 } else { 0o644 };
            zip.start_file(&name, options.unix_permissions(mode)).map_err(|e| e.to_string())?;
            let mut file =
                std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            std::io::copy(&mut file, &mut zip).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Unpack a gzipped tar file into `into`.
pub fn extract_tar_gz(archive: &Path, into: &Path) -> Result<()> {
    let file = std::fs::File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    tar.set_preserve_permissions(true);
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    tar.unpack(into).map_err(|e| format!("cannot unpack {}: {e}", archive.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_files_make_the_same_archive() {
        let base = std::env::temp_dir().join(format!("xtask-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("tree");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin/tool"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("README.md"), "hi\n").unwrap();
        let (a, b) = (base.join("a.tar.gz"), base.join("b.tar.gz"));
        write_tar_gz(&dir, "top", &a, 1_700_000_000).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_tar_gz(&dir, "top", &b, 1_700_000_000).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        let out = base.join("out");
        extract_tar_gz(&a, &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("top/README.md")).unwrap(), "hi\n");
        let (c, d) = (base.join("c.zip"), base.join("d.zip"));
        write_zip(&dir, "top", &c).unwrap();
        write_zip(&dir, "top", &d).unwrap();
        assert_eq!(std::fs::read(&c).unwrap(), std::fs::read(&d).unwrap());
        let _ = std::fs::remove_dir_all(&base);
    }
}
