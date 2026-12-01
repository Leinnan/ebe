//! `[metadata]` in `ebe.toml`: what a program is called and looks like to the system it
//! runs on, layered by target and by program.
//!
//! The layers, from the least to the most specific: `[metadata]`, `[metadata.desktop]`,
//! `[metadata.<os>]`, then the same three under `[bin.<name>.metadata]`. A browser build
//! takes neither `desktop` nor an operating system's section, but `emscripten`. A field set
//! in a more specific layer replaces the one below; lists replace too, they are not joined.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Minimal view of a project manifest required for metadata resolution and bundling.
pub trait MetadataSource {
    fn package_name(&self) -> &str;
    fn package_version(&self) -> Option<&str>;
    fn root_metadata(&self) -> Option<&MetadataLayer>;
    fn bin_metadata(&self, bin_name: &str) -> Option<&MetadataLayer>;
    fn all_bin_metadata(&self) -> Vec<(&str, &MetadataLayer)>;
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
    /// A square PNG of at least 256 pixels, relative to `ebe.toml`.
    pub icon: Option<PathBuf>,
    /// The categories of a Linux desktop entry, such as `Game` or `Utility`.
    pub categories: Option<Vec<String>>,
    /// Files and directories `ebe bundle` copies beside the program, relative to `ebe.toml`.
    pub resources: Option<Vec<PathBuf>>,
    /// `gui` for a program with windows of its own, which Windows starts without a console.
    pub windows_subsystem: Option<Subsystem>,
    pub desktop: Option<Box<MetadataLayer>>,
    pub macos: Option<Box<MetadataLayer>>,
    pub linux: Option<Box<MetadataLayer>>,
    pub windows: Option<Box<MetadataLayer>>,
    pub emscripten: Option<Box<MetadataLayer>>,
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
}

impl MetadataTarget {
    /// What this build is for, given whether the target is WebAssembly/Emscripten.
    pub fn for_target(is_wasm: bool) -> MetadataTarget {
        if is_wasm {
            MetadataTarget::Emscripten
        } else if cfg!(target_os = "macos") {
            MetadataTarget::MacOs
        } else if cfg!(windows) {
            MetadataTarget::Windows
        } else {
            MetadataTarget::Linux
        }
    }

    pub const ALL: [MetadataTarget; 4] =
        [MetadataTarget::MacOs, MetadataTarget::Linux, MetadataTarget::Windows, MetadataTarget::Emscripten];
}

/// The metadata of one program for one target, every layer applied and defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub name: String,
    pub id: String,
    pub version: String,
    pub description: Option<String>,
    pub copyright: Option<String>,
    /// Where the icon is.
    pub icon: Option<PathBuf>,
    pub categories: Vec<String>,
    pub resources: Vec<PathBuf>,
    pub windows_subsystem: Subsystem,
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
}

impl MetadataLayer {
    /// The layers below this one that apply to `target`, least specific first.
    fn for_target(&self, target: MetadataTarget) -> Vec<&MetadataLayer> {
        let mut out = vec![self];
        let os = match target {
            MetadataTarget::Emscripten => return out.into_iter().chain(self.emscripten.as_deref()).collect(),
            MetadataTarget::MacOs => self.macos.as_deref(),
            MetadataTarget::Linux => self.linux.as_deref(),
            MetadataTarget::Windows => self.windows.as_deref(),
        };
        out.extend(self.desktop.as_deref());
        out.extend(os);
        out
    }

    fn sections(&self) -> [(&'static str, Option<&MetadataLayer>); 5] {
        [
            ("desktop", self.desktop.as_deref()),
            ("macos", self.macos.as_deref()),
            ("linux", self.linux.as_deref()),
            ("windows", self.windows.as_deref()),
            ("emscripten", self.emscripten.as_deref()),
        ]
    }
}

/// The metadata of `bin_name` for `target`. Paths are made absolute against `root`.
pub fn resolve(manifest: &impl MetadataSource, root: &Path, bin_name: &str, target: MetadataTarget) -> Metadata {
    let mut layers: Vec<&MetadataLayer> = Vec::new();
    if let Some(base) = manifest.root_metadata() {
        layers.extend(base.for_target(target));
    }
    if let Some(own) = manifest.bin_metadata(bin_name) {
        layers.extend(own.for_target(target));
    }
    let last = |field: fn(&MetadataLayer) -> Option<&String>| layers.iter().rev().find_map(|l| field(l)).cloned();
    let name = last(|l| l.name.as_ref()).unwrap_or_else(|| bin_name.to_string());
    let id = last(|l| l.id.as_ref()).unwrap_or_else(|| default_id(bin_name));
    let version = last(|l| l.version.as_ref())
        .or_else(|| manifest.package_version().map(str::to_string))
        .unwrap_or_else(|| "0.0.0".to_string());
    Metadata {
        name,
        id,
        version,
        description: last(|l| l.description.as_ref()),
        copyright: last(|l| l.copyright.as_ref()),
        icon: layers.iter().rev().find_map(|l| l.icon.as_ref()).map(|p| root.join(p)),
        categories: layers.iter().rev().find_map(|l| l.categories.clone()).unwrap_or_default(),
        resources: layers.iter().rev().find_map(|l| l.resources.clone()).unwrap_or_default(),
        windows_subsystem: layers.iter().rev().find_map(|l| l.windows_subsystem).unwrap_or_default(),
    }
}

/// An identifier made from a program's name: what is not a letter, a digit, `.` or `-`
/// becomes `-`.
fn default_id(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect()
}

/// The width and height of a PNG, from its header.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let word = |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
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
            && (id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        {
            out.push(format!("the id `{id}` in `{where_}` may only have letters, digits, `.` and `-`"));
        }
        for resource in layer.resources.iter().flatten() {
            if !root.join(resource).exists() {
                out.push(format!("the resource `{}` in `{where_}` does not exist", resource.display()));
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
            self.bin.iter().filter_map(|(k, b)| b.metadata.as_ref().map(|m| (k.as_str(), m))).collect()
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
    fn defaults_without_metadata() {
        let m = manifest("[package]\nname = \"my_tool\"\n");
        let meta = resolve(&m, Path::new("/p"), "my_tool", MetadataTarget::Linux);
        assert_eq!((meta.name.as_str(), meta.id.as_str(), meta.version.as_str()), ("my_tool", "my-tool", "0.0.0"));
        assert!(!meta.is_described());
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
             [bin.g.metadata.linux]\nicon = \"gone.png\"\nresources = [\"nowhere\"]\n",
        );
        let found = problems(&m, &dir);
        let has = |text: &str| assert!(found.iter().any(|p| p.contains(text)), "{text} in {found:#?}");
        has("the icon `small.png` in `[metadata]` is 64x64 pixels; an icon needs at least 256");
        has("the id `has space` in `[metadata]`");
        has("the icon `text.png` in `[metadata.windows]` is not a PNG file");
        has("`[metadata.windows]` cannot have a section `macos` of its own");
        has("the icon `gone.png` in `[bin.g.metadata.linux]` cannot be read");
        has("the resource `nowhere` in `[bin.g.metadata.linux]` does not exist");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
