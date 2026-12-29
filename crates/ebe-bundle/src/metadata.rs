//! `[metadata]` in `ebe.toml`: what a program is called and looks like to the system it
//! runs on, layered by target and by program.
//!
//! The layers, from the least to the most specific: `[metadata]`, `[metadata.desktop]`,
//! `[metadata.<os>]`, then the same three under `[bin.<name>.metadata]` (or, for an example
//! program, `[example.<name>.metadata]`). A browser build
//! takes neither `desktop` nor an operating system's section, but `emscripten`; a phone's
//! takes `ios` or `android` and not `desktop`. A field set in a more specific layer replaces
//! the one below; lists replace too, they are not joined.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Minimal view of a project manifest required for metadata resolution and bundling.
pub trait MetadataSource {
    fn package_name(&self) -> &str;
    fn package_version(&self) -> Option<&str>;
    fn root_metadata(&self) -> Option<&MetadataLayer>;
    fn bin_metadata(&self, bin_name: &str) -> Option<&MetadataLayer>;
    fn all_bin_metadata(&self) -> Vec<(&str, &MetadataLayer)>;
    /// `[example.<name>.metadata]`, for a manifest that has examples.
    fn example_metadata(&self, _example: &str) -> Option<&MetadataLayer> {
        None
    }
    fn all_example_metadata(&self) -> Vec<(&str, &MetadataLayer)> {
        Vec::new()
    }
}

/// One layer of `[metadata]`: every field optional.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataLayer {
    /// The name people see: the title of a window or a page, the name under an icon.
    pub name: Option<String>,
    /// The identifier the system knows the program by: a macOS bundle identifier, the name
    /// of a Linux desktop entry, a Wayland app id. Letters, digits, `.` and `-`.
    pub id: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub copyright: Option<String>,
    /// Who makes the program: the folder above the program's own on Windows
    /// (`core::app::project_dirs()`) and the company in its version resource.
    pub organization: Option<String>,
    /// A square PNG of at least 256 pixels, relative to `ebe.toml`.
    pub icon: Option<PathBuf>,
    /// The categories of a Linux desktop entry, such as `Game` or `Utility`.
    pub categories: Option<Vec<String>>,
    /// Files and directories `ebe bundle` copies beside the program, relative to `ebe.toml`.
    pub resources: Option<Vec<PathBuf>>,
    /// `gui` for a program with windows of its own, which Windows starts without a console.
    pub windows_subsystem: Option<Subsystem>,
    /// The ways a phone app may be held. Without it, every way the device offers.
    pub orientations: Option<Vec<Orientation>>,
    /// iOS: the oldest system the app runs on, such as `16.0`.
    pub min_os: Option<String>,
    /// iOS: the development team that signs the app, by its ten-character identifier.
    pub team: Option<String>,
    /// iOS: the provisioning profile to sign with, by its name, its identifier or its file.
    /// Without it, one of the team that covers the app's id is looked for.
    pub profile: Option<String>,
    /// iOS: the devices the app is for. Without it, both.
    pub device_family: Option<Vec<DeviceFamily>>,
    /// iOS: a property list whose entries are added to the app's `Info.plist`, relative to
    /// `ebe.toml`; they replace the ones `ebe` writes.
    pub plist: Option<PathBuf>,
    /// iOS: the entitlements the app is signed with, relative to `ebe.toml`.
    pub entitlements: Option<PathBuf>,
    /// Android: the oldest system the app runs on, as its API level.
    pub min_sdk: Option<u32>,
    /// Android: the API level the app was made for.
    pub target_sdk: Option<u32>,
    /// Android: the number that tells one build of the app from an older one. Without it,
    /// made of the version: 1.2.3 is 10203.
    pub version_code: Option<u32>,
    /// Android: what the app asks to be allowed, such as `android.permission.INTERNET`.
    pub permissions: Option<Vec<String>>,
    /// Android: an `AndroidManifest.xml` to use in place of the one `ebe` writes, relative
    /// to `ebe.toml`.
    pub manifest: Option<PathBuf>,
    /// Android: named values of the application in the manifest (`<meta-data>`), which
    /// libraries read: an ads library's application identifier, for one.
    pub meta_data: Option<BTreeMap<String, String>>,
    /// Android: the file that says what the release build of the Gradle project is signed
    /// with, relative to `ebe.toml`: `storeFile`, `storePassword`, `keyAlias` and
    /// `keyPassword`, a line each. Not a file to share.
    pub keystore: Option<PathBuf>,
    /// Android: whether a profiler run from the shell (`simpleperf`, Android Studio's) may
    /// look into the app when it is not a development build (`<profileable
    /// android:shell="true" />`). For a build that is measured, not one that is shipped.
    pub profileable: Option<bool>,
    pub desktop: Option<Box<MetadataLayer>>,
    pub macos: Option<Box<MetadataLayer>>,
    pub linux: Option<Box<MetadataLayer>>,
    pub windows: Option<Box<MetadataLayer>>,
    pub emscripten: Option<Box<MetadataLayer>>,
    pub ios: Option<Box<MetadataLayer>>,
    pub android: Option<Box<MetadataLayer>>,
}

/// A way to hold a phone. `landscape` is both of its sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Portrait,
    PortraitUpsideDown,
    Landscape,
    LandscapeLeft,
    LandscapeRight,
}

/// A kind of device iOS runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceFamily {
    Iphone,
    Ipad,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Subsystem {
    #[default]
    Console,
    Gui,
}

/// What a program is built for, as far as metadata goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataTarget {
    MacOs,
    Linux,
    Windows,
    Emscripten,
    Ios,
    Android,
}

impl MetadataTarget {
    /// What a build for `target` is for.
    pub fn for_target(target: ebe_target::Target) -> MetadataTarget {
        match target.os {
            ebe_target::Os::Macos => MetadataTarget::MacOs,
            ebe_target::Os::Linux => MetadataTarget::Linux,
            ebe_target::Os::Windows => MetadataTarget::Windows,
            ebe_target::Os::Emscripten => MetadataTarget::Emscripten,
            ebe_target::Os::Ios => MetadataTarget::Ios,
            ebe_target::Os::Android => MetadataTarget::Android,
        }
    }

    /// The name of the target's directory under `.ebe/bundle`.
    pub fn name(self) -> &'static str {
        match self {
            MetadataTarget::MacOs => "macos",
            MetadataTarget::Linux => "linux",
            MetadataTarget::Windows => "windows",
            MetadataTarget::Emscripten => "web",
            MetadataTarget::Ios => "ios",
            MetadataTarget::Android => "android",
        }
    }

    pub const ALL: [MetadataTarget; 6] = [
        MetadataTarget::MacOs,
        MetadataTarget::Linux,
        MetadataTarget::Windows,
        MetadataTarget::Emscripten,
        MetadataTarget::Ios,
        MetadataTarget::Android,
    ];
}

/// The metadata of one program for one target, every layer applied and defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub name: String,
    pub id: String,
    pub version: String,
    pub description: Option<String>,
    pub copyright: Option<String>,
    pub organization: Option<String>,
    /// Where the icon is.
    pub icon: Option<PathBuf>,
    pub categories: Vec<String>,
    pub resources: Vec<PathBuf>,
    pub windows_subsystem: Subsystem,
    /// The ways a phone app may be held; empty for every way.
    #[serde(default)]
    pub orientations: Vec<Orientation>,
    #[serde(default)]
    pub ios: IosMetadata,
    #[serde(default)]
    pub android: AndroidMetadata,
}

/// What `[metadata]` says for an iOS app only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IosMetadata {
    pub min_os: Option<String>,
    pub team: Option<String>,
    pub profile: Option<String>,
    /// Empty for both.
    pub device_family: Vec<DeviceFamily>,
    /// Where the extra property list is.
    pub plist: Option<PathBuf>,
    /// Where the entitlements are.
    pub entitlements: Option<PathBuf>,
}

/// What `[metadata]` says for an Android app only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AndroidMetadata {
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    pub version_code: Option<u32>,
    pub permissions: Vec<String>,
    /// Where the manifest to use is.
    pub manifest: Option<PathBuf>,
    /// The application's named values (`<meta-data>`), by name.
    pub meta_data: BTreeMap<String, String>,
    /// Where the file that names the release key is; it need not exist.
    pub keystore: Option<PathBuf>,
    /// A shell's profiler may look into the app.
    pub profileable: bool,
}

impl Metadata {
    /// Whether anything was said about the program, beyond what is known without `[metadata]`.
    pub fn is_described(&self) -> bool {
        self.icon.is_some() || self.description.is_some() || self.copyright.is_some()
    }

    /// The numbers of the version, four of them as Windows wants: `1.2.3-beta` is 1.2.3.0.
    pub fn version_numbers(&self) -> [u16; 4] {
        let mut out = [0u16; 4];
        let numeric = self.version.split(['-', '+']).next().unwrap_or_default();
        for (slot, part) in out.iter_mut().zip(numeric.split('.')) {
            *slot = part.parse().unwrap_or(0);
        }
        out
    }

    /// The number Android tells builds of the app apart by: the one given, or one made of
    /// the version, two digits for each of the minor and the patch number. At least 1.
    pub fn version_code(&self) -> u32 {
        let [major, minor, patch, _] = self.version_numbers();
        let made = major as u32 * 10_000 + (minor as u32).min(99) * 100 + (patch as u32).min(99);
        self.android.version_code.unwrap_or(made).max(1)
    }
}

impl Orientation {
    /// The orientations iOS knows this one as (`UISupportedInterfaceOrientations`).
    pub fn ios_names(self) -> &'static [&'static str] {
        match self {
            Orientation::Portrait => &["UIInterfaceOrientationPortrait"],
            Orientation::PortraitUpsideDown => &["UIInterfaceOrientationPortraitUpsideDown"],
            Orientation::Landscape => {
                &["UIInterfaceOrientationLandscapeLeft", "UIInterfaceOrientationLandscapeRight"]
            }
            Orientation::LandscapeLeft => &["UIInterfaceOrientationLandscapeLeft"],
            Orientation::LandscapeRight => &["UIInterfaceOrientationLandscapeRight"],
        }
    }

    /// What Android's manifest calls holding a phone in these ways (`android:screenOrientation`).
    pub fn android_name(all: &[Orientation]) -> &'static str {
        let has = |o: Orientation| all.contains(&o);
        let portrait = has(Orientation::Portrait);
        let upside_down = has(Orientation::PortraitUpsideDown);
        let left = has(Orientation::Landscape) || has(Orientation::LandscapeLeft);
        let right = has(Orientation::Landscape) || has(Orientation::LandscapeRight);
        match (portrait, upside_down, left, right) {
            (false, false, false, false) | (true, true, true, true) => "fullUser",
            (true, false, false, false) => "portrait",
            (false, true, false, false) => "reversePortrait",
            (_, _, false, false) => "userPortrait",
            (false, false, true, false) => "landscape",
            (false, false, false, true) => "reverseLandscape",
            (false, false, true, true) => "userLandscape",
            _ => "user",
        }
    }
}

/// Why `id` cannot name an Android app, which is known by a Java package: parts joined by
/// `.`, at least two, each a letter followed by letters, digits and `_`.
pub fn java_package_problem(id: &str) -> Option<String> {
    let parts: Vec<&str> = id.split('.').collect();
    let good = |part: &str| {
        part.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if parts.len() >= 2 && parts.iter().all(|part| good(part)) {
        return None;
    }
    Some(format!(
        "the id `{id}` cannot name an Android app: it takes parts joined by `.`, at least two, each a letter \
         followed by letters, digits and `_`, as in `com.example.game`; set `id` in `[metadata.android]`"
    ))
}

/// The id an Android app gets when `[metadata]` gives none: `name` under `com.example`,
/// with `_` for what a Java package cannot have.
pub fn default_android_id(name: &str) -> String {
    format!("com.example.{}", android_part(name))
}

/// `name` as one part of an Android app's id: lowercase, `_` for what a Java package cannot
/// have, and a letter first.
fn android_part(name: &str) -> String {
    let mut part: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    if !part.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        part.insert(0, 'a');
    }
    part
}

/// The oldest system `[metadata]` asks a build for `target` to run on, where it asks: iOS's
/// version or Android's API level, of the layers every program of the project shares.
pub fn minimum_system(manifest: &impl MetadataSource, target: MetadataTarget) -> Option<String> {
    let layers = manifest.root_metadata()?.for_target(target);
    match target {
        MetadataTarget::Ios => layers.iter().rev().find_map(|l| l.min_os.clone()),
        MetadataTarget::Android => {
            layers.iter().rev().find_map(|l| l.min_sdk).map(|api| api.to_string())
        }
        _ => None,
    }
}

impl MetadataLayer {
    /// The layers below this one that apply to `target`, least specific first.
    fn for_target(&self, target: MetadataTarget) -> Vec<&MetadataLayer> {
        let mut out = vec![self];
        let os = match target {
            MetadataTarget::Emscripten => {
                return out.into_iter().chain(self.emscripten.as_deref()).collect();
            }
            MetadataTarget::Ios => return out.into_iter().chain(self.ios.as_deref()).collect(),
            MetadataTarget::Android => {
                return out.into_iter().chain(self.android.as_deref()).collect();
            }
            MetadataTarget::MacOs => self.macos.as_deref(),
            MetadataTarget::Linux => self.linux.as_deref(),
            MetadataTarget::Windows => self.windows.as_deref(),
        };
        out.extend(self.desktop.as_deref());
        out.extend(os);
        out
    }

    fn sections(&self) -> [(&'static str, Option<&MetadataLayer>); 7] {
        [
            ("desktop", self.desktop.as_deref()),
            ("macos", self.macos.as_deref()),
            ("linux", self.linux.as_deref()),
            ("windows", self.windows.as_deref()),
            ("emscripten", self.emscripten.as_deref()),
            ("ios", self.ios.as_deref()),
            ("android", self.android.as_deref()),
        ]
    }
}

/// The metadata of `bin_name` for `target`. Paths are made absolute against `root`.
pub fn resolve(
    manifest: &impl MetadataSource,
    root: &Path,
    bin_name: &str,
    target: MetadataTarget,
) -> Metadata {
    // the program of an example is called `examples/<name>` in a build
    if let Some(example) = bin_name.strip_prefix("examples/") {
        return resolve_example(manifest, root, example, target);
    }
    resolve_layers(manifest, root, bin_name, manifest.bin_metadata(bin_name), target)
}

/// The metadata of the example program `example` for `target`: `[metadata]` with
/// `[example.<name>.metadata]` on top. Paths are made absolute against `root`.
///
/// An example is an app of its own beside the package's, so it does not take the package's
/// id: unless its own layers give one, its id is the package's (from `[metadata]`, or made
/// from the package's name) with the example's name after it, `dev.example.engine.cube`.
pub fn resolve_example(
    manifest: &impl MetadataSource,
    root: &Path,
    example: &str,
    target: MetadataTarget,
) -> Metadata {
    let own = manifest.example_metadata(example);
    let mut meta = resolve_layers(manifest, root, example, own, target);
    let id_of = |layer: Option<&MetadataLayer>| {
        layer.and_then(|l| l.for_target(target).into_iter().rev().find_map(|l| l.id.clone()))
    };
    if id_of(own).is_none() {
        let package = id_of(manifest.root_metadata());
        meta.id = match target {
            MetadataTarget::Android => {
                format!(
                    "{}.{}",
                    package.unwrap_or_else(|| default_android_id(manifest.package_name())),
                    android_part(example)
                )
            }
            _ => format!(
                "{}.{}",
                package.unwrap_or_else(|| default_id(manifest.package_name())),
                default_id(example)
            ),
        };
    }
    meta
}

fn resolve_layers(
    manifest: &impl MetadataSource,
    root: &Path,
    bin_name: &str,
    own: Option<&MetadataLayer>,
    target: MetadataTarget,
) -> Metadata {
    let mut layers: Vec<&MetadataLayer> = Vec::new();
    if let Some(base) = manifest.root_metadata() {
        layers.extend(base.for_target(target));
    }
    if let Some(own) = own {
        layers.extend(own.for_target(target));
    }
    let last = |field: fn(&MetadataLayer) -> Option<&String>| {
        layers.iter().rev().find_map(|l| field(l)).cloned()
    };
    let name = last(|l| l.name.as_ref()).unwrap_or_else(|| bin_name.to_string());
    let id = last(|l| l.id.as_ref()).unwrap_or_else(|| match target {
        MetadataTarget::Android => default_android_id(bin_name),
        _ => default_id(bin_name),
    });
    let path = |field: fn(&MetadataLayer) -> Option<&PathBuf>| {
        layers.iter().rev().find_map(|l| field(l)).map(|p| root.join(p))
    };
    let version = last(|l| l.version.as_ref())
        .or_else(|| manifest.package_version().map(str::to_string))
        .unwrap_or_else(|| "0.0.0".to_string());
    Metadata {
        name,
        id,
        version,
        description: last(|l| l.description.as_ref()),
        copyright: last(|l| l.copyright.as_ref()),
        organization: last(|l| l.organization.as_ref()),
        icon: layers.iter().rev().find_map(|l| l.icon.as_ref()).map(|p| root.join(p)),
        categories: layers.iter().rev().find_map(|l| l.categories.clone()).unwrap_or_default(),
        resources: layers.iter().rev().find_map(|l| l.resources.clone()).unwrap_or_default(),
        windows_subsystem: layers
            .iter()
            .rev()
            .find_map(|l| l.windows_subsystem)
            .unwrap_or_default(),
        orientations: layers.iter().rev().find_map(|l| l.orientations.clone()).unwrap_or_default(),
        ios: IosMetadata {
            min_os: last(|l| l.min_os.as_ref()),
            team: last(|l| l.team.as_ref()),
            profile: last(|l| l.profile.as_ref()),
            device_family: layers
                .iter()
                .rev()
                .find_map(|l| l.device_family.clone())
                .unwrap_or_default(),
            plist: path(|l| l.plist.as_ref()),
            entitlements: path(|l| l.entitlements.as_ref()),
        },
        android: AndroidMetadata {
            min_sdk: layers.iter().rev().find_map(|l| l.min_sdk),
            target_sdk: layers.iter().rev().find_map(|l| l.target_sdk),
            version_code: layers.iter().rev().find_map(|l| l.version_code),
            permissions: layers
                .iter()
                .rev()
                .find_map(|l| l.permissions.clone())
                .unwrap_or_default(),
            manifest: path(|l| l.manifest.as_ref()),
            meta_data: layers.iter().rev().find_map(|l| l.meta_data.clone()).unwrap_or_default(),
            keystore: path(|l| l.keystore.as_ref()),
            profileable: layers.iter().rev().find_map(|l| l.profileable).unwrap_or(false),
        },
    }
}

/// An identifier made from a program's name: what is not a letter, a digit, `.` or `-`
/// becomes `-`.
fn default_id(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' })
        .collect()
}

/// The width and height of a PNG, from its header.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let word =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((word(16), word(20)))
}

/// What is wrong with the `[metadata]` of a manifest, in every layer, for every target.
pub fn problems(manifest: &impl MetadataSource, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut layers: Vec<(String, &MetadataLayer)> = Vec::new();
    if let Some(base) = manifest.root_metadata() {
        layers.push(("[metadata]".to_string(), base));
    }
    for (name, own) in manifest.all_bin_metadata() {
        layers.push((format!("[bin.{name}.metadata]"), own));
    }
    for (name, own) in manifest.all_example_metadata() {
        layers.push((format!("[example.{name}.metadata]"), own));
    }
    let mut all: Vec<(String, &MetadataLayer)> = Vec::new();
    for (where_, layer) in layers {
        for (section, inner) in layer.sections() {
            let Some(inner) = inner else { continue };
            let here = format!("{}.{section}]", where_.trim_end_matches(']'));
            for (nested, deeper) in inner.sections() {
                if deeper.is_some() {
                    out.push(format!("`{here}` cannot have a section `{nested}` of its own"));
                }
            }
            all.push((here, inner));
        }
        all.push((where_, layer));
    }
    for (where_, layer) in &all {
        if let Some(icon) = &layer.icon {
            let path = root.join(icon);
            let header = || -> std::io::Result<Vec<u8>> {
                use std::io::Read as _;
                let mut bytes = Vec::with_capacity(24);
                std::fs::File::open(&path)?.take(24).read_to_end(&mut bytes)?;
                Ok(bytes)
            };
            match header() {
                Err(e) => out.push(format!("the icon `{}` in `{where_}` cannot be read: {e}", icon.display())),
                Ok(bytes) => match png_size(&bytes) {
                    None => out.push(format!("the icon `{}` in `{where_}` is not a PNG file", icon.display())),
                    Some((w, h)) if w != h => {
                        out.push(format!("the icon `{}` in `{where_}` is {w}x{h} pixels; an icon is square", icon.display()))
                    }
                    Some((w, _)) if w < 256 => out.push(format!(
                        "the icon `{}` in `{where_}` is {w}x{w} pixels; an icon needs at least 256 (1024 is best)",
                        icon.display()
                    )),
                    Some(_) => {}
                },
            }
        }
        if let Some(id) = &layer.id
            && (id.is_empty()
                || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        {
            out.push(format!(
                "the id `{id}` in `{where_}` may only have letters, digits, `.` and `-`"
            ));
        }
        if let Some(organization) = &layer.organization
            && (organization.trim().is_empty()
                || organization.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)))
        {
            out.push(format!(
                "the organization `{organization}` in `{where_}` names a folder: it cannot be empty or have \\ / : * ? \" < > |"
            ));
        }
        for resource in layer.resources.iter().flatten() {
            if !root.join(resource).exists() {
                out.push(format!(
                    "the resource `{}` in `{where_}` does not exist",
                    resource.display()
                ));
            }
        }
        // an id that only Android gets is a Java package
        if where_.ends_with(".android]")
            && let Some(problem) = layer.id.as_deref().and_then(java_package_problem)
        {
            out.push(format!("{problem} (it is `{where_}` that has this one)"));
        }
        if let Some(version) = &layer.min_os
            && (version.split('.').count() > 3
                || version.split('.').any(|part| part.parse::<u32>().is_err()))
        {
            out.push(format!(
                "`min_os = \"{version}\"` in `{where_}` is not a version of iOS, such as `16.0`"
            ));
        }
        if let Some(team) = &layer.team
            && (team.len() != 10
                || !team.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
        {
            out.push(format!(
                "the team `{team}` in `{where_}` is not a team's identifier: ten capital letters and digits, as Apple's \
                 developer site shows under Membership"
            ));
        }
        for (key, list_is_empty) in [
            ("orientations", layer.orientations.as_ref().is_some_and(|l| l.is_empty())),
            ("device_family", layer.device_family.as_ref().is_some_and(|l| l.is_empty())),
        ] {
            if list_is_empty {
                out.push(format!("`{key}` in `{where_}` is empty: leave it out for all of them"));
            }
        }
        for permission in layer.permissions.iter().flatten() {
            if permission.is_empty()
                || !permission.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
            {
                out.push(format!(
                    "the permission `{permission}` in `{where_}` is not a permission's name, such as `android.permission.INTERNET`"
                ));
            }
        }
        for name in layer.meta_data.iter().flat_map(|values| values.keys()) {
            if name.is_empty()
                || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
            {
                out.push(format!(
                    "`{name}` under `meta_data` in `{where_}` is not a name, such as `com.google.android.gms.ads.APPLICATION_ID`"
                ));
            }
        }
        if let (Some(min), Some(made_for)) = (layer.min_sdk, layer.target_sdk)
            && min > made_for
        {
            out.push(format!("`min_sdk = {min}` in `{where_}` is above `target_sdk = {made_for}`"));
        }
        for (key, file) in [
            ("plist", &layer.plist),
            ("entitlements", &layer.entitlements),
            ("manifest", &layer.manifest),
        ] {
            if let Some(file) = file
                && !root.join(file).is_file()
            {
                out.push(format!(
                    "the file `{}` (`{key}` in `{where_}`) does not exist",
                    file.display()
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Deserialize)]
    struct TestPkg {
        name: String,
        #[serde(default)]
        version: Option<String>,
    }

    #[derive(Default, Deserialize)]
    struct TestBin {
        #[serde(default)]
        #[allow(dead_code)]
        package: Option<String>,
        #[serde(default)]
        metadata: Option<MetadataLayer>,
    }

    #[derive(Deserialize)]
    struct TestManifest {
        package: TestPkg,
        #[serde(default)]
        metadata: Option<MetadataLayer>,
        #[serde(default)]
        bin: BTreeMap<String, TestBin>,
        #[serde(default)]
        example: BTreeMap<String, TestBin>,
    }

    impl MetadataSource for TestManifest {
        fn package_name(&self) -> &str {
            &self.package.name
        }
        fn package_version(&self) -> Option<&str> {
            self.package.version.as_deref()
        }
        fn root_metadata(&self) -> Option<&MetadataLayer> {
            self.metadata.as_ref()
        }
        fn bin_metadata(&self, bin_name: &str) -> Option<&MetadataLayer> {
            self.bin.get(bin_name).and_then(|b| b.metadata.as_ref())
        }
        fn all_bin_metadata(&self) -> Vec<(&str, &MetadataLayer)> {
            self.bin
                .iter()
                .filter_map(|(k, b)| b.metadata.as_ref().map(|m| (k.as_str(), m)))
                .collect()
        }
        fn example_metadata(&self, example: &str) -> Option<&MetadataLayer> {
            self.example.get(example).and_then(|e| e.metadata.as_ref())
        }
        fn all_example_metadata(&self) -> Vec<(&str, &MetadataLayer)> {
            self.example
                .iter()
                .filter_map(|(k, e)| e.metadata.as_ref().map(|m| (k.as_str(), m)))
                .collect()
        }
    }

    fn manifest(text: &str) -> TestManifest {
        toml::from_str(text).unwrap()
    }

    const LAYERED: &str = r#"
[package]
name = "game"
version = "1.2.3-beta"

[metadata]
name = "The Game"
icon = "icon.png"
categories = ["Game"]

[metadata.desktop]
description = "on a desktop"

[metadata.windows]
windows_subsystem = "gui"
name = "The Game for Windows"

[metadata.emscripten]
icon = "web.png"

[bin.editor]
package = "editor"

[bin.editor.metadata]
name = "Editor"
categories = ["Development"]

[bin.editor.metadata.macos]
id = "dev.example.editor"
"#;

    #[test]
    fn layers_apply_from_the_least_specific() {
        let m = manifest(LAYERED);
        let root = Path::new("/p");
        let mac = resolve(&m, root, "game", MetadataTarget::MacOs);
        assert_eq!(mac.name, "The Game");
        assert_eq!(mac.id, "game");
        assert_eq!(mac.version, "1.2.3-beta");
        assert_eq!(mac.version_numbers(), [1, 2, 3, 0]);
        assert_eq!(mac.description.as_deref(), Some("on a desktop"));
        assert_eq!(mac.icon.as_deref(), Some(Path::new("/p/icon.png")));
        assert_eq!(mac.windows_subsystem, Subsystem::Console);

        let windows = resolve(&m, root, "game", MetadataTarget::Windows);
        assert_eq!(windows.name, "The Game for Windows");
        assert_eq!(windows.windows_subsystem, Subsystem::Gui);

        // the browser takes neither the desktop's section nor an operating system's
        let web = resolve(&m, root, "game", MetadataTarget::Emscripten);
        assert_eq!(web.description, None);
        assert_eq!(web.icon.as_deref(), Some(Path::new("/p/web.png")));
        assert_eq!(web.name, "The Game");
    }

    #[test]
    fn a_program_has_its_own_layers_on_top() {
        let m = manifest(LAYERED);
        let linux = resolve(&m, Path::new("/p"), "editor", MetadataTarget::Linux);
        assert_eq!(linux.name, "Editor");
        assert_eq!(linux.categories, ["Development"]);
        assert_eq!(linux.id, "editor");
        assert_eq!(linux.icon.as_deref(), Some(Path::new("/p/icon.png")));
        let mac = resolve(&m, Path::new("/p"), "editor", MetadataTarget::MacOs);
        assert_eq!(mac.id, "dev.example.editor");
        // the Windows name of the base layer is below the program's own name
        let windows = resolve(&m, Path::new("/p"), "editor", MetadataTarget::Windows);
        assert_eq!(windows.name, "Editor");
        assert_eq!(windows.windows_subsystem, Subsystem::Gui);
    }

    #[test]
    fn an_example_has_its_own_layers_on_top() {
        let m = manifest(&format!(
            "{LAYERED}\n[example.demo.metadata]\nname = \"Demo\"\n[example.demo.metadata.emscripten]\nicon = \"demo.png\"\n"
        ));
        let web = resolve_example(&m, Path::new("/p"), "demo", MetadataTarget::Emscripten);
        assert_eq!(web.name, "Demo");
        // an app beside the package's, under its id
        assert_eq!(web.id, "game.demo");
        assert_eq!(web.icon.as_deref(), Some(Path::new("/p/demo.png")));
        // the base layers are below it, and a program of the same name is not
        let linux = resolve_example(&m, Path::new("/p"), "demo", MetadataTarget::Linux);
        assert_eq!(
            (linux.name.as_str(), linux.categories.as_slice()),
            ("Demo", ["Game".to_string()].as_slice())
        );
        let editor = resolve_example(&m, Path::new("/p"), "editor", MetadataTarget::Linux);
        assert_eq!(editor.name, "The Game");
    }

    #[test]
    fn an_example_is_an_app_under_the_package_id() {
        // without `[metadata]`, under the id made from the package's name
        let m = manifest("[package]\nname = \"my_engine\"\n");
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/cube", MetadataTarget::Ios).id,
            "my-engine.cube"
        );
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/2d", MetadataTarget::Android).id,
            "com.example.my_engine.a2d"
        );
        // under the package's own id, for the target
        let m = manifest(
            "[package]\nname = \"engine\"\n[metadata]\nid = \"dev.example.engine\"\n\
             [metadata.android]\nid = \"dev.example.engine_app\"\n\
             [example.cube.metadata.ios]\nid = \"dev.example.cube\"\n",
        );
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/2d", MetadataTarget::MacOs).id,
            "dev.example.engine.2d"
        );
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/my-demo", MetadataTarget::Android).id,
            "dev.example.engine_app.my_demo"
        );
        // and an example that names its own keeps it
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/cube", MetadataTarget::Ios).id,
            "dev.example.cube"
        );
        assert_eq!(
            resolve(&m, Path::new("/p"), "examples/cube", MetadataTarget::Linux).id,
            "dev.example.engine.cube"
        );
    }

    #[test]
    fn defaults_without_metadata() {
        let m = manifest("[package]\nname = \"my_tool\"\n");
        let meta = resolve(&m, Path::new("/p"), "my_tool", MetadataTarget::Linux);
        assert_eq!(
            (meta.name.as_str(), meta.id.as_str(), meta.version.as_str()),
            ("my_tool", "my-tool", "0.0.0")
        );
        assert!(!meta.is_described());
    }

    #[test]
    fn a_phone_takes_its_own_section_and_not_the_desktops() {
        let m = manifest(
            r#"
[package]
name = "my-game"
version = "1.2.3"

[metadata]
name = "My Game"
orientations = ["landscape"]

[metadata.desktop]
description = "on a desktop"

[metadata.ios]
id = "dev.example.my-game"
min_os = "17.0"
team = "ABCDE12345"
device_family = ["iphone"]
entitlements = "ios/app.entitlements"

[metadata.android]
id = "dev.example.my_game"
min_sdk = 30
permissions = ["android.permission.INTERNET"]
"#,
        );
        let root = Path::new("/p");
        let ios = resolve(&m, root, "my-game", MetadataTarget::Ios);
        assert_eq!(
            (ios.name.as_str(), ios.id.as_str(), ios.description.as_deref()),
            ("My Game", "dev.example.my-game", None)
        );
        assert_eq!(ios.orientations, [Orientation::Landscape]);
        assert_eq!(ios.ios.min_os.as_deref(), Some("17.0"));
        assert_eq!(ios.ios.team.as_deref(), Some("ABCDE12345"));
        assert_eq!(ios.ios.device_family, [DeviceFamily::Iphone]);
        assert_eq!(ios.ios.entitlements.as_deref(), Some(Path::new("/p/ios/app.entitlements")));
        assert_eq!(ios.android, AndroidMetadata::default());
        let android = resolve(&m, root, "my-game", MetadataTarget::Android);
        assert_eq!(android.id, "dev.example.my_game");
        assert_eq!((android.android.min_sdk, android.android.target_sdk), (Some(30), None));
        assert_eq!(android.android.permissions, ["android.permission.INTERNET"]);
        assert_eq!(android.version_code(), 10203);
        assert_eq!(Orientation::android_name(&android.orientations), "userLandscape");
        assert_eq!(minimum_system(&m, MetadataTarget::Ios).as_deref(), Some("17.0"));
        assert_eq!(minimum_system(&m, MetadataTarget::Android).as_deref(), Some("30"));
        assert_eq!(minimum_system(&m, MetadataTarget::MacOs), None);
        // the desktop's id is the program's name still
        assert_eq!(resolve(&m, root, "my-game", MetadataTarget::Linux).id, "my-game");
    }

    #[test]
    fn an_android_app_is_known_by_a_java_package() {
        let m = manifest("[package]\nname = \"my-tool 2\"\n");
        let meta = resolve(&m, Path::new("/p"), "my-tool 2", MetadataTarget::Android);
        assert_eq!(meta.id, "com.example.my_tool_2");
        assert_eq!(java_package_problem(&meta.id), None);
        assert_eq!(meta.version_code(), 1);
        assert_eq!(default_android_id("3d"), "com.example.a3d");
        assert!(java_package_problem("my-tool").is_some());
        assert!(java_package_problem("dev.example.my-tool").is_some());
        assert!(java_package_problem("dev.1x.tool").is_some());
        assert_eq!(java_package_problem("dev.example.tool_2"), None);
        assert_eq!(Orientation::android_name(&[]), "fullUser");
        assert_eq!(Orientation::android_name(&[Orientation::Portrait]), "portrait");
        assert_eq!(
            Orientation::android_name(&[Orientation::Portrait, Orientation::PortraitUpsideDown]),
            "userPortrait"
        );
        assert_eq!(Orientation::android_name(&[Orientation::LandscapeRight]), "reverseLandscape");
        assert_eq!(
            Orientation::android_name(&[Orientation::Portrait, Orientation::Landscape]),
            "user"
        );
    }

    #[test]
    fn png_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(512u32.to_be_bytes());
        png.extend(256u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((512, 256)));
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn problems_are_found_in_every_layer() {
        let dir = std::env::temp_dir().join(format!("ebe-metadata-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(64u32.to_be_bytes());
        png.extend(64u32.to_be_bytes());
        std::fs::write(dir.join("small.png"), &png).unwrap();
        std::fs::write(dir.join("text.png"), "not an image").unwrap();
        let m = manifest(
            "[package]\nname = \"g\"\n[metadata]\nicon = \"small.png\"\nid = \"has space\"\n\
             [metadata.windows]\nicon = \"text.png\"\n[metadata.windows.macos]\n\
             [bin.g.metadata.linux]\nicon = \"gone.png\"\nresources = [\"nowhere\"]\n\
             [example.e.metadata]\nicon = \"lost.png\"\n",
        );
        let found = problems(&m, &dir);
        let has =
            |text: &str| assert!(found.iter().any(|p| p.contains(text)), "{text} in {found:#?}");
        has("the icon `small.png` in `[metadata]` is 64x64 pixels; an icon needs at least 256");
        has("the id `has space` in `[metadata]`");
        has("the icon `text.png` in `[metadata.windows]` is not a PNG file");
        has("`[metadata.windows]` cannot have a section `macos` of its own");
        has("the icon `gone.png` in `[bin.g.metadata.linux]` cannot be read");
        has("the resource `nowhere` in `[bin.g.metadata.linux]` does not exist");
        has("the icon `lost.png` in `[example.e.metadata]` cannot be read");
        let m = manifest(
            "[package]\nname = \"g\"\n[metadata.ios]\nmin_os = \"sixteen\"\nteam = \"me\"\nplist = \"gone.plist\"\n\
             orientations = []\n[metadata.android]\nid = \"my-app\"\nmin_sdk = 34\ntarget_sdk = 30\n\
             permissions = [\"use the camera\"]\n",
        );
        let found = problems(&m, &dir);
        let has =
            |text: &str| assert!(found.iter().any(|p| p.contains(text)), "{text} in {found:#?}");
        has("`min_os = \"sixteen\"` in `[metadata.ios]` is not a version of iOS");
        has("the team `me` in `[metadata.ios]` is not a team's identifier");
        has("the file `gone.plist` (`plist` in `[metadata.ios]`) does not exist");
        has("`orientations` in `[metadata.ios]` is empty");
        has("the id `my-app` cannot name an Android app");
        has("`min_sdk = 34` in `[metadata.android]` is above `target_sdk = 30`");
        has("the permission `use the camera` in `[metadata.android]`");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
