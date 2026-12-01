//! `ebe bundle`: the programs of a project laid out the way the system they are for installs
//! them, with what `[metadata]` says about each.
//!
//! - macOS: one `Name.app` for each program, with its `Info.plist`, its icon as an `.icns`
//!   and its resources, signed for this machine when `codesign` is there.
//! - Linux: one tree for the project, to copy into `~/.local` or `/usr`: `bin/`, a desktop
//!   entry for each program in `share/applications/`, the icon at each size in
//!   `share/icons/hicolor/`, and the resources of each program in `share/<program>/`.
//! - Windows: one directory with each `.exe` (which carries its icon already) and the
//!   resources beside it.
//! - The browser: one directory for each program with its page, named `index.html`, its
//!   script, module and preloaded data, and its icon.

use std::path::{Path, PathBuf};

use crate::app::icon::Icon;
use crate::metadata::{Metadata, MetadataSource, MetadataTarget, Subsystem};

/// The sizes of the icon in the Linux tree.
const HICOLOR: [u32; 7] = [16, 32, 48, 64, 128, 256, 512];

/// What `bundle` made.
#[derive(Debug, Default)]
pub struct Bundled {
    /// The application, tree or directory of each program, by program.
    pub made: Vec<(String, PathBuf)>,
    /// Things worth telling the user.
    pub notes: Vec<String>,
}

/// Lay out the programs at `outputs` (the name of each and where `ebe build` put it) under
/// `into`, as `target` installs them.
pub fn bundle(
    root: &Path,
    manifest: &impl MetadataSource,
    outputs: &[(String, PathBuf)],
    target: MetadataTarget,
    into: &Path,
) -> Result<Bundled, String> {
    let mut out = Bundled::default();
    std::fs::create_dir_all(into).map_err(|e| format!("cannot make {}: {e}", into.display()))?;
    // Clean the shared Linux/Windows output directory once before laying out the project's
    // binaries so stale files from removed programs or resources do not linger.
    if matches!(target, MetadataTarget::Linux | MetadataTarget::Windows) {
        fresh(&into.join(manifest.package_name()))?;
    }
    let cache = root.join(".ebe").join("build").join("app");
    for (name, exe) in outputs {
        let meta = crate::metadata::resolve(manifest, root, name, target);
        let mut icon = match &meta.icon {
            Some(path) => Some(Icon::open(path, &cache)?),
            None => None,
        };
        if let Some(icon) = &icon
            && icon.side() < 1024
            && target == MetadataTarget::MacOs
        {
            out.notes.push(format!(
                "the icon of `{name}` is {0}x{0} pixels; macOS shows 1024 on a Retina display",
                icon.side()
            ));
        }
        let made = match target {
            MetadataTarget::MacOs => mac_app(root, name, exe, &meta, icon.as_mut(), into, &mut out.notes)?,
            MetadataTarget::Linux => linux_tree(root, manifest, name, exe, &meta, icon.as_mut(), into)?,
            MetadataTarget::Windows => windows_dir(root, manifest, exe, &meta, into)?,
            MetadataTarget::Emscripten => web_dir(root, name, exe, &meta, icon.as_mut(), into)?,
        };
        out.made.push((name.clone(), made));
    }
    Ok(out)
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    std::fs::write(path, bytes).map_err(io(path))
}

/// Copy a file, keeping whether it can be run.
fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let _ = std::fs::remove_file(to);
    std::fs::copy(from, to).map(|_| ()).map_err(io(from))
}

/// Copy a file or a whole directory.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(from).map_err(io(from))?;
    if !meta.is_dir() {
        return copy_file(from, to);
    }
    std::fs::create_dir_all(to).map_err(io(to))?;
    for entry in std::fs::read_dir(from).map_err(io(from))? {
        let entry = entry.map_err(io(from))?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Copy the resources of a program into `dir`, each under its own name.
fn copy_resources(root: &Path, meta: &Metadata, dir: &Path) -> Result<(), String> {
    for resource in &meta.resources {
        let from = root.join(resource);
        let name = from.file_name().ok_or_else(|| format!("the resource `{}` has no name", resource.display()))?;
        copy_tree(&from, &dir.join(name))?;
    }
    Ok(())
}

/// A fresh directory: what an earlier bundle left there would be wrong now.
fn fresh(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(io(dir))?;
    }
    std::fs::create_dir_all(dir).map_err(io(dir))
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A name that can be a file name: without `/`, `\` or `:`.
fn file_name(text: &str) -> String {
    text.chars().map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).collect()
}

fn info_plist(name: &str, meta: &Metadata, icon: bool) -> String {
    let mut keys = vec![
        ("CFBundleDevelopmentRegion", "en".to_string()),
        ("CFBundleDisplayName", meta.name.clone()),
        ("CFBundleExecutable", name.to_string()),
        ("CFBundleIdentifier", meta.id.clone()),
        ("CFBundleInfoDictionaryVersion", "6.0".to_string()),
        ("CFBundleName", meta.name.clone()),
        ("CFBundlePackageType", "APPL".to_string()),
        ("CFBundleShortVersionString", meta.version.clone()),
        ("CFBundleVersion", meta.version.clone()),
    ];
    if icon {
        keys.push(("CFBundleIconFile", format!("{name}.icns")));
    }
    if let Some(copyright) = &meta.copyright {
        keys.push(("NSHumanReadableCopyright", copyright.clone()));
    }
    keys.sort();
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in keys {
        out.push_str(&format!("\t<key>{key}</key>\n\t<string>{}</string>\n", xml(&value)));
    }
    out.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n");
    out
}

fn mac_app(
    root: &Path,
    name: &str,
    exe: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    into: &Path,
    notes: &mut Vec<String>,
) -> Result<PathBuf, String> {
    let app = into.join(format!("{}.app", file_name(&meta.name)));
    fresh(&app)?;
    let contents = app.join("Contents");
    copy_file(exe, &contents.join("MacOS").join(name))?;
    let has_icon = icon.is_some();
    if let Some(icon) = icon {
        write(&contents.join("Resources").join(format!("{name}.icns")), &icon.icns()?)?;
    }
    copy_resources(root, meta, &contents.join("Resources"))?;
    write(&contents.join("Info.plist"), info_plist(name, meta, has_icon).as_bytes())?;
    write(&contents.join("PkgInfo"), b"APPL????")?;
    // a bundle is signed as a whole: the linker's own signature of the executable alone does
    // not cover the icon and the plist
    if cfg!(target_os = "macos") {
        let signed = std::process::Command::new("codesign")
            .args(["--force", "--sign", "-", "--timestamp=none"])
            .arg(&app)
            .output();
        match signed {
            Ok(out) if out.status.success() => {}
            Ok(out) => notes.push(format!(
                "{} is not signed: {}",
                app.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(e) => notes.push(format!("{} is not signed: cannot run codesign: {e}", app.display())),
        }
    }
    Ok(app)
}

fn desktop_entry(name: &str, meta: &Metadata, icon: bool) -> String {
    let mut out = format!("[Desktop Entry]\nType=Application\nVersion=1.5\nName={}\n", meta.name);
    if let Some(description) = &meta.description {
        out.push_str(&format!("Comment={description}\n"));
    }
    out.push_str(&format!("Exec={name}\n"));
    if icon {
        out.push_str(&format!("Icon={}\n", meta.id));
    }
    out.push_str(&format!("Terminal={}\n", meta.windows_subsystem == Subsystem::Console));
    if !meta.categories.is_empty() {
        out.push_str(&format!("Categories={};\n", meta.categories.join(";")));
    }
    out.push_str(&format!("StartupWMClass={}\n", meta.id));
    out
}

fn linux_tree(
    root: &Path,
    manifest: &impl MetadataSource,
    name: &str,
    exe: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    into: &Path,
) -> Result<PathBuf, String> {
    let tree = into.join(manifest.package_name());
    copy_file(exe, &tree.join("bin").join(name))?;
    let share = tree.join("share");
    let has_icon = icon.is_some();
    if let Some(icon) = icon {
        for (size, png) in icon.pngs(&HICOLOR)? {
            write(&share.join(format!("icons/hicolor/{size}x{size}/apps/{}.png", meta.id)), &png)?;
        }
    }
    write(
        &share.join("applications").join(format!("{}.desktop", meta.id)),
        desktop_entry(name, meta, has_icon).as_bytes(),
    )?;
    let resources = share.join(name);
    if !meta.resources.is_empty() {
        fresh(&resources)?;
        copy_resources(root, meta, &resources)?;
    }
    Ok(tree)
}

fn windows_dir(
    root: &Path,
    manifest: &impl MetadataSource,
    exe: &Path,
    meta: &Metadata,
    into: &Path,
) -> Result<PathBuf, String> {
    let dir = into.join(manifest.package_name());
    let file = exe.file_name().ok_or("the program has no file name")?;
    copy_file(exe, &dir.join(file))?;
    copy_resources(root, meta, &dir)?;
    Ok(dir)
}

fn web_dir(root: &Path, name: &str, page: &Path, meta: &Metadata, icon: Option<&mut Icon>, into: &Path) -> Result<PathBuf, String> {
    let dir = into.join(name);
    fresh(&dir)?;
    let from = page.parent().ok_or("the page is in no directory")?;
    for ext in ["js", "wasm", "data"] {
        let file = from.join(format!("{name}.{ext}"));
        if file.exists() {
            copy_file(&file, &dir.join(format!("{name}.{ext}")))?;
        }
    }
    copy_file(page, &dir.join("index.html"))?;
    let icon_file = from.join(format!("{name}-icon.png"));
    if icon_file.exists() {
        copy_file(&icon_file, &dir.join(format!("{name}-icon.png")))?;
    } else if let Some(icon) = icon
        && let Some(png) = icon.png(192)?
    {
        write(&dir.join(format!("{name}-icon.png")), &png)?;
    }
    copy_resources(root, meta, &dir)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plist_says_what_metadata_does() {
        let meta = Metadata {
            name: "Rock & Roll".into(),
            id: "dev.example.rock".into(),
            version: "1.0".into(),
            description: None,
            copyright: Some("(c) me".into()),
            icon: None,
            categories: vec!["Game".into(), "ArcadeGame".into()],
            resources: Vec::new(),
            windows_subsystem: Subsystem::Gui,
        };
        let plist = info_plist("rock", &meta, true);
        assert!(plist.contains("<key>CFBundleName</key>\n\t<string>Rock &amp; Roll</string>"), "{plist}");
        assert!(plist.contains("<key>CFBundleIconFile</key>\n\t<string>rock.icns</string>"));
        assert!(plist.contains("<key>CFBundleExecutable</key>\n\t<string>rock</string>"));
        let entry = desktop_entry("rock", &meta, true);
        assert!(entry.contains("Name=Rock & Roll\nExec=rock\nIcon=dev.example.rock\nTerminal=false\nCategories=Game;ArcadeGame;\n"), "{entry}");
    }
}
