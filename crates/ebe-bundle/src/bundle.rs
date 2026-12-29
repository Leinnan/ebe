//! `ebe bundle`: the programs of a project laid out the way the system they are for installs
//! them, with what `[metadata]` says about each.
//!
//! - macOS: one `Name.app` for each program, with its `Info.plist`, its icon as an `.icns`
//!   and its resources, signed for this machine when `codesign` is there.
//! - Linux: one tree for the project, to copy into `~/.local` or `/usr`: `bin/`, a desktop
//!   entry for each program in `share/applications/`, the icon at each size in
//!   `share/icons/hicolor/`, and the resources of each program in `share/<program>/`. And
//!   an `AppDir` for each program, packed into an AppImage when `appimagetool` is there.
//! - Windows: one directory with each `.exe` (which carries its icon already) and the
//!   resources beside it, and the same directory as a zip archive.
//! - The browser: one directory for each program with its page, named `index.html`, its
//!   script, module and preloaded data, and its icon.
//! - iOS: one `Name.app` for each program (see `ios`).
//! - Android: one `Name.apk` for each program (see `android`).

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

/// What a phone app is made with, beyond its program and its `[metadata]`: what the
/// packages it uses say (`[native.ios]`, `[native.android]`) and what it was built for.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Phone {
    /// iOS: built for the simulator, and not for a device.
    pub simulator: bool,
    /// The oldest system the program was built for: `16.0` for iOS, `28` for Android.
    pub minimum: String,
    /// iOS: the property lists of the packages, laid over the app's `Info.plist` in this
    /// order.
    pub plists: Vec<PathBuf>,
    /// Android: the Java class the system starts the app with.
    pub activity: Option<String>,
    /// Android: the Java sources of the packages, files and directories.
    pub java: Vec<PathBuf>,
    /// Android: the SDK's build tools (`aapt2`, `d8`, `zipalign`, `apksigner`), when found.
    pub build_tools: Option<PathBuf>,
    /// Android: `android.jar` of the SDK's platform, when found.
    pub platform_jar: Option<PathBuf>,
    /// Android: a Java development kit, when found.
    pub java_home: Option<PathBuf>,
    /// Android: an app a debugger may attach to, as a development build is.
    pub debuggable: bool,
    /// iOS: the device the app is about to be installed on, by its hardware identifier
    /// (UDID). The app is then signed with a profile that lets it run there, or not made.
    #[serde(default)]
    pub device: Option<String>,
    /// iOS: leave the app for a device signed for this machine only, as when Xcode signs
    /// it afterwards.
    #[serde(default)]
    pub unsigned: bool,
    /// iOS: the frameworks of the packages that do not come with the system
    /// (`xcframeworks`), as they are for the device or the simulator.
    #[serde(default)]
    pub frameworks: Vec<PhoneFramework>,
    /// Android: what only the Gradle project builds (`[native.android.gradle]` of the
    /// packages).
    #[serde(default)]
    pub gradle: PhoneGradle,
}

/// A framework an iOS app was linked with: `dir` is its `.framework`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PhoneFramework {
    pub name: String,
    pub dir: PathBuf,
    /// Loaded when the app starts, so the app carries it in `Frameworks/`; otherwise it is
    /// inside the program, and the app carries only the resources it came with.
    pub dynamic: bool,
}

/// The parts of an Android app that Gradle builds: Java sources (files and directories),
/// libraries from Maven as `group:name:version`, and the repositories that have them, each
/// an address or a directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PhoneGradle {
    pub java: Vec<PathBuf>,
    pub dependencies: Vec<String>,
    pub repositories: Vec<String>,
}

impl PhoneGradle {
    pub fn is_empty(&self) -> bool {
        self.java.is_empty() && self.dependencies.is_empty() && self.repositories.is_empty()
    }
}

/// The API level Android apps are made for when `[metadata.android]` does not say.
pub fn android_target_sdk() -> u32 {
    crate::android::TARGET_SDK
}

/// Lay out the programs at `outputs` (the name of each and where `ebe build` put it) under
/// `into`, as `target` installs them.
pub fn bundle(
    root: &Path,
    manifest: &impl MetadataSource,
    outputs: &[(String, PathBuf)],
    target: MetadataTarget,
    phone: Option<&Phone>,
    into: &Path,
) -> Result<Bundled, String> {
    let mut out = Bundled::default();
    if matches!(target, MetadataTarget::Ios | MetadataTarget::Android) && phone.is_none() {
        let (system, section) =
            if target == MetadataTarget::Ios { ("iOS", "ios") } else { ("Android", "android") };
        return Err(format!(
            "this project builds a program for {system} and not an app: none of its packages starts one \
             (`sdl3` does, in `[native.{section}]`). `ebe run` and `ebe test` start a program as it is"
        ));
    }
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
        // the program lies at the top of an app under its own name, an example's too
        let file = program_file(name);
        let made = match target {
            MetadataTarget::MacOs => {
                mac_app(root, file, exe, &meta, icon.as_mut(), into, &mut out.notes)?
            }
            MetadataTarget::Linux => {
                linux_tree(root, manifest, file, exe, &meta, icon.as_mut(), into)?
            }
            MetadataTarget::Windows => windows_dir(root, manifest, exe, &meta, into)?,
            MetadataTarget::Emscripten => web_dir(root, file, exe, &meta, icon.as_mut(), into)?,
            MetadataTarget::Ios => {
                let phone = phone.expect("checked above");
                crate::ios::ios_app(
                    root,
                    file,
                    exe,
                    &meta,
                    icon.as_mut(),
                    phone,
                    into,
                    &mut out.notes,
                )?
            }
            MetadataTarget::Android => {
                let phone = phone.expect("checked above");
                crate::android::android_apk(
                    root,
                    file,
                    exe,
                    &meta,
                    icon.as_mut(),
                    phone,
                    into,
                    &mut out.notes,
                )?
            }
        };
        out.made.push((name.clone(), made));
        if target == MetadataTarget::Linux {
            let dir = app_dir(root, file, exe, &meta, icon.as_mut(), into)?;
            out.made.push((name.clone(), dir.clone()));
            if let Some(image) = app_image(&dir, &meta, icon.is_some(), into, &mut out.notes)? {
                out.made.push((name.clone(), image));
            }
            let bytes = std::fs::read(exe).map_err(io(exe))?;
            if let Some((major, minor)) = glibc_floor(&bytes) {
                out.notes.push(format!(
                    "`{name}` needs glibc {major}.{minor} or newer, the newest version it was linked against; \
                     build it on an older system (or in the Steam Runtime) for it to run on older ones"
                ));
            }
        }
    }
    if target == MetadataTarget::Windows && !outputs.is_empty() {
        let dir = into.join(manifest.package_name());
        let archive = into.join(format!("{}.zip", manifest.package_name()));
        write(&archive, &zip_tree(&dir, manifest.package_name())?)?;
        out.made.push((manifest.package_name().to_string(), archive));
    }
    Ok(out)
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    std::fs::write(path, bytes).map_err(io(path))
}

/// Copy a file, keeping whether it can be run.
pub(crate) fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let _ = std::fs::remove_file(to);
    std::fs::copy(from, to).map(|_| ()).map_err(io(from))
}

/// Copy a file or a whole directory.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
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
pub(crate) fn copy_resources(root: &Path, meta: &Metadata, dir: &Path) -> Result<(), String> {
    for resource in &meta.resources {
        let from = root.join(resource);
        let name = from
            .file_name()
            .ok_or_else(|| format!("the resource `{}` has no name", resource.display()))?;
        copy_tree(&from, &dir.join(name))?;
    }
    Ok(())
}

/// A fresh directory: what an earlier bundle left there would be wrong now.
pub(crate) fn fresh(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(io(dir))?;
    }
    std::fs::create_dir_all(dir).map_err(io(dir))
}

pub(crate) fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The program's file in an app: its name, or for an example (`examples/<name>` in a
/// build) the example's own name.
pub fn program_file(name: &str) -> &str {
    name.strip_prefix("examples/").unwrap_or(name)
}

/// What chooses the program `name` in a build: `--bin` with its name, or `--example` with
/// the example's.
pub(crate) fn program_option(name: &str) -> (&'static str, &str) {
    match name.strip_prefix("examples/") {
        Some(example) => ("--example", example),
        None => ("--bin", name),
    }
}

/// A name that can be a file name: without `/`, `\` or `:`.
pub(crate) fn file_name(text: &str) -> String {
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
            Err(e) => {
                notes.push(format!("{} is not signed: cannot run codesign: {e}", app.display()))
            }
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

/// An `AppDir` for one program, as `appimagetool` packs it: the Linux tree's layout under
/// `usr/`, with the desktop entry and the icon at the top, and `AppRun` the program.
fn app_dir(
    root: &Path,
    name: &str,
    exe: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    into: &Path,
) -> Result<PathBuf, String> {
    let dir = into.join(format!("{}.AppDir", file_name(&meta.name)));
    fresh(&dir)?;
    let usr = dir.join("usr");
    copy_file(exe, &usr.join("bin").join(name))?;
    let has_icon = icon.is_some();
    if let Some(icon) = icon {
        for (size, png) in icon.pngs(&HICOLOR)? {
            write(
                &usr.join(format!("share/icons/hicolor/{size}x{size}/apps/{}.png", meta.id)),
                &png,
            )?;
        }
        let side = icon.side().min(256);
        if let Some(png) = icon.png(side)? {
            write(&dir.join(format!("{}.png", meta.id)), &png)?;
            link(&format!("{}.png", meta.id), &dir.join(".DirIcon"))?;
        }
    }
    let entry = desktop_entry(name, meta, has_icon);
    write(&usr.join("share/applications").join(format!("{}.desktop", meta.id)), entry.as_bytes())?;
    write(&dir.join(format!("{}.desktop", meta.id)), entry.as_bytes())?;
    if !meta.resources.is_empty() {
        copy_resources(root, meta, &usr.join("share").join(name))?;
    }
    // the program found through a link runs as itself, so it finds `share/<program>`
    link(&format!("usr/bin/{name}"), &dir.join("AppRun"))?;
    Ok(dir)
}

/// A symbolic link at `at` to `target`, relative to the link's directory.
#[cfg(unix)]
fn link(target: &str, at: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(at);
    std::os::unix::fs::symlink(target, at).map_err(io(at))
}

#[cfg(not(unix))]
fn link(target: &str, at: &Path) -> Result<(), String> {
    let from = at.parent().ok_or("a link in no directory")?.join(target);
    copy_file(&from, at)
}

/// `appimagetool`, from `APPIMAGETOOL` or the `PATH`.
fn find_appimagetool() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("APPIMAGETOOL") {
        return Some(PathBuf::from(path));
    }
    let names =
        ["appimagetool".to_string(), format!("appimagetool-{}.AppImage", std::env::consts::ARCH)];
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        for name in &names {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Pack an `AppDir` into an AppImage beside it, when this is Linux and `appimagetool` is
/// there; otherwise say how.
fn app_image(
    dir: &Path,
    meta: &Metadata,
    has_icon: bool,
    into: &Path,
    notes: &mut Vec<String>,
) -> Result<Option<PathBuf>, String> {
    if !cfg!(target_os = "linux") {
        return Ok(None);
    }
    if !has_icon {
        notes.push(format!(
            "{} is not packed into an AppImage: an AppImage needs an icon",
            dir.display()
        ));
        return Ok(None);
    }
    let Some(tool) = find_appimagetool() else {
        notes.push(format!(
            "{} is ready for `appimagetool`, which is not installed (or name it in `APPIMAGETOOL`)",
            dir.display()
        ));
        return Ok(None);
    };
    let arch = std::env::consts::ARCH;
    let image = into.join(format!(
        "{}-{}-{arch}.AppImage",
        file_name(&meta.name).replace(' ', "_"),
        meta.version
    ));
    let _ = std::fs::remove_file(&image);
    let packed = std::process::Command::new(&tool).env("ARCH", arch).arg(dir).arg(&image).output();
    match packed {
        Ok(out) if out.status.success() && image.is_file() => Ok(Some(image)),
        Ok(out) => {
            notes.push(format!(
                "{} could not pack {}: {}",
                tool.display(),
                dir.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
            Ok(None)
        }
        Err(e) => {
            notes.push(format!("cannot run {}: {e}", tool.display()));
            Ok(None)
        }
    }
}

/// The newest `GLIBC_2.N` symbol version a Linux program names: the oldest glibc it runs on.
fn glibc_floor(bytes: &[u8]) -> Option<(u32, u32)> {
    const TAG: &[u8] = b"GLIBC_2.";
    let mut best: Option<(u32, u32)> = None;
    let mut at = 0;
    while at + TAG.len() < bytes.len() {
        if &bytes[at..at + TAG.len()] != TAG {
            at += 1;
            continue;
        }
        at += TAG.len();
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        // `GLIBC_2.2.5` is 2.2; what follows a second dot is a patch level
        if let Some(minor) =
            std::str::from_utf8(&bytes[start..at]).ok().and_then(|t| t.parse::<u32>().ok())
        {
            let terminated = at == bytes.len() || matches!(bytes[at], 0 | b'.');
            if terminated && best.is_none_or(|(_, m)| minor > m) {
                best = Some((2, minor));
            }
        }
    }
    best
}

/// The files under `dir`, each with its name under `prefix/`, in the order of their names.
pub(crate) fn tree_files(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let mut entries: Vec<_> =
        std::fs::read_dir(dir).map_err(io(dir))?.collect::<Result<_, _>>().map_err(io(dir))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let inner = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if path.is_dir() {
            tree_files(&path, &inner, out)?;
        } else {
            out.push((inner, path));
        }
    }
    Ok(())
}

/// The files under `dir` as a zip archive, under `prefix/`, compressed where that helps,
/// with no times so that the same files give the same archive.
fn zip_tree(dir: &Path, prefix: &str) -> Result<Vec<u8>, String> {
    let mut list = Vec::new();
    tree_files(dir, prefix, &mut list)?;
    zip_files(&list, |_| false).map_err(|e| format!("{}: {e}", dir.display()))
}

/// A zip archive of `list`, the name in the archive and the file of each: compressed where
/// that saves a tenth or more, unless `as_it_is` says the file of that name is to be kept
/// as it is. A file that is compressed already (a game's pak, a picture) is stored: it
/// would save little and be inflated whole at each read, which at a phone's start-up is
/// time (a 22 MB pak that deflated by 3% took a tenth of a second on a Galaxy A05s), and
/// Android reads a stored asset straight from the package. No times, so that the same files
/// give the same archive.
pub(crate) fn zip_files(
    list: &[(String, PathBuf)],
    as_it_is: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, path) in list {
        let data = std::fs::read(path).map_err(io(path))?;
        let mut crc = flate2::Crc::new();
        crc.update(&data);
        let deflated = if as_it_is(name) {
            None
        } else {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            encoder.write_all(&data).map_err(io(path))?;
            Some(encoder.finish().map_err(io(path))?)
                .filter(|deflated| deflated.len() < data.len() - data.len() / 10)
        };
        let (method, stored): (u16, &[u8]) = match &deflated {
            Some(deflated) => (8, deflated),
            None => (0, &data),
        };
        if out.len() > u32::MAX as usize - stored.len() - 1024 || list.len() > 65535 {
            return Err("too large for a zip archive without zip64".to_string());
        }
        let offset = out.len() as u32;
        // 1980-01-01 00:00, UTF-8 names
        let header = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&(3u16 << 8 | 20).to_le_bytes());
            }
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&method.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0x21u16.to_le_bytes());
            h.extend_from_slice(&crc.sum().to_le_bytes());
            h.extend_from_slice(&(stored.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h
        };
        out.extend_from_slice(&header(0x04034b50, false));
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(stored);
        central.extend_from_slice(&header(0x02014b50, true));
        // comment length, disk, internal attributes, external attributes (rw-r--r--), offset
        central.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        central.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(list.len() as u16).to_le_bytes());
    out.extend_from_slice(&(list.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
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

fn web_dir(
    root: &Path,
    name: &str,
    page: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    into: &Path,
) -> Result<PathBuf, String> {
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
            organization: None,
            icon: None,
            categories: vec!["Game".into(), "ArcadeGame".into()],
            resources: Vec::new(),
            windows_subsystem: Subsystem::Gui,
            orientations: Vec::new(),
            ios: Default::default(),
            android: Default::default(),
        };
        let plist = info_plist("rock", &meta, true);
        assert!(
            plist.contains("<key>CFBundleName</key>\n\t<string>Rock &amp; Roll</string>"),
            "{plist}"
        );
        assert!(plist.contains("<key>CFBundleIconFile</key>\n\t<string>rock.icns</string>"));
        assert!(plist.contains("<key>CFBundleExecutable</key>\n\t<string>rock</string>"));
        let entry = desktop_entry("rock", &meta, true);
        assert!(entry.contains("Name=Rock & Roll\nExec=rock\nIcon=dev.example.rock\nTerminal=false\nCategories=Game;ArcadeGame;\n"), "{entry}");
    }

    #[test]
    fn the_glibc_floor_is_the_newest_version_named() {
        let names = b"\0GLIBC_2.2.5\0GLIBC_2.34\0GLIBC_2.17\0GLIBC_PRIVATE\0GLIBC_2.3.4\0";
        assert_eq!(glibc_floor(names), Some((2, 34)));
        assert_eq!(glibc_floor(b"no versions here"), None);
        // `GLIBC_2.38` in the middle of other text is not a version
        assert_eq!(glibc_floor(b"\0GLIBC_2.38x\0GLIBC_2.4\0"), Some((2, 4)));
    }
}
