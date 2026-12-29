//! An iOS app: `Name.app` with the program, its `Info.plist`, its icon and its resources,
//! all in the one directory (an iOS bundle has no `Contents/`).
//!
//! The `Info.plist` is made in layers: what `[metadata]` says, then the property lists of
//! the packages the program uses (`plist` in their `[native.ios]`: SDL names its scene
//! delegate there), then what `actool` says about the icon, then the project's own
//! (`plist` in `[metadata.ios]`), which has the last word.
//!
//! The icon goes through `actool`, as Xcode's does: iOS takes an app's icon from a compiled
//! asset catalog. An app for the simulator is signed for this machine, which is all a
//! simulator asks for; one for a device is signed as a development build of Xcode's is (see
//! `signing`).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app::icon::Icon;
use crate::bundle::{Phone, copy_file, copy_resources, file_name, fresh, write};
use crate::metadata::{DeviceFamily, Metadata, Orientation};
use crate::plist::Plist;
use crate::signing;

const XCRUN: &str = "/usr/bin/xcrun";

/// The side of the one picture `actool` makes every size of the icon from.
pub(crate) const ICON_SIDE: u32 = 1024;

/// The `Info.plist` of the app of `name`, before the property lists of the packages and of
/// the project are laid over it.
pub fn info_plist(name: &str, meta: &Metadata, phone: &Phone) -> Plist {
    let minimum = meta.ios.min_os.clone().unwrap_or_else(|| phone.minimum.clone());
    let families: &[DeviceFamily] = if meta.ios.device_family.is_empty() {
        &[DeviceFamily::Iphone, DeviceFamily::Ipad]
    } else {
        &meta.ios.device_family
    };
    let orientations: &[Orientation] = if meta.orientations.is_empty() {
        &[Orientation::Portrait, Orientation::PortraitUpsideDown, Orientation::Landscape]
    } else {
        &meta.orientations
    };
    let mut ways: Vec<&str> = Vec::new();
    for way in orientations.iter().flat_map(|o| o.ios_names()) {
        if !ways.contains(way) {
            ways.push(way);
        }
    }
    // a phone is not held upside down unless that is asked for; a tablet is
    let on_a_phone: Vec<&str> = ways
        .iter()
        .copied()
        .filter(|way| {
            !meta.orientations.is_empty() || *way != "UIInterfaceOrientationPortraitUpsideDown"
        })
        .collect();
    let mut list = Plist::dict([
        ("CFBundleDevelopmentRegion", Plist::string("en")),
        ("CFBundleDisplayName", Plist::string(&meta.name)),
        ("CFBundleExecutable", Plist::string(name)),
        ("CFBundleIdentifier", Plist::string(&meta.id)),
        ("CFBundleInfoDictionaryVersion", Plist::string("6.0")),
        ("CFBundleName", Plist::string(&meta.name)),
        ("CFBundlePackageType", Plist::string("APPL")),
        ("CFBundleShortVersionString", Plist::string(&meta.version)),
        ("CFBundleVersion", Plist::string(&meta.version)),
        (
            "CFBundleSupportedPlatforms",
            Plist::strings([if phone.simulator { "iPhoneSimulator" } else { "iPhoneOS" }]),
        ),
        ("LSRequiresIPhoneOS", Plist::Bool(true)),
        ("MinimumOSVersion", Plist::string(minimum)),
        (
            "UIDeviceFamily",
            Plist::Array(
                families
                    .iter()
                    .map(|family| {
                        Plist::Integer(match family {
                            DeviceFamily::Iphone => 1,
                            DeviceFamily::Ipad => 2,
                        })
                    })
                    .collect(),
            ),
        ),
        // no launch storyboard: the screen is the app's from the start, at its full size
        ("UILaunchScreen", Plist::dict([])),
        ("UIRequiredDeviceCapabilities", Plist::strings(["arm64"])),
        ("UISupportedInterfaceOrientations", Plist::strings(on_a_phone)),
        ("UISupportedInterfaceOrientations~ipad", Plist::strings(ways)),
        // without it a phone with a 120 Hz screen shows 60 frames a second
        ("CADisableMinimumFrameDurationOnPhone", Plist::Bool(true)),
    ]);
    if let (Some(copyright), Plist::Dict(entries)) = (&meta.copyright, &mut list) {
        entries.insert("NSHumanReadableCopyright".to_string(), Plist::string(copyright));
    }
    list
}

/// What a tool wrote, when it ran and succeeded.
fn run(command: &mut Command, what: &str) -> Result<String, String> {
    let out = command.output().map_err(|e| format!("cannot run {what}: {e}"))?;
    if !out.status.success() {
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return Err(format!("{what} failed: {}", said.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The property list in `file`, in whichever form it is written.
pub(crate) fn read_plist(file: &Path) -> Result<Plist, String> {
    let text = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let xml =
        if text.starts_with(b"<?xml") || text.starts_with(b"<plist") || text.starts_with(b"<!") {
            String::from_utf8_lossy(&text).into_owned()
        } else {
            // the binary form, or JSON
            run(
                Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-"]).arg(file),
                "plutil",
            )?
        };
    Plist::from_xml(&xml).map_err(|e| format!("{}: {e}", file.display()))
}

/// Compile the icon into the app, as an asset catalog, and say what `Info.plist` needs to
/// name it. What `actool` makes of an icon is kept in the machine-wide cache, by the icon,
/// the platform, the oldest system and the Xcode it came from: it takes `actool` a second or
/// two, and it is the same for every build of the app.
fn compile_icon(
    icon: &mut Icon,
    app: &Path,
    minimum: &str,
    phone: &Phone,
    work: &Path,
) -> Result<Plist, String> {
    fresh(work)?;
    let png = icon.exactly(ICON_SIDE)?;
    let platform = if phone.simulator { "iphonesimulator" } else { "iphoneos" };
    let key = actool_key(&png, platform, minimum);
    let store = ebe_cache::shared::global();
    let partial = work.join("icon.plist");
    if let Some(store) = store
        && let Some(bytes) = store.get(ACTOOL, &key)
        && let Some((files, plist)) = unpack(&bytes)
    {
        for (name, data) in files {
            write(&app.join(name), &data)?;
        }
        write(&partial, &plist)?;
        return read_plist(&partial);
    }
    let catalog = work.join("Assets.xcassets");
    let set = catalog.join("AppIcon.appiconset");
    write(&catalog.join("Contents.json"), b"{\"info\":{\"author\":\"xcode\",\"version\":1}}\n")?;
    write(&set.join("icon.png"), &png)?;
    write(
        &set.join("Contents.json"),
        b"{\"images\":[{\"filename\":\"icon.png\",\"idiom\":\"universal\",\"platform\":\"ios\",\"size\":\"1024x1024\"}],\
          \"info\":{\"author\":\"xcode\",\"version\":1}}\n",
    )?;
    // into a directory of its own, to know what it made
    let out = work.join("compiled");
    fresh(&out)?;
    run(
        Command::new(XCRUN)
            .args(["actool", "--compile"])
            .arg(&out)
            .args(["--platform", platform])
            .args(["--minimum-deployment-target", minimum])
            .args(["--app-icon", "AppIcon", "--target-device", "iphone", "--target-device", "ipad"])
            .arg("--output-partial-info-plist")
            .arg(&partial)
            .args(["--output-format", "human-readable-text"])
            .arg(&catalog),
        "actool (of Xcode)",
    )?;
    let mut files = Vec::new();
    compiled_files(&out, &out, &mut files)?;
    for (name, data) in &files {
        write(&app.join(name), data)?;
    }
    let plist = std::fs::read(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    if let Some(store) = store {
        store.put(ACTOOL, &key, pack(&files, &plist));
    }
    read_plist(&partial)
}

/// The namespace of what `actool` made in the machine-wide cache.
const ACTOOL: &str = "bundle-actool";

/// What decides what `actool` makes of an icon.
fn actool_key(png: &[u8], platform: &str, minimum: &str) -> ebe_cache::Hash {
    let mut fp = ebe_cache::Fingerprint::new("actool icon v1");
    fp.hash(&ebe_cache::hash(png)).str(platform).str(minimum);
    // the Xcode that is chosen, and its actool as it is on disk
    let developer = std::env::var_os("DEVELOPER_DIR")
        .map(PathBuf::from)
        .or_else(|| std::fs::read_link("/var/db/xcode_select_link").ok())
        .unwrap_or_default();
    fp.str(&developer.to_string_lossy());
    if let Ok(stamp) = ebe_cache::file_stamp(&developer.join("usr/bin/actool")) {
        fp.bytes(&stamp.size.to_le_bytes())
            .bytes(&stamp.modified.0.to_le_bytes())
            .bytes(&stamp.modified.1.to_le_bytes());
    }
    fp.finish()
}

/// The files under `dir`, by their paths relative to `top`.
fn compiled_files(top: &Path, dir: &Path, out: &mut Vec<Compiled>) -> Result<(), String> {
    let mut entries: Vec<_> =
        std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            compiled_files(top, &path, out)?;
        } else {
            let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let name = path.strip_prefix(top).unwrap_or(&path).to_string_lossy().into_owned();
            out.push((name, data));
        }
    }
    Ok(())
}

/// A file `actool` made, by its path in the app.
type Compiled = (String, Vec<u8>);

/// Files and a property list as one run of bytes: for each file its name and data, each
/// after its length, then the list.
fn pack(files: &[Compiled], plist: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(files.len() as u64).to_le_bytes());
    for part in
        files.iter().flat_map(|(name, data)| [name.as_bytes(), data.as_slice()]).chain([plist])
    {
        bytes.extend_from_slice(&(part.len() as u64).to_le_bytes());
        bytes.extend_from_slice(part);
    }
    bytes
}

/// What [`pack`] put together; `None` for anything else.
fn unpack(mut bytes: &[u8]) -> Option<(Vec<Compiled>, Vec<u8>)> {
    fn take(bytes: &mut &[u8]) -> Option<Vec<u8>> {
        let len = usize::try_from(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?)).ok()?;
        let part = bytes.get(8..8usize.checked_add(len)?)?.to_vec();
        *bytes = &bytes[8 + len..];
        Some(part)
    }
    let count = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?) as usize;
    bytes = &bytes[8..];
    let mut files = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        let name = String::from_utf8(take(&mut bytes)?).ok()?;
        if name.split('/').any(|part| part == ".." || part.is_empty()) {
            return None;
        }
        files.push((name, take(&mut bytes)?));
    }
    let plist = take(&mut bytes)?;
    bytes.is_empty().then_some((files, plist))
}

/// Put into the app at `app` what it carries of the frameworks it was linked with: one
/// that is loaded when the app starts whole, in `Frameworks/`, without the headers that
/// were for the compiler; of one that is inside the program, the resource bundles it came
/// with. `sign` is who signs the carried frameworks (`-` for this machine only): a
/// signature of the app does not cover them unless they have one.
pub(crate) fn carry_frameworks(
    phone: &Phone,
    app: &Path,
    sign: Option<&str>,
) -> Result<(), String> {
    for framework in &phone.frameworks {
        if framework.dynamic {
            let carried = app.join("Frameworks").join(format!("{}.framework", framework.name));
            fresh(&carried)?;
            for entry in std::fs::read_dir(&framework.dir)
                .map_err(|e| format!("{}: {e}", framework.dir.display()))?
            {
                let entry = entry.map_err(|e| format!("{}: {e}", framework.dir.display()))?;
                let name = entry.file_name();
                if name == "Headers" || name == "PrivateHeaders" || name == "Modules" {
                    continue;
                }
                crate::bundle::copy_tree(&entry.path(), &carried.join(name))?;
            }
            if let Some(identity) = sign {
                run(
                    Command::new("/usr/bin/codesign")
                        .args(["--force", "--sign", identity, "--timestamp=none"])
                        .arg(&carried),
                    "codesign",
                )?;
            }
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&framework.dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "bundle") && path.is_dir() {
                let carried = app.join(entry.file_name());
                fresh(&carried)?;
                crate::bundle::copy_tree(&path, &carried)?;
            }
        }
    }
    Ok(())
}

/// Make the app of the program `name` at `exe` under `into`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ios_app(
    root: &Path,
    name: &str,
    exe: &Path,
    meta: &Metadata,
    icon: Option<&mut Icon>,
    phone: &Phone,
    into: &Path,
    notes: &mut Vec<String>,
) -> Result<PathBuf, String> {
    if !cfg!(target_os = "macos") {
        return Err("an iOS app is made on a Mac, with the tools of Xcode".to_string());
    }
    let app = into.join(format!("{}.app", file_name(&meta.name)));
    fresh(&app)?;
    copy_file(exe, &app.join(name))?;
    let mut list = info_plist(name, meta, phone);
    for file in &phone.plists {
        list.merge(read_plist(file)?);
    }
    if let Some(icon) = icon {
        if icon.side() < ICON_SIDE {
            notes.push(format!(
                "the icon of `{name}` is {0}x{0} pixels and was scaled up; iOS asks for {ICON_SIDE}",
                icon.side()
            ));
        }
        let minimum = meta.ios.min_os.as_deref().unwrap_or(&phone.minimum);
        let work = root.join(".ebe").join("build").join("app").join(format!("ios-icon-{name}"));
        list.merge(compile_icon(icon, &app, minimum, phone, &work)?);
    }
    copy_resources(root, meta, &app)?;
    if let Some(own) = &meta.ios.plist {
        list.merge(read_plist(own)?);
    }
    write(&app.join("Info.plist"), list.to_xml().as_bytes())?;
    write(&app.join("PkgInfo"), b"APPL????")?;
    // signed last, as a whole: the signature covers every file of the bundle
    let adhoc = |app: &Path| {
        run(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-", "--timestamp=none"])
                .arg(app),
            "codesign",
        )
        .map(|_| ())
    };
    if phone.simulator || phone.unsigned {
        // a simulator asks for no more, and what signs the app later signs it anew
        carry_frameworks(phone, &app, Some("-"))?;
        adhoc(&app)?;
        return Ok(app);
    }
    // a profile may be a file of the project
    let profile = meta.ios.profile.as_ref().map(|profile| {
        let file = root.join(profile);
        if file.is_file() { file.to_string_lossy().into_owned() } else { profile.clone() }
    });
    let wanted = signing::Wanted {
        team: meta.ios.team.as_deref(),
        profile: profile.as_deref(),
        device: phone.device.as_deref(),
    };
    match signing::find(&meta.id, &wanted) {
        Ok(with) => {
            carry_frameworks(phone, &app, Some(&with.identity.sha1))?;
            let own = match &meta.ios.entitlements {
                Some(file) => Some(read_plist(file)?),
                None => None,
            };
            let entitlements = signing::entitlements(&with.profile, &meta.id, own);
            let work = root.join(".ebe").join("build").join("app").join(format!("ios-sign-{name}"));
            signing::sign(&app, &with, &entitlements, &work)?;
            notes.push(format!(
                "`{name}` is signed by {} under the profile \"{}\"",
                with.identity.name, with.profile.name
            ));
        }
        // an app on its way to a phone has to be one the phone takes
        Err(why) if phone.device.is_some() => return Err(why),
        Err(why) => {
            carry_frameworks(phone, &app, Some("-"))?;
            adhoc(&app)?;
            notes.push(format!(
                "{} is signed for this machine only, and an iPhone will not take it: {why}",
                app.display()
            ));
        }
    }
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{IosMetadata, Subsystem};

    fn meta() -> Metadata {
        Metadata {
            name: "Rock & Roll".into(),
            id: "dev.example.rock".into(),
            version: "1.2".into(),
            description: None,
            copyright: Some("(c) me".into()),
            organization: None,
            icon: None,
            categories: Vec::new(),
            resources: Vec::new(),
            windows_subsystem: Subsystem::Gui,
            orientations: Vec::new(),
            ios: IosMetadata::default(),
            android: Default::default(),
        }
    }

    fn entry<'a>(list: &'a Plist, key: &str) -> &'a Plist {
        let Plist::Dict(entries) = list else { panic!("not a dictionary") };
        entries.get(key).unwrap_or_else(|| panic!("no `{key}`"))
    }

    #[test]
    fn the_plist_of_an_app_says_what_metadata_does() {
        let phone = Phone { simulator: true, minimum: "16.0".into(), ..Phone::default() };
        let list = info_plist("rock", &meta(), &phone);
        assert_eq!(entry(&list, "CFBundleExecutable"), &Plist::string("rock"));
        assert_eq!(entry(&list, "CFBundleDisplayName"), &Plist::string("Rock & Roll"));
        assert_eq!(entry(&list, "CFBundleIdentifier"), &Plist::string("dev.example.rock"));
        assert_eq!(entry(&list, "MinimumOSVersion"), &Plist::string("16.0"));
        assert_eq!(
            entry(&list, "CFBundleSupportedPlatforms"),
            &Plist::strings(["iPhoneSimulator"])
        );
        assert_eq!(
            entry(&list, "UIDeviceFamily"),
            &Plist::Array(vec![Plist::Integer(1), Plist::Integer(2)])
        );
        assert_eq!(entry(&list, "NSHumanReadableCopyright"), &Plist::string("(c) me"));
        // every way but upside down on a phone, every way on a tablet
        assert_eq!(
            entry(&list, "UISupportedInterfaceOrientations"),
            &Plist::strings([
                "UIInterfaceOrientationPortrait",
                "UIInterfaceOrientationLandscapeLeft",
                "UIInterfaceOrientationLandscapeRight"
            ])
        );
        let Plist::Array(tablet) = entry(&list, "UISupportedInterfaceOrientations~ipad") else {
            panic!()
        };
        assert_eq!(tablet.len(), 4);
    }

    #[test]
    fn what_metadata_says_for_ios_reaches_the_plist() {
        let mut meta = meta();
        meta.orientations = vec![Orientation::Landscape];
        meta.ios.min_os = Some("17.2".into());
        meta.ios.device_family = vec![DeviceFamily::Iphone];
        let phone = Phone { simulator: false, minimum: "16.0".into(), ..Phone::default() };
        let list = info_plist("rock", &meta, &phone);
        assert_eq!(entry(&list, "MinimumOSVersion"), &Plist::string("17.2"));
        assert_eq!(entry(&list, "CFBundleSupportedPlatforms"), &Plist::strings(["iPhoneOS"]));
        assert_eq!(entry(&list, "UIDeviceFamily"), &Plist::Array(vec![Plist::Integer(1)]));
        let sideways = Plist::strings([
            "UIInterfaceOrientationLandscapeLeft",
            "UIInterfaceOrientationLandscapeRight",
        ]);
        assert_eq!(entry(&list, "UISupportedInterfaceOrientations"), &sideways);
        assert_eq!(entry(&list, "UISupportedInterfaceOrientations~ipad"), &sideways);
    }
}
