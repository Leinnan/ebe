//! Library bundling for `ebe bundle`:
//!
//! - macOS and iOS: `<name>.xcframework` with one slice for each Apple target bundled into the
//!   same directory, and for a library with a C header `Headers/<module>/` with the header and
//!   `module.modulemap`.
//! - Android: `jniLibs/arm64-v8a/<lib>`.
//! - Windows: `<name>/` containing the `.dll` (and `.lib` if built) and optional header.
//! - Linux: `lib/<lib>` and optional `include/<header>`.

use std::path::{Path, PathBuf};

use crate::bundle::{Bundled, copy_file, fresh, write};
use crate::metadata::MetadataTarget;
use crate::plist::Plist;

fn basename(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("invalid library path `{}`", path.display()))
}

/// Bundle the libraries built by `[lib]` into `into`.
pub fn bundle_libraries(
    lib_name: &str,
    header: Option<&Path>,
    libraries: &[PathBuf],
    target: MetadataTarget,
    simulator: bool,
    arch: &str,
    into: &Path,
) -> Result<Bundled, String> {
    if libraries.is_empty() {
        return Err("no libraries were built to bundle".to_string());
    }
    std::fs::create_dir_all(into).map_err(|e| format!("cannot make {}: {e}", into.display()))?;
    let mut out = Bundled::default();
    match target {
        MetadataTarget::Ios | MetadataTarget::MacOs => {
            let made = xcframework(
                lib_name,
                header,
                libraries,
                target,
                simulator,
                arch,
                into,
                &mut out.notes,
            )?;
            out.made.push((lib_name.to_string(), made));
        }
        MetadataTarget::Android => {
            let jni_dir = into.join("jniLibs").join("arm64-v8a");
            fresh(&jni_dir)?;
            let shared: Vec<&PathBuf> =
                libraries.iter().filter(|p| p.extension().is_some_and(|e| e == "so")).collect();
            let chosen: Vec<&PathBuf> =
                if shared.is_empty() { libraries.iter().collect() } else { shared };
            for lib in chosen {
                let name = basename(lib)?;
                let dest = jni_dir.join(name);
                copy_file(lib, &dest)?;
                out.made.push((name.to_string(), dest));
            }
            if let Some(header) = header {
                let include = into.join("include");
                std::fs::create_dir_all(&include)
                    .map_err(|e| format!("cannot make {}: {e}", include.display()))?;
                copy_file(header, &include.join(basename(header)?))?;
            }
        }
        MetadataTarget::Windows => {
            let dir = into.join(lib_name);
            fresh(&dir)?;
            for lib in libraries {
                let dest = dir.join(basename(lib)?);
                copy_file(lib, &dest)?;
            }
            if let Some(header) = header {
                copy_file(header, &dir.join(basename(header)?))?;
            }
            out.made.push((lib_name.to_string(), dir));
        }
        MetadataTarget::Linux => {
            let lib_dir = into.join("lib");
            fresh(&lib_dir)?;
            for lib in libraries {
                let name = basename(lib)?;
                let dest = lib_dir.join(name);
                copy_file(lib, &dest)?;
                out.made.push((name.to_string(), dest));
            }
            if let Some(header) = header {
                let include = into.join("include");
                std::fs::create_dir_all(&include)
                    .map_err(|e| format!("cannot make {}: {e}", include.display()))?;
                copy_file(header, &include.join(basename(header)?))?;
            }
        }
        MetadataTarget::Emscripten => {
            return Err("library bundling is not supported for `wasm32-emscripten`".to_string());
        }
    }
    Ok(out)
}

/// The slices an xcframework may hold: the directory, the platform, its variant and the
/// architecture.
const SLICES: [(&str, &str, Option<&str>, &str); 4] = [
    ("ios-arm64", "ios", None, "arm64"),
    ("ios-arm64-simulator", "ios", Some("simulator"), "arm64"),
    ("macos-arm64", "macos", None, "arm64"),
    ("macos-x86_64", "macos", None, "x86_64"),
];

/// Writes the slice of this target into `<into>/<lib_name>.xcframework`. Slices that earlier
/// runs wrote for other targets stay.
#[allow(clippy::too_many_arguments)]
fn xcframework(
    lib_name: &str,
    header: Option<&Path>,
    libraries: &[PathBuf],
    target: MetadataTarget,
    simulator: bool,
    arch: &str,
    into: &Path,
    notes: &mut Vec<String>,
) -> Result<PathBuf, String> {
    // Prefer a static archive for xcframework slices when both static and dynamic were built.
    let chosen = libraries
        .iter()
        .find(|p| p.extension().is_some_and(|e| e == "a"))
        .or_else(|| libraries.first())
        .ok_or_else(|| "no library found for xcframework".to_string())?;
    let lib_file = basename(chosen)?;
    let slice_id = match target {
        MetadataTarget::Ios if simulator => "ios-arm64-simulator",
        MetadataTarget::Ios => "ios-arm64",
        MetadataTarget::MacOs if arch == "x86_64" => "macos-x86_64",
        MetadataTarget::MacOs => "macos-arm64",
        _ => unreachable!(),
    };
    if let Some(header) = header
        && !header.is_file()
    {
        return Err(format!("library header `{}` does not exist", header.display()));
    }
    let framework_dir = into.join(format!("{lib_name}.xcframework"));
    // an xcframework holds one library for each platform and variant
    if target == MetadataTarget::MacOs {
        let other = if slice_id == "macos-arm64" { "macos-x86_64" } else { "macos-arm64" };
        let other = framework_dir.join(other);
        if other.is_dir() {
            std::fs::remove_dir_all(&other)
                .map_err(|e| format!("cannot remove {}: {e}", other.display()))?;
            notes.push(format!(
                "{lib_name}.xcframework holds one macOS architecture: replaced by {slice_id}"
            ));
        }
    }
    let slice_dir = framework_dir.join(slice_id);
    fresh(&slice_dir)?;
    copy_file(chosen, &slice_dir.join(lib_file))?;

    if let Some(header) = header {
        let module_name: String = lib_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        // Xcode copies the headers of every xcframework into one directory, so each module
        // needs a subdirectory of its own
        let headers_dir = slice_dir.join("Headers").join(&module_name);
        std::fs::create_dir_all(&headers_dir)
            .map_err(|e| format!("cannot make {}: {e}", headers_dir.display()))?;
        let header_name = basename(header)?;
        copy_file(header, &headers_dir.join(header_name))?;
        let modulemap =
            format!("module {module_name} {{\n    header \"{header_name}\"\n    export *\n}}\n");
        write(&headers_dir.join("module.modulemap"), modulemap.as_bytes())?;
    }

    let plist = Plist::dict([
        ("AvailableLibraries", Plist::Array(available(&framework_dir)?)),
        ("CFBundlePackageType", Plist::string("XFWK")),
        ("XCFrameworkFormatVersion", Plist::string("1.0")),
    ]);
    write(&framework_dir.join("Info.plist"), plist.to_xml().as_bytes())?;
    Ok(framework_dir)
}

/// The `AvailableLibraries` entries of the slices in `framework`.
fn available(framework: &Path) -> Result<Vec<Plist>, String> {
    let mut entries = Vec::new();
    for (slice_id, platform, variant, arch) in SLICES {
        let slice_dir = framework.join(slice_id);
        if !slice_dir.is_dir() {
            continue;
        }
        let library = std::fs::read_dir(&slice_dir)
            .map_err(|e| format!("cannot read {}: {e}", slice_dir.display()))?
            .filter_map(Result::ok)
            .find(|entry| entry.path().is_file())
            .ok_or_else(|| format!("{} holds no library", slice_dir.display()))?
            .file_name()
            .to_string_lossy()
            .into_owned();
        let mut entry = vec![
            ("LibraryIdentifier", Plist::string(slice_id)),
            ("LibraryPath", Plist::string(&library)),
            ("SupportedArchitectures", Plist::strings([arch])),
            ("SupportedPlatform", Plist::string(platform)),
        ];
        if let Some(variant) = variant {
            entry.push(("SupportedPlatformVariant", Plist::string(variant)));
        }
        if slice_dir.join("Headers").is_dir() {
            entry.push(("HeadersPath", Plist::string("Headers")));
        }
        entries.push(Plist::Dict(
            entry.into_iter().map(|(key, value)| (key.to_string(), value)).collect(),
        ));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ebe-bundle-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bundles_xcframework_android_and_windows_layouts() {
        let dir = scratch("layouts");
        let static_lib = dir.join("libdemo.a");
        let shared_so = dir.join("libdemo.so");
        let dll = dir.join("demo.dll");
        let header = dir.join("demo.h");
        std::fs::write(&static_lib, b"a").unwrap();
        std::fs::write(&shared_so, b"so").unwrap();
        std::fs::write(&dll, b"dll").unwrap();
        std::fs::write(&header, b"int demo(void);\n").unwrap();

        let ios_out = dir.join("ios");
        let bundled = bundle_libraries(
            "demo",
            Some(&header),
            &[static_lib],
            MetadataTarget::Ios,
            true,
            "aarch64",
            &ios_out,
        )
        .unwrap();
        let xcf = &bundled.made[0].1;
        assert!(xcf.join("Info.plist").is_file());
        assert!(xcf.join("ios-arm64-simulator/libdemo.a").is_file());
        assert!(xcf.join("ios-arm64-simulator/Headers/demo/demo.h").is_file());
        assert!(xcf.join("ios-arm64-simulator/Headers/demo/module.modulemap").is_file());
        let plist = std::fs::read_to_string(xcf.join("Info.plist")).unwrap();
        assert!(plist.contains("ios-arm64-simulator"));
        assert!(plist.contains("HeadersPath"));

        // bundling another Apple target into the same directory adds a slice
        for (target, simulator, arch) in [
            (MetadataTarget::Ios, false, "aarch64"),
            (MetadataTarget::MacOs, false, "x86_64"),
            (MetadataTarget::MacOs, false, "aarch64"),
        ] {
            let library = dir.join("libdemo.a");
            bundle_libraries("demo", Some(&header), &[library], target, simulator, arch, &ios_out)
                .unwrap();
        }
        let plist = std::fs::read_to_string(xcf.join("Info.plist")).unwrap();
        for slice in ["ios-arm64", "ios-arm64-simulator", "macos-arm64"] {
            assert!(plist.contains(&format!("<string>{slice}</string>")), "{slice}: {plist}");
            assert!(xcf.join(slice).join("libdemo.a").is_file(), "{slice}");
        }
        assert!(!plist.contains("macos-x86_64"), "{plist}");
        assert!(!xcf.join("macos-x86_64").exists());

        let android_out = dir.join("android");
        bundle_libraries(
            "demo",
            Some(&header),
            &[shared_so],
            MetadataTarget::Android,
            false,
            "aarch64",
            &android_out,
        )
        .unwrap();
        assert!(android_out.join("jniLibs/arm64-v8a/libdemo.so").is_file());
        assert!(android_out.join("include/demo.h").is_file());

        let win_out = dir.join("windows");
        bundle_libraries(
            "demo",
            Some(&header),
            &[dll],
            MetadataTarget::Windows,
            false,
            "x86_64",
            &win_out,
        )
        .unwrap();
        assert!(win_out.join("demo/demo.dll").is_file());
        assert!(win_out.join("demo/demo.h").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
