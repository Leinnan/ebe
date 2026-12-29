//! What a built `ebe` asks of the machine it runs on: the shared libraries it loads, the
//! oldest system it starts on, and no path of the machine it was built on. A release must
//! run on a machine with nothing but the system (and, on Windows, the Visual C++ runtime
//! that the C toolchain Ebe needs brings along).

use std::path::Path;

use object::Object;
use object::read::elf::{Dyn, FileHeader, SectionHeader};

use crate::util::Result;

/// The oldest glibc a Linux release may need: Ubuntu 22.04's.
const GLIBC_CEILING: (u32, u32) = (2, 35);
/// The oldest macOS a release starts on.
const MACOS_FLOOR: (u32, u32) = (11, 0);

pub struct Report {
    pub libraries: Vec<String>,
    pub glibc: Option<(u32, u32)>,
    pub macos_minimum: Option<(u32, u32)>,
}

/// Read what the executable needs.
pub fn report(path: &Path) -> Result<Report> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = object::File::parse(&*data).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut libraries = Vec::new();
    let mut macos_minimum = None;
    match &file {
        object::File::Elf64(elf) => {
            libraries = elf_needed(elf.elf_header(), elf.data())?;
        }
        object::File::MachO64(macho) => {
            let mut commands = macho.macho_load_commands().map_err(|e| e.to_string())?;
            while let Some(command) = commands.next().map_err(|e| e.to_string())? {
                if let Ok(Some(dylib)) = command.dylib() {
                    let name = command
                        .string(macho.endian(), dylib.dylib.name)
                        .map_err(|e| e.to_string())?;
                    libraries.push(String::from_utf8_lossy(name).into_owned());
                }
                if let Ok(Some((build, _))) = command.build_version(macho.endian()) {
                    let minos = build.minos.get(macho.endian()).0;
                    macos_minimum = Some((minos >> 16, (minos >> 8) & 0xff));
                }
            }
        }
        _ => {
            for import in file.imports().map_err(|e| e.to_string())? {
                let import = import.map_err(|e| e.to_string())?;
                let library = String::from_utf8_lossy(import.library()).into_owned();
                if !libraries.contains(&library) {
                    libraries.push(library);
                }
            }
        }
    }
    libraries.sort();
    libraries.dedup();
    Ok(Report { libraries, glibc: glibc_needed(&data), macos_minimum })
}

fn elf_needed(
    header: &object::elf::FileHeader64<object::Endianness>,
    data: &[u8],
) -> Result<Vec<String>> {
    let endian = header.endian().map_err(|e| e.to_string())?;
    let sections = header.sections(endian, data).map_err(|e| e.to_string())?;
    let mut needed = Vec::new();
    for section in sections.iter() {
        let Some((entries, link)) = section.dynamic(endian, data).map_err(|e| e.to_string())?
        else {
            continue;
        };
        let strings = sections.strings(endian, data, link).map_err(|e| e.to_string())?;
        for entry in entries {
            if entry.tag(endian) == object::elf::DT_NEEDED {
                let name = entry.string(endian, strings).map_err(|e| e.to_string())?;
                needed.push(String::from_utf8_lossy(name).into_owned());
            }
        }
    }
    Ok(needed)
}

/// The newest `GLIBC_x.y` symbol version the file names.
fn glibc_needed(data: &[u8]) -> Option<(u32, u32)> {
    let mut newest = None;
    let needle = b"GLIBC_2.";
    let mut at = 0;
    while let Some(found) = data[at..].windows(needle.len()).position(|w| w == needle) {
        let start = at + found + needle.len();
        let digits: String =
            data[start..].iter().take_while(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
        if let Ok(minor) = digits.parse::<u32>() {
            newest = newest.max(Some((2, minor)));
        }
        at = start;
    }
    newest
}

/// Whether a library the executable loads is one every machine of its system has.
fn allowed(library: &str, target: &str) -> bool {
    let lower = library.to_ascii_lowercase();
    if target.contains("apple") {
        return library.starts_with("/usr/lib/") || library.starts_with("/System/Library/");
    }
    if target.contains("linux") {
        let base = lower.split(".so").next().unwrap_or(&lower);
        return matches!(
            base,
            "libc" | "libm" | "libdl" | "libpthread" | "librt" | "libgcc_s" | "libutil"
        ) || base.starts_with("ld-linux");
    }
    // Windows: anything but the libraries LLVM may be built against
    !["llvm", "lto", "zlib", "zstd", "libxml2", "libffi", "libz"]
        .iter()
        .any(|bad| lower.starts_with(bad))
}

/// Check what the executable needs against what a release may need.
/// `any_glibc` lifts the glibc ceiling, for an archive to try on the machine that built it.
pub fn check(path: &Path, target: &str, any_glibc: bool) -> Result<Report> {
    let report = report(path)?;
    let bad: Vec<&String> = report.libraries.iter().filter(|l| !allowed(l, target)).collect();
    if !bad.is_empty() {
        return Err(format!(
            "{} loads libraries a machine without the build's toolchain lacks: {}",
            path.display(),
            bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if target.contains("linux")
        && !any_glibc
        && let Some(glibc) = report.glibc
        && glibc > GLIBC_CEILING
    {
        return Err(format!(
            "{} needs glibc {}.{}, newer than {}.{} (Ubuntu 22.04): build it on an older system (or pass --any-glibc for an archive to try here)",
            path.display(),
            glibc.0,
            glibc.1,
            GLIBC_CEILING.0,
            GLIBC_CEILING.1
        ));
    }
    if target.contains("apple")
        && let Some(minimum) = report.macos_minimum
        && minimum > MACOS_FLOOR
    {
        return Err(format!(
            "{} needs macOS {}.{}, newer than {}.{}: set MACOSX_DEPLOYMENT_TARGET",
            path.display(),
            minimum.0,
            minimum.1,
            MACOS_FLOOR.0,
            MACOS_FLOOR.1
        ));
    }
    Ok(report)
}

/// Whether the executable carries the path of the repository it was built from.
pub fn mentions(path: &Path, text: &str) -> Result<bool> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let needle = text.as_bytes();
    Ok(!needle.is_empty() && data.windows(needle.len()).any(|w| w == needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_libraries_are_allowed_and_toolchain_ones_are_not() {
        assert!(allowed("/usr/lib/libSystem.B.dylib", "aarch64-apple-darwin"));
        assert!(allowed(
            "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
            "aarch64-apple-darwin"
        ));
        assert!(!allowed("/opt/homebrew/opt/llvm@22/lib/libLLVM.dylib", "aarch64-apple-darwin"));
        assert!(!allowed("@rpath/libLLVM.dylib", "aarch64-apple-darwin"));
        assert!(allowed("libc.so.6", "x86_64-unknown-linux-gnu"));
        assert!(allowed("ld-linux-aarch64.so.1", "aarch64-unknown-linux-gnu"));
        assert!(!allowed("libstdc++.so.6", "x86_64-unknown-linux-gnu"));
        assert!(!allowed("libz.so.1", "x86_64-unknown-linux-gnu"));
        assert!(allowed("KERNEL32.dll", "x86_64-pc-windows-msvc"));
        assert!(allowed("MSVCP140.dll", "x86_64-pc-windows-msvc"));
        assert!(!allowed("LLVM-C.dll", "x86_64-pc-windows-msvc"));
        assert!(!allowed("zlib1.dll", "x86_64-pc-windows-msvc"));
    }

    #[test]
    fn the_newest_glibc_version_is_found() {
        assert_eq!(glibc_needed(b"..GLIBC_2.17\0GLIBC_2.34\0GLIBC_2.2.5\0"), Some((2, 34)));
        assert_eq!(glibc_needed(b"nothing"), None);
    }

    #[test]
    fn this_test_binary_can_be_read() {
        let exe = std::env::current_exe().unwrap();
        let report = report(&exe).unwrap();
        if cfg!(target_os = "macos") {
            assert!(
                report.libraries.iter().any(|l| l.contains("libSystem")),
                "{:?}",
                report.libraries
            );
        }
        if cfg!(target_os = "linux") {
            assert!(
                report.libraries.iter().any(|l| l.starts_with("libc.so")),
                "{:?}",
                report.libraries
            );
        }
    }
}
