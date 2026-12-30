//! Workspace discovery: the manifest, dependencies, the embedded core library and the file
//! table.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ebe_cache::{Cache, FileRecord, FileStamp};
use ebe_sema::scope::EXAMPLES;
use ebe_sema::ty::FileId;
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};

use crate::{FileEntry, State};

/// The core library sources, embedded in the compiler binary.
static CORE: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../core");

pub const MANIFEST: &str = "ebe.toml";

/// `ebe.toml`. A table it does not know is an error, as a key is in each of its tables: a
/// misspelt `[dependecies]` used to be left out without a word, and the build then failed
/// far from it with "unknown package".
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub package: PackageSection,
    /// Packages this one imports, by import name.
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    /// `[dev-dependencies]`: packages only the examples, the tests (`_test.ebe`) and the doc
    /// tests of this package import, by import name. One may depend back on this package.
    #[serde(default, rename = "dev-dependencies")]
    pub dev_dependencies: BTreeMap<String, Dependency>,
    #[serde(default)]
    pub native: Option<Native>,
    /// Programs the project builds besides (or in place of) the one of its root package,
    /// by executable name.
    #[serde(default)]
    pub bin: BTreeMap<String, Bin>,
    /// `[example.<name>]`: settings of the example programs under `examples/`, by name.
    #[serde(default)]
    pub example: BTreeMap<String, Example>,
    /// What the programs are called and look like to the systems they run on.
    #[serde(default)]
    pub metadata: Option<crate::metadata::MetadataLayer>,
    /// The project is a library for other programs too: its root package's `#[export]`
    /// functions in a shared library.
    #[serde(default)]
    pub lib: Option<Lib>,
    /// `[features]`: optional parts of the package, by name, each with the features it turns
    /// on as well (`"other"`, or `"dependency/feature"` for one of a dependency). `default`
    /// lists those that are on unless the build says otherwise.
    #[serde(default)]
    pub features: BTreeMap<String, Vec<String>>,
    /// `[profile.<name>]`: how the builds of each profile are made (see [crate::profile]).
    #[serde(default)]
    pub profile: BTreeMap<String, crate::profile::ProfileTable>,
    /// `[inspect.rules]`: architectural boundary and complexity rules checked by `ebe inspect check`.
    #[serde(default)]
    pub inspect: Option<crate::inspect::InspectConfig>,
    /// `[openapi]`: OpenAPI 3.1 specifications imported as compile-time virtual packages.
    #[serde(default)]
    pub openapi: BTreeMap<String, OpenApiSpecConfig>,
    /// `[lints]`: the level of each warning in the project's own code, by its code. A
    /// dependency's is not read, as its warnings are never shown.
    #[serde(default)]
    pub lints: BTreeMap<String, crate::LintLevel>,
    /// `[assets]`: how the project's files are made for a release. A dependency's is not read.
    #[serde(default)]
    pub assets: Option<AssetsSection>,
}

/// `[assets]`: how the files a program loads are made ready before it runs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetsSection {
    /// The example (`examples/<cook>.ebe`) that writes them. `ebe run` and `ebe bundle` run
    /// it first, in the project's directory, with the name of the system they build for.
    pub cook: String,
}

/// `[openapi.<alias>]`: a specification imported directly into the compiler as a package.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenApiSpecConfig {
    pub path: PathBuf,
}

/// `[lib]`: what kind of library the project makes, and its name.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lib {
    /// `"dynamic"`, `"static"`, or a list such as `["dynamic", "static"]`.
    pub kind: LibKinds,
    /// What the library is called; the package's name when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// Public C header bundled with the library (for example in an `.xcframework`).
    #[serde(default)]
    pub header: Option<String>,
    /// C symbol names to keep global in a static library. When empty, all `#[export]`
    /// symbols and global symbols defined in non-core native archives are kept.
    #[serde(default)]
    pub exports: Vec<String>,
}

impl Lib {
    /// Whether `[lib]` asks for a shared library.
    pub fn has_dynamic(&self) -> bool {
        self.kind.contains(LibKind::Dynamic)
    }

    /// Whether `[lib]` asks for a static library.
    pub fn has_static(&self) -> bool {
        self.kind.contains(LibKind::Static)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum LibKinds {
    One(LibKind),
    Many(Vec<LibKind>),
}

impl LibKinds {
    pub fn contains(&self, wanted: LibKind) -> bool {
        match self {
            LibKinds::One(kind) => *kind == wanted,
            LibKinds::Many(kinds) => kinds.contains(&wanted),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, LibKinds::Many(kinds) if kinds.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibKind {
    Dynamic,
    Static,
}

/// `[bin.<name>]`: a program of the project, the `fn main` of one of its packages.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bin {
    /// The package under `src/` whose `main` the program starts at, as `tools/editor` or
    /// `tools::editor`; the root package when not given.
    #[serde(default)]
    pub package: Option<String>,
    /// What this program is called and looks like, over `[metadata]`.
    #[serde(default)]
    pub metadata: Option<crate::metadata::MetadataLayer>,
}

/// `[example.<name>]`: settings of the example `examples/<name>.ebe` or `examples/<name>/`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    /// The package inside the example's directory whose `main` the program starts at, as
    /// `mcp-counter/bridge` or `mcp-counter::bridge`, the first part being the example's
    /// directory; the example's own top package when not given.
    #[serde(default)]
    pub package: Option<String>,
    /// What this example is called and looks like, over `[metadata]`.
    #[serde(default)]
    pub metadata: Option<crate::metadata::MetadataLayer>,
    /// What the example's program links with besides the package's own `[native]`, as
    /// `[example.<name>.native.emscripten] link_args = [..]`.
    #[serde(default)]
    pub native: Option<Native>,
}

impl Example {
    /// The package, relative to `examples/`, with `/`; `""` when not given.
    pub fn package_path(&self) -> String {
        let written = self.package.as_deref().unwrap_or_default().trim();
        let written = written.strip_prefix("examples/").unwrap_or(written);
        written.replace("::", "/").trim_matches('/').to_string()
    }
}

/// A program of the project: its executable name and its package (`""` for the root one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binary {
    pub name: String,
    pub package: String,
}

impl Bin {
    /// The package, as the engine names packages: relative to `src/`, with `/`.
    pub fn package_path(&self) -> String {
        let written = self.package.as_deref().unwrap_or_default().trim();
        let written = written.strip_prefix("src/").unwrap_or(written);
        written.replace("::", "/").trim_matches('/').to_string()
    }
}

impl crate::metadata::MetadataSource for Manifest {
    fn package_name(&self) -> &str {
        &self.package.name
    }
    fn package_version(&self) -> Option<&str> {
        self.package.version.as_deref()
    }
    fn root_metadata(&self) -> Option<&crate::metadata::MetadataLayer> {
        self.metadata.as_ref()
    }
    fn bin_metadata(&self, bin_name: &str) -> Option<&crate::metadata::MetadataLayer> {
        self.bin.get(bin_name).and_then(|b| b.metadata.as_ref())
    }
    fn all_bin_metadata(&self) -> Vec<(&str, &crate::metadata::MetadataLayer)> {
        self.bin.iter().filter_map(|(k, b)| b.metadata.as_ref().map(|m| (k.as_str(), m))).collect()
    }
    fn example_metadata(&self, example: &str) -> Option<&crate::metadata::MetadataLayer> {
        self.example.get(example).and_then(|e| e.metadata.as_ref())
    }
    fn all_example_metadata(&self) -> Vec<(&str, &crate::metadata::MetadataLayer)> {
        self.example
            .iter()
            .filter_map(|(k, e)| e.metadata.as_ref().map(|m| (k.as_str(), m)))
            .collect()
    }
}

impl Manifest {
    /// Whether a browser build of the program, or of its example `example`, has threads:
    /// `threads = true` in its `[native.emscripten]`.
    pub fn web_threads(&self, example: Option<&str>) -> bool {
        let asks = |native: Option<&Native>| {
            native.and_then(|n| n.emscripten.as_deref()).is_some_and(|web| web.threads)
        };
        asks(self.native.as_ref())
            || example
                .and_then(|name| self.example.get(name))
                .is_some_and(|example| asks(example.native.as_ref()))
    }

    /// The programs `[bin]` declares, and the root package's, named after the package,
    /// when `[bin]` does not name it.
    pub fn declared_binaries(&self) -> (Vec<Binary>, Option<Binary>) {
        let declared: Vec<Binary> = self
            .bin
            .iter()
            .map(|(name, bin)| Binary { name: name.clone(), package: bin.package_path() })
            .collect();
        let implicit = (!declared.iter().any(|b| b.package.is_empty()))
            .then(|| Binary { name: self.package.name.clone(), package: String::new() });
        (declared, implicit)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageSection {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    /// What the package is for, in a sentence: shown with its documentation.
    #[serde(default)]
    pub description: Option<String>,
}

/// `name = { path = "../somewhere" }`, relative to the manifest that declares it, or
/// `name = { git = "https://..", tag = "v1" }` (or `branch`, or `rev`; the default branch
/// when none is given), with `dir` for a package that is not at the top of its repository,
/// or `name = { vendor = true }` for one of the packages that come with the compiler.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub git: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub rev: Option<String>,
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// The package of this name among those that come with the compiler (see
    /// [`crate::vendor`]).
    #[serde(default)]
    pub vendor: bool,
    /// Features of the dependency to turn on.
    #[serde(default)]
    pub features: Vec<String>,
    /// `false` leaves the dependency's `default` features off, unless another package that
    /// depends on it turns them on.
    #[serde(default = "yes", rename = "default-features")]
    pub default_features: bool,
    /// `true` leaves the dependency out of a build unless a feature that is on names it
    /// (`dep:name`, or `name/feature`).
    #[serde(default)]
    pub optional: bool,
}

fn yes() -> bool {
    true
}

/// Which features a build turns on, as `--features` and `--no-default-features` say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FeatureSelection {
    /// `name` for one of the project's own, `dependency/name` for one of a dependency's.
    pub features: Vec<String>,
    /// Leave the project's `default` features off.
    pub no_default: bool,
}

impl FeatureSelection {
    /// Whether the build asks for nothing but the defaults.
    pub fn is_default(&self) -> bool {
        self.features.is_empty() && !self.no_default
    }
}

static SELECTION: std::sync::OnceLock<FeatureSelection> = std::sync::OnceLock::new();

/// Turn on these features for every build of this process. Only the first call counts, and
/// it must come before the workspace is loaded.
pub fn select_features(selection: FeatureSelection) -> Result<(), String> {
    let now = SELECTION.get_or_init(|| selection.clone());
    if *now == selection {
        Ok(())
    } else {
        Err("this process already builds with other features".to_string())
    }
}

/// The features this process builds with.
pub fn selected_features() -> FeatureSelection {
    SELECTION.get().cloned().unwrap_or_default()
}

/// Add the active feature selection to a generated path when it differs from the defaults.
pub fn feature_directory(dir: PathBuf) -> PathBuf {
    let selection = selected_features();
    if selection.is_default() {
        return dir;
    }
    let mut fp = ebe_cache::Fingerprint::new("feature selection v1");
    fp.str(&selection.features.join(",")).str(if selection.no_default {
        "no-default"
    } else {
        "default"
    });
    dir.join(format!("features-{}", &ebe_cache::hex(&fp.finish())[..12]))
}

/// Where a dependency comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Path(PathBuf),
    Git {
        url: String,
        reference: crate::deps::GitRef,
        dir: PathBuf,
    },
    /// The vendor package with the dependency's name.
    Vendor,
}

impl Dependency {
    /// Where the dependency comes from, or what is wrong with how it says so.
    pub fn source(&self) -> Result<Source, String> {
        let refs = [&self.branch, &self.tag, &self.rev].iter().filter(|r| r.is_some()).count();
        if self.vendor {
            if self.path.is_some() || self.git.is_some() {
                return Err("a `vendor = true` dependency comes with the compiler, without a `path` or `git`".to_string());
            }
            if refs > 0 || self.dir.is_some() {
                return Err(
                    "`branch`, `tag`, `rev` and `dir` are for a `git` dependency".to_string()
                );
            }
            return Ok(Source::Vendor);
        }
        match (&self.path, &self.git) {
            (Some(_), Some(_)) => {
                Err("a dependency comes from a `path` or from `git`, not both".to_string())
            }
            (None, None) => {
                Err("a dependency needs a `path`, a `git` address or `vendor = true`".to_string())
            }
            (Some(path), None) => {
                if refs > 0 || self.dir.is_some() {
                    return Err(
                        "`branch`, `tag`, `rev` and `dir` are for a `git` dependency".to_string()
                    );
                }
                Ok(Source::Path(path.clone()))
            }
            (None, Some(url)) => {
                let reference = crate::deps::GitRef::select(
                    self.branch.as_deref(),
                    self.tag.as_deref(),
                    self.rev.as_deref(),
                )?;
                let dir = self.dir.clone().unwrap_or_default();
                crate::deps::validate_git_dir(&dir)?;
                Ok(Source::Git { url: url.clone(), reference, dir })
            }
        }
    }
}

/// The `[native]` section: C sources built and linked with the package. `[native.macos]`,
/// `[native.linux]`, `[native.windows]`, `[native.ios]` and `[native.android]` add to it in
/// a build for that system, `[native.desktop]` for the first three, `[native.apple]` for
/// macOS and iOS, and `[native.emscripten]` in a build for the browser
/// (`--target wasm32-emscripten`), which takes none of the others.
pub use ebe_cache::{file_stamp, stamp_metadata};
pub use ebe_native::Native;

/// A package the project depends on, directly or through another dependency.
#[derive(Debug, Clone)]
pub struct ResolvedDep {
    pub name: String,
    /// Canonical directory that holds the dependency's `ebe.toml`.
    pub root: PathBuf,
    pub manifest: Manifest,
}

/// A dev-dependency of the project, found but not part of a build yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevDep {
    pub name: String,
    /// Canonical directory that holds the dependency's `ebe.toml`.
    pub root: PathBuf,
    /// The dev-dependency is the project itself: its import name is the root package.
    pub is_project: bool,
}

type Stamp = Option<FileStamp>;

fn stamp(path: &Path) -> Stamp {
    file_stamp(path).ok()
}

/// The project's manifest and the dependency graph resolved from it.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub manifest: Manifest,
    /// Every dependency, direct or transitive, by import name.
    pub deps: BTreeMap<String, ResolvedDep>,
    /// The project's `[dev-dependencies]`, by import name, where they were found. Those that
    /// are other packages are in `deps` too, with what they depend on.
    pub dev_deps: BTreeMap<String, DevDep>,
    /// The dependencies that depend on the project back (through a dev-dependency, such as
    /// imgui_sdl3 for imgui): they name the project's packages by its name.
    pub names_project: BTreeSet<String>,
    /// The project this one is a copy of, which its manifests may point at as the project
    /// itself: `ebe test --doc` builds a project's examples in `.ebe/doctest`.
    copy_of: Option<PathBuf>,
    /// Problems found while resolving, each with the manifest it belongs to.
    pub errors: Vec<(PathBuf, String)>,
    stamps: Vec<(PathBuf, Stamp)>,
    /// Each dependency's directory as its manifest names it, with the directory that was
    /// found there: one that is reached through a symbolic link is another package once the
    /// link names another directory, with no manifest touched.
    links: Vec<(PathBuf, PathBuf)>,
    /// Where the core library's sources are written out: one copy for each compiler build,
    /// in its directory under `.ebe/builds`.
    pub core: PathBuf,
    /// The features of the project (under `""`) and of each dependency that has any: those
    /// declared and those turned on.
    pub features: BTreeMap<String, ebe_sema::cfg::Features>,
    /// Where `vendor = true` dependencies were looked for, once one asked.
    pub vendor: Option<Result<crate::vendor::VendorRoot, String>>,
}

/// Names a dependency cannot have: they are roots of logical paths.
const RESERVED: &[&str] = &["core", "src", "examples"];

fn is_feature_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Check that the features named by the feature-driven `[native]` tables, in `[native]` or
/// in any of its target sections, are declared in the same manifest.
fn check_native_feature_config(
    native: &Option<Native>,
    manifest: &Manifest,
    path: &Path,
    errors: &mut Vec<(PathBuf, String)>,
) {
    fn visit(
        native: &Native,
        manifest: &Manifest,
        path: &Path,
        errors: &mut Vec<(PathBuf, String)>,
    ) {
        for (what, table) in [
            ("defines", &native.feature_defines),
            ("off defines", &native.feature_defines_off),
            ("frameworks", &native.feature_frameworks),
        ] {
            for feature in table.keys() {
                if !manifest.features.contains_key(feature) {
                    errors.push((
                        path.to_path_buf(),
                        format!("`[native]` adds {what} for feature `{feature}`, but `[features]` does not declare it"),
                    ));
                }
            }
        }
        for section in [
            &native.macos,
            &native.linux,
            &native.windows,
            &native.desktop,
            &native.emscripten,
            &native.apple,
            &native.ios,
            &native.android,
        ]
        .into_iter()
        .flatten()
        {
            visit(section, manifest, path, errors);
        }
    }
    if let Some(native) = native {
        visit(native, manifest, path, errors);
    }
}

impl Workspace {
    /// The environment variables the packages say their native builds read (`[native.cargo]
    /// env`), each once.
    pub fn declared_env(&self) -> Vec<String> {
        let natives = std::iter::once(&self.manifest.native)
            .chain(self.deps.values().map(|dep| &dep.manifest.native));
        let names: BTreeSet<&String> = natives
            .flatten()
            .filter_map(|native| native.cargo.as_ref())
            .flat_map(|cargo| &cargo.env)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// Read the project's manifest and resolve its dependencies. Fails only when the
    /// project's own manifest cannot be read; dependency problems are collected in `errors`.
    pub fn load(root: &Path) -> Result<Workspace, String> {
        Workspace::load_with(root, None)
    }

    /// [`Workspace::load`] for an editor, which is there to help put right a manifest that
    /// cannot be read: a project of the directory's name with nothing declared, and what is
    /// wrong with the manifest in `errors`. It is the state [`Workspace::reload`] leaves
    /// when a manifest breaks while it is watched, and the manifest brings it out of it.
    pub fn load_tolerant(root: &Path) -> Result<Workspace, String> {
        let error = match Workspace::load(root) {
            Ok(ws) => return Ok(ws),
            Err(error) => error,
        };
        let manifest_path = root.join(MANIFEST);
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| is_identifier(name))
            .unwrap_or("project");
        let manifest = parse_manifest(
            &manifest_path,
            &format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\n"),
        )?;
        Ok(Workspace {
            manifest,
            deps: BTreeMap::new(),
            dev_deps: BTreeMap::new(),
            names_project: BTreeSet::new(),
            copy_of: None,
            errors: vec![(manifest_path.clone(), error)],
            stamps: vec![(manifest_path.clone(), stamp(&manifest_path))],
            links: Vec::new(),
            core: root.join(".ebe").join("core"),
            features: BTreeMap::new(),
            vendor: None,
        })
    }

    /// [`Workspace::load`], with where the vendor packages are given when `vendor` is set.
    fn load_with(
        root: &Path,
        vendor: Option<Result<crate::vendor::VendorRoot, String>>,
    ) -> Result<Workspace, String> {
        let manifest_path = root.join(MANIFEST);
        let stamps = vec![(manifest_path.clone(), stamp(&manifest_path))];
        let manifest = read_manifest(root)?;
        let core = root.join(".ebe").join("core");
        let mut ws = Workspace {
            manifest,
            deps: BTreeMap::new(),
            dev_deps: BTreeMap::new(),
            names_project: BTreeSet::new(),
            copy_of: None,
            errors: Vec::new(),
            stamps,
            links: Vec::new(),
            core,
            features: BTreeMap::new(),
            vendor,
        };
        let manifest = ws.manifest.clone();
        // dependencies are told apart by canonical directory, the project's too
        let project = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        if project.ends_with(Path::new(".ebe").join("doctest")) {
            ws.copy_of = project.parent().and_then(Path::parent).map(Path::to_path_buf);
        }
        ws.visit(&project, root, &manifest, &mut Vec::new(), false);
        ws.find_dev_deps(&project, root, &manifest);
        ws.resolve_features(root, &selected_features());
        for problem in crate::profile::problems(&ws.manifest, ws.deps.keys().map(String::as_str)) {
            ws.errors.push((manifest_path.clone(), problem));
        }
        for problem in crate::lints::problems(&ws.manifest.lints) {
            ws.errors.push((manifest_path.clone(), problem));
        }
        Ok(ws)
    }

    /// The features of the package that owns a file: `""` for the project, a dependency's
    /// name, or `core`, which has none.
    pub fn features_of(&self, owner: &str) -> &ebe_sema::cfg::Features {
        self.features.get(owner).unwrap_or_else(|| ebe_sema::cfg::Features::none())
    }

    /// Work out which features are on: the project's defaults unless `selection` leaves them
    /// off, what it asks for, what each feature turns on in turn, and what the manifests ask
    /// of their dependencies. Problems are reported on the manifest they are in.
    fn resolve_features(&mut self, root: &Path, selection: &FeatureSelection) {
        let manifest_of = |ws: &Workspace, owner: &str| -> Option<(Manifest, PathBuf)> {
            if owner.is_empty() {
                Some((ws.manifest.clone(), root.join(MANIFEST)))
            } else {
                ws.deps.get(owner).map(|d| (d.manifest.clone(), d.root.join(MANIFEST)))
            }
        };
        let mut errors: Vec<(PathBuf, String)> = Vec::new();
        let mut enabled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        // (owner, feature, who asked)
        let mut work: Vec<(String, String, PathBuf)> = Vec::new();
        // the packages the build is made of: the project, and what it reaches through
        // dependencies that are not optional or that a feature turned on
        let mut reached: BTreeSet<String> = BTreeSet::new();
        let mut reach: Vec<String> = vec![String::new()];
        let project_manifest = root.join(MANIFEST);
        if !selection.no_default {
            work.push((String::new(), "default".to_string(), project_manifest.clone()));
        }
        // the dev-dependencies join too, for the examples and tests, with what they ask for
        for (name, spec) in &self.manifest.dev_dependencies {
            if self.dev_deps.get(name).is_some_and(|d| !d.is_project) {
                reach.push(name.clone());
                if spec.default_features {
                    work.push((name.clone(), "default".to_string(), project_manifest.clone()));
                }
                for f in &spec.features {
                    work.push((name.clone(), f.clone(), project_manifest.clone()));
                }
            }
        }
        // a dependency that depends on the project back names it by the project's name
        let project_name = self.manifest.package.name.clone();
        let names_project = self.names_project.clone();
        let owner_of = |by: &str, dep: &str| -> String {
            if dep == project_name && names_project.contains(by) {
                String::new()
            } else {
                dep.to_string()
            }
        };
        for asked in &selection.features {
            match asked.split_once('/') {
                Some((dep, name)) => {
                    // as in a manifest, a feature of an optional dependency turns it on
                    if self.manifest.dependencies.get(dep).is_some_and(|spec| spec.optional) {
                        reach.push(dep.to_string());
                    }
                    work.push((dep.to_string(), name.to_string(), project_manifest.clone()))
                }
                None => work.push((String::new(), asked.clone(), project_manifest.clone())),
            }
        }
        let owners: Vec<String> =
            std::iter::once(String::new()).chain(self.deps.keys().cloned()).collect();
        for owner in &owners {
            let Some((manifest, path)) = manifest_of(self, owner) else { continue };
            check_native_feature_config(&manifest.native, &manifest, &path, &mut errors);
            for (name, list) in &manifest.features {
                if !is_feature_name(name) {
                    errors.push((
                        path.clone(),
                        format!("feature name `{name}` must be letters, digits, `_` and `-`"),
                    ));
                }
                for item in list {
                    if let Some(dep) = item.strip_prefix("dep:") {
                        match manifest.dependencies.get(dep) {
                            Some(spec) if spec.optional => {}
                            Some(_) => errors.push((
                                path.clone(),
                                format!("feature `{name}` turns on `{item}`, but the dependency `{dep}` is not `optional`: it is always part of the build"),
                            )),
                            None => errors.push((path.clone(), format!("feature `{name}` turns on `{item}`, but `{dep}` is not a dependency of this package"))),
                        }
                        continue;
                    }
                    let known = match item.split_once('/') {
                        Some((dep, _)) => manifest.dependencies.contains_key(dep),
                        None => manifest.features.contains_key(item),
                    };
                    if !known {
                        errors.push((
                            path.clone(),
                            format!("feature `{name}` turns on `{item}`, which is not a feature of this package or of one of its dependencies"),
                        ));
                    }
                }
            }
        }
        loop {
            // a package that joins the build brings its dependencies, and asks them for
            // their features
            if let Some(owner) = reach.pop() {
                if !reached.insert(owner.clone()) {
                    continue;
                }
                let Some((manifest, path)) = manifest_of(self, &owner) else { continue };
                for (dep, spec) in &manifest.dependencies {
                    if spec.optional {
                        continue;
                    }
                    let dep = owner_of(&owner, dep);
                    reach.push(dep.clone());
                    if spec.default_features {
                        work.push((dep.clone(), "default".to_string(), path.clone()));
                    }
                    for f in &spec.features {
                        work.push((dep.clone(), f.clone(), path.clone()));
                    }
                }
                // what was asked of it before it joined
                for name in enabled.get(&owner).cloned().unwrap_or_default() {
                    for item in manifest.features.get(&name).into_iter().flatten() {
                        Self::turn_on(&owner, item, &manifest, &path, &mut work, &mut reach);
                    }
                }
                continue;
            }
            let Some((owner, name, asked_by)) = work.pop() else { break };
            let Some((manifest, path)) = manifest_of(self, &owner) else {
                // one that a manifest names and that could not be found or read has its
                // error already: that it has no features is no second one
                let declared = |manifest: &Manifest| {
                    manifest.dependencies.contains_key(&owner)
                        || manifest.dev_dependencies.contains_key(&owner)
                };
                if !(declared(&self.manifest)
                    || self.deps.values().any(|dep| declared(&dep.manifest)))
                {
                    errors.push((
                        asked_by,
                        format!("`{owner}/{name}`: `{owner}` is not a dependency"),
                    ));
                }
                continue;
            };
            if !manifest.features.contains_key(&name) {
                if name != "default" {
                    let package = if owner.is_empty() {
                        "the project".to_string()
                    } else {
                        format!("`{owner}`")
                    };
                    errors.push((asked_by, format!("{package} has no feature `{name}`")));
                }
                continue;
            }
            if !enabled.entry(owner.clone()).or_default().insert(name.clone()) {
                continue;
            }
            if !reached.contains(&owner) {
                // an optional dependency nothing turned on yet: its features wait for it
                continue;
            }
            for item in &manifest.features[&name] {
                Self::turn_on(&owner, item, &manifest, &path, &mut work, &mut reach);
            }
        }
        // an optional dependency that no feature turned on is no part of this build
        self.deps.retain(|name, _| reached.contains(name));
        let owners: Vec<String> =
            owners.into_iter().filter(|owner| reached.contains(owner)).collect();
        for owner in &owners {
            let Some((manifest, _)) = manifest_of(self, owner) else { continue };
            if manifest.features.is_empty() {
                continue;
            }
            let features = ebe_sema::cfg::Features {
                enabled: enabled.remove(owner).unwrap_or_default(),
                declared: manifest.features.keys().cloned().collect(),
            };
            self.features.insert(owner.clone(), features);
        }
        errors.sort();
        errors.dedup();
        self.errors.extend(errors);
    }

    /// What one entry of a feature that is on turns on: another feature of `owner`, a
    /// feature of a dependency (`name/feature`), or an optional dependency (`dep:name`). An
    /// optional dependency joins the build with the features `owner` asks of it.
    fn turn_on(
        owner: &str,
        item: &str,
        manifest: &Manifest,
        path: &Path,
        work: &mut Vec<(String, String, PathBuf)>,
        reach: &mut Vec<String>,
    ) {
        let (dep, feature) = match (item.strip_prefix("dep:"), item.split_once('/')) {
            (Some(dep), _) => (dep, None),
            (None, Some((dep, feature))) => (dep, Some(feature)),
            (None, None) => {
                work.push((owner.to_string(), item.to_string(), path.to_path_buf()));
                return;
            }
        };
        if let Some(spec) = manifest.dependencies.get(dep).filter(|spec| spec.optional) {
            reach.push(dep.to_string());
            if spec.default_features {
                work.push((dep.to_string(), "default".to_string(), path.to_path_buf()));
            }
            for f in &spec.features {
                work.push((dep.to_string(), f.clone(), path.to_path_buf()));
            }
        }
        if let Some(feature) = feature {
            work.push((dep.to_string(), feature.to_string(), path.to_path_buf()));
        }
    }

    /// The workspace to fall back on when the project's manifest became unreadable: the last
    /// good one, plus the error.
    fn broken(&self, root: &Path, error: String) -> Workspace {
        let manifest_path = root.join(MANIFEST);
        let mut ws = self.clone();
        ws.errors = vec![(manifest_path.clone(), error)];
        // the manifest is what brings the workspace back
        ws.links.clear();
        ws.stamps.retain(|(p, _)| *p != manifest_path);
        ws.stamps.push((manifest_path.clone(), stamp(&manifest_path)));
        ws
    }

    /// The same workspace with the core library's sources at `core`.
    pub fn with_core(mut self, core: PathBuf) -> Workspace {
        self.core = core;
        self
    }

    /// Re-read the manifests after one of them changed.
    pub fn reload(&self, root: &Path) -> Workspace {
        match Workspace::load(root) {
            Ok(ws) => ws.with_core(self.core.clone()),
            Err(e) => self.broken(root, e),
        }
    }

    /// Whether a manifest that was consulted has changed on disk.
    pub fn is_stale(&self) -> bool {
        self.stamps.iter().any(|(path, seen)| stamp(path) != *seen)
            || self
                .links
                .iter()
                .any(|(written, found)| dunce::canonicalize(written).ok().as_ref() != Some(found))
    }

    /// The canonical directory of the package that `dependency` names in the manifest in
    /// `dir`, or `None` once what is wrong with it is reported. `kind` is how the messages
    /// call it: `dependency` or `dev-dependency`.
    fn locate(
        &mut self,
        project: &Path,
        dir: &Path,
        name: &str,
        dep: &Dependency,
        kind: &str,
    ) -> Option<PathBuf> {
        let declaring = dir.join(MANIFEST);
        let lockfile = project.join(crate::deps::LOCKFILE);
        let fail = |ws: &mut Workspace, message: String| {
            ws.errors.push((declaring.clone(), message));
        };
        if !is_identifier(name) {
            fail(self, format!("{kind} name `{name}` is not a valid identifier"));
            return None;
        }
        if RESERVED.contains(&name) {
            fail(self, format!("a {kind} cannot be named `{name}`"));
            return None;
        }
        let source = match dep.source() {
            Ok(source) => source,
            Err(e) => {
                fail(self, format!("{kind} `{name}`: {e}"));
                return None;
            }
        };
        let wanted = match &source {
            Source::Path(path) => dir.join(path),
            Source::Git { url, reference, dir: inner } => {
                // the lock file says which commit, and fetching made its checkout
                if !self.stamps.iter().any(|(p, _)| *p == lockfile) {
                    self.stamps.push((lockfile.clone(), stamp(&lockfile)));
                }
                let lock = match crate::deps::Lock::read(project) {
                    Ok(lock) => lock,
                    Err(e) => {
                        fail(self, e);
                        return None;
                    }
                };
                let Some(pinned) = lock.find(name, url, reference) else {
                    fail(
                        self,
                        format!("{kind} `{name}` from `{url}` is not fetched yet; run `ebe fetch`"),
                    );
                    return None;
                };
                let checkout = crate::deps::checkout_dir(url, &pinned.commit);
                let marker = checkout.join(".ebe-checkout");
                self.stamps.push((marker.clone(), stamp(&marker)));
                if !crate::deps::is_checked_out(&checkout) {
                    fail(
                        self,
                        format!("{kind} `{name}` from `{url}` is not fetched yet; run `ebe fetch`"),
                    );
                    return None;
                }
                checkout.join(inner)
            }
            Source::Vendor => {
                let root = self.vendor.get_or_insert_with(crate::vendor::root).clone();
                match root {
                    Ok(root) => root.dir.join(name),
                    Err(e) => {
                        fail(self, format!("{kind} `{name}`: {e}"));
                        return None;
                    }
                }
            }
        };
        let Ok(target) = dunce::canonicalize(&wanted) else {
            // watch for the directory being created later
            let manifest_path = wanted.join(MANIFEST);
            self.stamps.push((manifest_path.clone(), stamp(&manifest_path)));
            let shown = match &source {
                Source::Path(path) => path.display().to_string(),
                Source::Git { dir: inner, .. } => inner.display().to_string(),
                Source::Vendor => {
                    let dir = wanted.parent().unwrap_or(&wanted).to_path_buf();
                    fail(
                        self,
                        format!(
                            "{kind} `{name}`: there is no vendor package `{name}` in `{}`",
                            dir.display()
                        ),
                    );
                    return None;
                }
            };
            fail(self, format!("{kind} `{name}`: directory `{shown}` does not exist"));
            return None;
        };
        let target_manifest = target.join(MANIFEST);
        self.stamps.push((target_manifest.clone(), stamp(&target_manifest)));
        if !self.links.iter().any(|(written, _)| *written == wanted) {
            self.links.push((wanted, target.clone()));
        }
        Some(target)
    }

    /// The hint for one package name found in two directories.
    fn two_directories(&self, name: &str, one: &Path, other: &Path) -> String {
        let vendored = |p: &Path| matches!(&self.vendor, Some(Ok(v)) if p.starts_with(&v.dir));
        let hint = if vendored(one) || vendored(other) {
            "; one is the vendor package that comes with the compiler: depend on it with \
             `vendor = true` everywhere, or on the other copy by `path` everywhere"
        } else {
            ""
        };
        format!(
            "`{name}` resolves to two different directories: `{}` and `{}`{hint}",
            one.display(),
            other.display()
        )
    }

    /// Find the project's `[dev-dependencies]` and check them: each names a package, the
    /// same one as a dependency of the same name, or the project itself.
    fn find_dev_deps(&mut self, project: &Path, dir: &Path, manifest: &Manifest) {
        let declaring = dir.join(MANIFEST);
        for (name, dep) in &manifest.dev_dependencies {
            let fail = |ws: &mut Workspace, message: String| {
                ws.errors.push((declaring.clone(), message));
            };
            if dep.optional {
                fail(
                    self,
                    format!(
                        "dev-dependency `{name}` cannot be `optional`: only examples and tests use it"
                    ),
                );
                continue;
            }
            let Some(target) = self.locate(project, dir, name, dep, "dev-dependency") else {
                continue;
            };
            if target == project || self.copy_of.as_ref() == Some(&target) {
                if *name != manifest.package.name {
                    fail(
                        self,
                        format!(
                            "dev-dependency `{name}` points at the project itself, package `{}`; the dependency \
                             name must match the package name",
                            manifest.package.name
                        ),
                    );
                    continue;
                }
                self.dev_deps.insert(
                    name.clone(),
                    DevDep { name: name.clone(), root: target, is_project: true },
                );
                continue;
            }
            if let Some(existing) = self.deps.get(name) {
                if existing.root != target {
                    let message = self.two_directories(name, &existing.root, &target);
                    fail(self, format!("dependency and dev-dependency {message}"));
                    continue;
                }
                self.dev_deps.insert(
                    name.clone(),
                    DevDep { name: name.clone(), root: target, is_project: false },
                );
                continue;
            }
            let dep_manifest = match read_manifest(&target) {
                Ok(m) => m,
                Err(e) => {
                    fail(self, format!("dev-dependency `{name}`: {e}"));
                    continue;
                }
            };
            if dep_manifest.package.name != *name {
                fail(
                    self,
                    format!(
                        "dev-dependency `{name}` points at package `{}`; the dependency name must match \
                         the package name",
                        dep_manifest.package.name
                    ),
                );
                continue;
            }
            let src = target.join("src");
            if !src.is_dir() {
                self.stamps.push((src.clone(), stamp(&src)));
                fail(self, format!("dev-dependency `{name}` has no `src` directory"));
                continue;
            }
            self.deps.insert(
                name.clone(),
                ResolvedDep {
                    name: name.clone(),
                    root: target.clone(),
                    manifest: dep_manifest.clone(),
                },
            );
            self.dev_deps.insert(
                name.clone(),
                DevDep { name: name.clone(), root: target.clone(), is_project: false },
            );
            // what it depends on comes with it, the project too: that edge is the project's
            // own packages
            self.visit(project, &target, &dep_manifest, &mut vec![name.clone()], true);
        }
    }

    /// Resolve what `manifest` (in `dir`) depends on, and what that depends on. Under a
    /// dev-dependency (`dev`) a dependency may be the project itself.
    fn visit(
        &mut self,
        project: &Path,
        dir: &Path,
        manifest: &Manifest,
        stack: &mut Vec<String>,
        dev: bool,
    ) {
        let declaring = dir.join(MANIFEST);
        for (name, dep) in &manifest.dependencies {
            let fail = |ws: &mut Workspace, message: String| {
                ws.errors.push((declaring.clone(), message));
            };
            let Some(target) = self.locate(project, dir, name, dep, "dependency") else { continue };
            if target == project || self.copy_of.as_ref() == Some(&target) {
                match stack.last() {
                    Some(owner) if dev && *name == self.manifest.package.name => {
                        self.names_project.insert(owner.clone());
                    }
                    _ => fail(self, format!("dependency `{name}` points at the project itself")),
                }
                continue;
            }
            if stack.contains(name) {
                let mut chain = stack.clone();
                chain.push(name.clone());
                fail(self, format!("dependency cycle: {}", chain.join(" -> ")));
                continue;
            }
            if let Some(existing) = self.deps.get(name) {
                if existing.root != target {
                    let message = self.two_directories(name, &existing.root, &target);
                    fail(self, format!("dependency {message}"));
                }
                continue;
            }
            let dep_manifest = match read_manifest(&target) {
                Ok(m) => m,
                Err(e) => {
                    fail(self, format!("dependency `{name}`: {e}"));
                    continue;
                }
            };
            if dep_manifest.package.name != *name {
                fail(
                    self,
                    format!(
                        "dependency `{name}` points at package `{}`; the dependency name must match \
                         the package name",
                        dep_manifest.package.name
                    ),
                );
                continue;
            }
            let src = target.join("src");
            if !src.is_dir() {
                self.stamps.push((src.clone(), stamp(&src)));
                fail(self, format!("dependency `{name}` has no `src` directory"));
                continue;
            }
            self.deps.insert(
                name.clone(),
                ResolvedDep {
                    name: name.clone(),
                    root: target.clone(),
                    manifest: dep_manifest.clone(),
                },
            );
            stack.push(name.clone());
            self.visit(project, &target, &dep_manifest, stack, dev);
            stack.pop();
        }
    }

    /// Logical path (`src/...`, `core/...`, `<dependency>/...`) of an absolute path.
    pub fn logical(&self, root: &Path, abs: &Path) -> Option<String> {
        let abs = dunce::canonicalize(abs).unwrap_or_else(|_| abs.to_path_buf());
        let under = |base: &Path, prefix: &str| {
            abs.strip_prefix(base).ok().map(|rel| format!("{prefix}/{}", relative_str(rel)))
        };
        if let Some(l) = under(&self.core, "core") {
            return Some(l);
        }
        if let Some(l) = under(&root.join("src"), "src") {
            return Some(l);
        }
        if let Some(l) = under(&root.join(EXAMPLES), EXAMPLES) {
            return Some(l);
        }
        self.deps.values().find_map(|dep| under(&dep.root.join("src"), &dep.name))
    }

    pub fn absolute(&self, root: &Path, logical: &str) -> PathBuf {
        let (first, rest) = logical.split_once('/').unwrap_or((logical, ""));
        // Joined part by part: `/` is no separator in a verbatim Windows path.
        let join = |base: PathBuf, rest: &str| {
            rest.split('/').filter(|p| !p.is_empty()).fold(base, |p, part| p.join(part))
        };
        if first == "core" {
            return join(self.core.clone(), rest);
        }
        match self.deps.get(first) {
            Some(dep) => join(dep.root.join("src"), rest),
            None => join(root.to_path_buf(), logical),
        }
    }

    /// Import roots the code of `owner` may name in a `use`: `None` is the project itself,
    /// `Some(name)` a dependency.
    pub fn direct_deps(&self, owner: Option<&str>) -> BTreeSet<String> {
        let manifest = match owner {
            None => Some(&self.manifest),
            Some(name) => self.deps.get(name).map(|d| &d.manifest),
        };
        // an optional dependency that is left out of this build is no name to import
        manifest
            .map(|m| {
                m.dependencies
                    .keys()
                    .filter(|name| self.deps.contains_key(*name))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Import roots that only the project's examples and test files may name: its
    /// dev-dependencies, the project itself aside.
    pub fn dev_roots(&self) -> BTreeSet<String> {
        self.dev_deps
            .values()
            .filter(|d| !d.is_project && self.deps.contains_key(&d.name))
            .map(|d| d.name.clone())
            .collect()
    }

    /// Resolution errors plus directories in `src/` that shadow a dependency or `core`.
    pub fn problems<'a>(
        &self,
        root: &Path,
        logical_paths: impl Iterator<Item = &'a String>,
    ) -> Vec<(PathBuf, String)> {
        let mut out = self.errors.clone();
        out.extend(
            crate::metadata::problems(&self.manifest, root)
                .into_iter()
                .map(|p| (root.join(MANIFEST), p)),
        );
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        // examples of one file and of a directory, by name
        let (mut single, mut dirs): (BTreeSet<&str>, BTreeSet<&str>) = Default::default();
        for path in logical_paths {
            if let Some(rest) = path.strip_prefix("examples/") {
                match rest.split_once('/') {
                    Some((dir, _)) => dirs.insert(dir),
                    None => single.insert(rest.strip_suffix(".ebe").unwrap_or(rest)),
                };
                continue;
            }
            let Some(first) = path.strip_prefix("src/").and_then(|rest| rest.split_once('/'))
            else {
                continue;
            };
            let first = first.0;
            if !seen.insert(first) {
                continue;
            }
            if first == "core" {
                out.push((
                    root.join(MANIFEST),
                    "the directory `src/core` conflicts with the core library; rename it"
                        .to_string(),
                ));
            } else if first == EXAMPLES && root.join(EXAMPLES).is_dir() {
                out.push((
                    root.join(MANIFEST),
                    "the directory `src/examples` conflicts with the package's examples in `examples/`; rename it"
                        .to_string(),
                ));
            } else if self.deps.contains_key(first) {
                out.push((
                    root.join(MANIFEST),
                    format!("the directory `src/{first}` conflicts with the dependency `{first}`"),
                ));
            }
        }
        for name in single.intersection(&dirs) {
            out.push((
                root.join(MANIFEST),
                format!("the example `{name}` is both `examples/{name}.ebe` and the directory `examples/{name}`; keep one"),
            ));
        }
        out
    }
}

fn relative_str(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

/// Nearest ancestor directory that contains `ebe.toml`.
pub fn find_root(start: &Path) -> Option<PathBuf> {
    let start = dunce::canonicalize(start).ok()?;
    let mut dir = if start.is_dir() { Some(start.as_path()) } else { start.parent() };
    while let Some(d) = dir {
        if d.join(MANIFEST).is_file() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn is_file_name(name: &str) -> bool {
    !name.as_bytes().contains(&0) && Path::new(name).file_name().is_some_and(|part| part == name)
}

pub fn read_manifest(root: &Path) -> Result<Manifest, String> {
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_manifest(&path, &text)
}

pub fn parse_manifest(path: &Path, text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|e| {
        let hint = misspelt(e.message())
            .map(|known| format!("did you mean `{known}`?\n"))
            .unwrap_or_default();
        format!("invalid {}: {e}{hint}", path.display())
    })?;
    let name = manifest.package.name.as_str();
    if !is_file_name(name) {
        return Err(format!("invalid {}: package name must be a single file name", path.display()));
    }
    let mut packages: BTreeMap<String, &str> = BTreeMap::new();
    for (bin, entry) in &manifest.bin {
        if !is_file_name(bin) {
            return Err(format!(
                "invalid {}: `[bin.{bin}]`: the name of a program must be a single file name",
                path.display()
            ));
        }
        if let Some(other) = packages.insert(entry.package_path(), bin) {
            let package = entry.package_path();
            let package = if package.is_empty() {
                "the root package".to_string()
            } else {
                format!("package `{package}`")
            };
            return Err(format!(
                "invalid {}: `[bin.{other}]` and `[bin.{bin}]` are both {package}",
                path.display()
            ));
        }
    }
    for (example, entry) in &manifest.example {
        if !is_file_name(example) {
            return Err(format!(
                "invalid {}: `[example.{example}]`: the name of an example must be a single file name",
                path.display()
            ));
        }
        let package = entry.package_path();
        if package.split('/').any(|part| part == ".." || part == ".")
            || Path::new(&package).is_absolute()
        {
            return Err(format!(
                "invalid {}: `[example.{example}]`: `package` names a package inside `examples/`, as `{example}/tools`",
                path.display()
            ));
        }
    }
    Ok(manifest)
}

/// Where in the manifest at `path` the problem `message` is, as a range of its bytes, with
/// the message to show there; `None` for one that is about the manifest as a whole, or
/// whose place cannot be told. A problem the TOML parser found is where it says (and its
/// message loses the parser's own picture of the line, which the place replaces); one with
/// a dependency is at the entry that names the dependency.
pub(crate) fn place_in_manifest(path: &Path, message: &str) -> Option<((u32, u32), String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let parsed = format!("invalid {}: TOML parse error at line ", path.display());
    if let Some(rest) = message.strip_prefix(&parsed) {
        // "7, column 2", an empty gutter, the line, the carets under it, and the message
        let mut lines = rest.splitn(5, '\n');
        let (line, column) = lines.next()?.split_once(", column ")?;
        let (line, column): (usize, usize) =
            (line.trim().parse().ok()?, column.trim().parse().ok()?);
        let carets = lines.nth(2)?.matches('^').count().max(1);
        let said = lines.next()?.trim_end();
        let start: usize =
            text.split_inclusive('\n').take(line.checked_sub(1)?).map(str::len).sum();
        let in_line = text.get(start..)?.split('\n').next()?;
        let from =
            in_line.char_indices().nth(column.checked_sub(1)?).map_or(in_line.len(), |(at, _)| at);
        let to =
            in_line.char_indices().nth(column - 1 + carets).map_or(in_line.len(), |(at, _)| at);
        return Some((
            ((start + from) as u32, (start + to) as u32),
            format!("invalid {}: {said}", path.display()),
        ));
    }
    let (table, rest) = if let Some(rest) = message.strip_prefix("dev-dependency `") {
        ("dev-dependencies", rest)
    } else if let Some(rest) = message.strip_prefix("`[lints]`: `") {
        ("lints", rest)
    } else {
        ("dependencies", message.strip_prefix("dependency `")?)
    };
    let name = rest.split_once('`')?.0;
    let mut header = "";
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let written = line.trim();
        let indent = line.len() - line.trim_start().len();
        if let Some(inner) = written.strip_prefix('[') {
            header = inner.split(']').next().unwrap_or("").trim();
            // `[dependencies.name]`
            if header.strip_prefix(table).and_then(|rest| rest.strip_prefix('.')).map(unquoted)
                == Some(name)
            {
                return Some((
                    ((start + indent) as u32, (start + indent + written.len()) as u32),
                    message.to_string(),
                ));
            }
            continue;
        }
        if header != table {
            continue;
        }
        // `name = { .. }` and `name.path = ".."`
        let key = written.split(['=', '.']).next().unwrap_or("").trim_end();
        if unquoted(key) == name && key.len() < written.len() {
            return Some((
                ((start + indent) as u32, (start + indent + key.len()) as u32),
                message.to_string(),
            ));
        }
    }
    None
}

/// A key of a TOML table without the quotes it may be written in.
fn unquoted(key: &str) -> &str {
    let key = key.trim();
    key.strip_prefix('"')
        .and_then(|k| k.strip_suffix('"'))
        .or_else(|| key.strip_prefix('\'').and_then(|k| k.strip_suffix('\'')))
        .unwrap_or(key)
}

/// The known name that an unknown table or key of a manifest is most likely meant to be,
/// from the parser's "unknown field `dependecies`, expected one of `package`, ..".
fn misspelt(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("unknown field `")?;
    let (unknown, rest) = rest.split_once('`')?;
    let known = rest.split('`').skip(1).step_by(2);
    ebe_sema::ty::closest(unknown, known)
}

/// Write the embedded core library to `target`, where the compiler reads it and editors
/// open it, and make sure that what is there is what the compiler has built in.
///
/// The files are written read-only, each beside its place and renamed into it, so that no
/// reader sees half of one. The marker file lists them with the size and the time of
/// change each had when it was last compared with the embedded bytes: a start that finds
/// every file as listed, and no other source beside them, reads none of them. Otherwise
/// every file is compared, and one that was edited, cut short or removed is written anew;
/// a source that is not the library's is removed. An edit made through an editor that went
/// to a definition in `core` is thus undone by the next compiler that starts, and reaches
/// no build.
pub fn materialise_core(target: &Path) -> Result<(), String> {
    let mut files: Vec<(PathBuf, &'static [u8])> = Vec::new();
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    fn gather(
        dir: &Dir<'static>,
        target: &Path,
        dirs: &mut BTreeSet<PathBuf>,
        files: &mut Vec<(PathBuf, &'static [u8])>,
    ) {
        for file in dir.files() {
            let ext = file.path().extension().and_then(|e| e.to_str());
            if !matches!(ext, Some("ebe" | "c" | "h")) {
                continue;
            }
            let dest = target.join(file.path());
            if let Some(parent) = dest.parent() {
                dirs.insert(parent.to_path_buf());
            }
            files.push((dest, file.contents()));
        }
        for sub in dir.dirs() {
            gather(sub, target, dirs, files);
        }
    }
    gather(&CORE, target, &mut dirs, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let fresh = !target.exists();
    let sentinel = target.join(ebe_cache::shared::CORE_VERIFIED);
    if core_is_as_listed(target, &sentinel, &files) {
        return Ok(());
    }
    // from here on the marker says nothing: a start that is cut short compares again
    let _ = ebe_cache::shared::remove_file(&sentinel);
    // The first directory takes the whole path with it; the others are made only when they
    // do not already exist, rather than repeating the walk for every nested package.
    let mut made: Option<&Path> = None;
    for dir in &dirs {
        if made.is_some_and(|parent| dir.starts_with(parent)) {
            continue;
        }
        if !dir.exists() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        made = Some(dir);
    }
    let results = crate::par::map(&files, |(dest, contents)| {
        // how the file is before it is read: one that changes after that is not as listed
        let before = core_file_state(dest);
        if before.is_none() || std::fs::read(dest).ok().as_deref() != Some(*contents) {
            ebe_cache::shared::write_read_only(dest, contents)
                .map_err(|e| format!("cannot write the core library's {}: {e}", dest.display()))?;
            return Ok(core_file_state(dest));
        }
        if before.is_some_and(|state| !state.read_only) {
            let _ = ebe_cache::shared::set_read_only(dest);
            return Ok(core_file_state(dest));
        }
        Ok(before)
    });
    let mut listed = String::from(CORE_LISTING);
    listed.push('\n');
    let mut complete = true;
    for ((dest, _), result) in files.iter().zip(results) {
        let result: Result<Option<CoreFileState>, String> = result;
        match result? {
            Some(state) => {
                listed.push_str(&format!("{} {}\n", state.listed(), relative(target, dest)))
            }
            None => complete = false,
        }
    }
    // sources that are not the library's: left by an older compiler, or put there. A
    // directory this call made holds only the files just written, so it needs no second walk.
    if !fresh {
        let expected: BTreeSet<&PathBuf> = files.iter().map(|(dest, _)| dest).collect();
        let mut existing = Vec::new();
        let mut errors = BTreeMap::new();
        collect(target, &mut existing, &mut errors);
        if let Some((path, error)) = errors.into_iter().next() {
            return Err(format!("{}: {error}", path.display()));
        }
        for path in existing {
            if !expected.contains(&path) {
                ebe_cache::shared::remove_file(&path).map_err(|e| {
                    format!(
                        "cannot remove {}, which is not a file of the core library: {e}",
                        path.display()
                    )
                })?;
            }
        }
    }
    if complete {
        // whole or not at all: another compiler may be reading it
        let _ = ebe_cache::shared::write_read_only(&sentinel, listed.as_bytes());
    }
    Ok(())
}

/// The first line of the marker file of a copy of the core library.
const CORE_LISTING: &str = "ebe core sources v3";

/// What tells a file of the core library's copy that was not touched from one that was,
/// without reading it.
#[derive(Clone, Copy)]
struct CoreFileState {
    size: u64,
    /// When its bytes were last written, and when anything about it last changed (which no
    /// program sets back, as it can the first): see [`FileStamp`].
    modified: (i64, i64),
    changed: (i64, i64),
    read_only: bool,
}

impl CoreFileState {
    /// As the marker file has it, before the file's name.
    fn listed(&self) -> String {
        format!(
            "{} {}.{} {}.{}",
            self.size, self.modified.0, self.modified.1, self.changed.0, self.changed.1
        )
    }
}

/// How the file at `path` is; `None` for what is not a regular file, a link to one
/// included, or cannot be asked.
fn core_file_state(path: &Path) -> Option<CoreFileState> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let stamp = ebe_cache::stamp_metadata(path, &meta);
    Some(CoreFileState {
        size: stamp.size,
        modified: stamp.modified,
        changed: stamp.changed,
        read_only: meta.permissions().readonly(),
    })
}

/// Whether the copy of the core library at `target` holds the embedded `files` and no other
/// source, each as the marker file lists it: of the size of the embedded one, read-only, and
/// not changed since it was compared.
fn core_is_as_listed(target: &Path, sentinel: &Path, files: &[(PathBuf, &'static [u8])]) -> bool {
    let Ok(listed) = std::fs::read_to_string(sentinel) else { return false };
    let mut lines = listed.lines();
    if lines.next() != Some(CORE_LISTING) {
        return false;
    }
    // a line for each file: what `CoreFileState::listed` gave when it was compared, and its name
    let entries: BTreeSet<&str> = lines.collect();
    if entries.len() != files.len() {
        return false;
    }
    let untouched = files.iter().all(|(dest, contents)| {
        let Some(state) = core_file_state(dest) else { return false };
        state.read_only
            && state.size == contents.len() as u64
            && entries.contains(format!("{} {}", state.listed(), relative(target, dest)).as_str())
    });
    if !untouched {
        return false;
    }
    // a source put beside them would be compiled as a part of the library
    let mut existing = Vec::new();
    let mut errors = BTreeMap::new();
    collect(target, &mut existing, &mut errors);
    let expected_ebe = files
        .iter()
        .filter(|(dest, _)| dest.extension().and_then(|e| e.to_str()) == Some("ebe"))
        .count();
    errors.is_empty() && existing.len() == expected_ebe
}

/// Whether a source file holds tests only: `shapes_test.ebe`. Such a file belongs to its
/// directory's package but never to a program.
pub fn is_test_file(logical: &str) -> bool {
    logical.ends_with("_test.ebe")
}

/// Whose test files are read. The project's own always are, so that an editor checks them;
/// those of `core` only when its tests are what is being run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TestScope {
    /// The project's tests.
    #[default]
    Project,
    /// The tests of the core library.
    Core,
    /// The examples in the core library's doc comments, as tests: a copy of the library
    /// under `.ebe/core-doctest/core` with a test file for each example, which `ebe test
    /// --doc --core` writes.
    CoreDoc,
}

impl TestScope {
    /// The tests are the core library's, not the project's.
    pub fn is_core(self) -> bool {
        matches!(self, TestScope::Core | TestScope::CoreDoc)
    }
}

/// The source files under `dir`. Directories named `testdata` hold what tests read, not
/// code, and are passed over.
pub(crate) fn collect(dir: &Path, out: &mut Vec<PathBuf>, errors: &mut BTreeMap<PathBuf, String>) {
    collect_in(dir, out, errors, true);
}

fn collect_in(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    errors: &mut BTreeMap<PathBuf, String>,
    parallel: bool,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            errors.insert(dir.to_path_buf(), format!("cannot list source directory: {error}"));
            return;
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry),
            Err(error) => {
                errors.insert(dir.to_path_buf(), format!("cannot list source directory: {error}"));
            }
        }
    }
    paths.sort_by_key(std::fs::DirEntry::file_name);
    // The directories under this one, in name order, after its own files: a project of
    // many packages has its directories listed side by side.
    let mut subdirs = Vec::new();
    let mut own = Vec::new();
    for entry in paths {
        let path = entry.path();
        let kind = entry.file_type().and_then(|kind| {
            if kind.is_symlink() { path.metadata().map(|meta| meta.file_type()) } else { Ok(kind) }
        });
        match kind {
            Ok(kind) if kind.is_dir() && entry.file_name() == "testdata" => {}
            Ok(kind) if kind.is_dir() => subdirs.push(path),
            Ok(kind) if path.extension().is_some_and(|ext| ext == "ebe") => {
                if kind.is_file() {
                    own.push(path);
                } else {
                    errors.insert(path, "expected a regular source file".to_string());
                }
            }
            Ok(_) => {}
            Err(error) => {
                errors.insert(path, format!("cannot inspect source entry: {error}"));
            }
        }
    }
    out.extend(own);
    let walk = |dir: &PathBuf| {
        let (mut files, mut errors) = (Vec::new(), BTreeMap::new());
        collect_in(dir, &mut files, &mut errors, false);
        (files, errors)
    };
    let walked: Vec<_> = if parallel && subdirs.len() > 8 {
        crate::par::map(&subdirs, walk)
    } else {
        subdirs.iter().map(walk).collect()
    };
    for (files, more) in walked {
        out.extend(files);
        errors.extend(more);
    }
}

fn relative(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

pub(crate) struct ScanOutcome {
    pub changed: bool,
    /// Manifest, file set, or scan errors changed (not merely existing file contents).
    pub structure_changed: bool,
    /// Existing files whose contents changed.
    pub changed_files: Vec<String>,
}

/// Refresh the file table from disk, reading files whose metadata changed or whose last
/// read failed.
///
/// `settle` waits for the results of earlier requests to arrive in the cache, which matters
/// when some of them are about to be removed from it.
pub(crate) fn scan(
    root: &Path,
    ws: &Workspace,
    cache: &Cache,
    settle: &dyn Fn(),
    write_files: &dyn Fn(Vec<(String, FileRecord)>, Option<u32>),
    st: &mut State,
    scope: TestScope,
) -> ScanOutcome {
    let mut errors = BTreeMap::new();
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    let src = root.join("src");
    let mut files = Vec::new();
    collect(&src, &mut files, &mut errors);
    found.extend(files.into_iter().map(|p| (format!("src/{}", relative(&src, &p)), p)));
    // the package's examples: programs that use it, `examples/<name>.ebe` or
    // `examples/<name>/main.ebe` with packages of their own
    let examples = root.join(EXAMPLES);
    if examples.is_dir() {
        let mut files = Vec::new();
        collect(&examples, &mut files, &mut errors);
        found.extend(
            files.into_iter().map(|p| (format!("{EXAMPLES}/{}", relative(&examples, &p)), p)),
        );
    }
    // The embedded core library under `.ebe/builds/<build>/core` is immutable for this
    // compiler build; once scanned into `st.files`, skip re-walking and re-statting it.
    let skip_core = st.core_scanned && !scope.is_core();
    if !skip_core {
        // the tests of the core library and of dependencies are left out unless they are run
        let core = ws.core.clone();
        let mut files = Vec::new();
        collect(&core, &mut files, &mut errors);
        found.extend(
            files
                .into_iter()
                .map(|p| (format!("core/{}", relative(&core, &p)), p))
                .filter(|(logical, _)| scope.is_core() || !is_test_file(logical)),
        );
    }
    for dep in ws.deps.values() {
        let src = dep.root.join("src");
        let mut files = Vec::new();
        collect(&src, &mut files, &mut errors);
        found.extend(
            files
                .into_iter()
                .map(|p| (format!("{}/{}", dep.name, relative(&src, &p)), p))
                .filter(|(logical, _)| !is_test_file(logical)),
        );
    }

    let mut updated: Vec<(String, FileRecord)> = Vec::new();
    let mut present: BTreeSet<String> = found.iter().map(|f| f.0.clone()).collect();
    if skip_core {
        present.extend(st.files.keys().filter(|path| path.starts_with("core/")).cloned());
    }
    // Which directories hold the files of the package around them (`mod.ebe`) is part of
    // the file set: adding or removing a marker can move files between packages.
    let groups = crate::Groups::of(present.iter().map(String::as_str));
    let groups_changed = groups != st.groups;
    st.groups = groups;
    let before = st.files.len();
    st.files.retain(|path, _| present.contains(path));
    let removed = st.files.len() != before;
    let errors_changed = st.scan_errors != errors;
    let mut changed = removed || errors_changed || groups_changed;
    let mut structure_changed = removed || errors_changed || groups_changed;
    let mut changed_files = Vec::new();
    st.scan_errors = errors;
    // What the cache records about files: after this daemon's first scan the file table
    // holds all of it, unless a file is gone or new.
    let new_files = found.iter().any(|(logical, _)| !st.files.contains_key(logical));
    if new_files {
        structure_changed = true;
    }
    let persisted = if !st.files_scanned || removed || new_files {
        if st.files_scanned {
            settle();
        }
        cache.files()
    } else {
        BTreeMap::new()
    };
    st.files_scanned = true;
    // a file that is gone takes what was cached about it (and any emptied packages) with it
    if persisted.keys().any(|path| !present.contains(path)) {
        settle();
        if let Err(e) = cache.retain_files(&|path| present.contains(path)) {
            eprintln!("ebe: {e}");
        }
        let packages: BTreeSet<String> = present.iter().map(|p| st.groups.package_of(p)).collect();
        if let Err(e) = cache.retain(ebe_cache::Stage::Packages, &|pkg| packages.contains(pkg)) {
            eprintln!("ebe: {e}");
        }
        st.forget_files(&present);
    }

    // Which files have to be read: the ones that are new or changed. They are read and
    // hashed on every core, which is most of what opening a large project for the first
    // time takes, and then taken in the order they were found, so that the ids they get
    // (when two paths would have the same one) do not depend on which was read first.
    struct Read {
        logical: String,
        abs: PathBuf,
        stamp: std::io::Result<FileStamp>,
        known_id: Option<u32>,
    }
    let mut to_read = Vec::new();
    // a large project's files are looked at side by side
    let stamps: Vec<std::io::Result<FileStamp>> = if found.len() > 256 {
        crate::par::map(&found, |(_, abs)| file_stamp(abs))
    } else {
        found.iter().map(|(_, abs)| file_stamp(abs)).collect()
    };
    for ((logical, abs), stamp) in found.into_iter().zip(stamps) {
        if let Some(entry) = st.files.get(&logical)
            && entry.error.is_none()
            && entry.stamp.as_ref() == stamp.as_ref().ok()
            && entry.abs == abs
        {
            continue;
        }
        let known_id = st
            .files
            .get(&logical)
            .map(|e| e.id.0)
            .or_else(|| persisted.get(&logical).map(|r| r.id));
        // Unchanged since a previous run: trust the recorded hash and read the text lazily.
        if let Some(record) = persisted.get(&logical)
            && !st.files.contains_key(&logical)
            && stamp.as_ref().ok() == Some(&record.stamp)
        {
            changed = true;
            structure_changed = true;
            st.files.insert(
                logical,
                FileEntry {
                    id: FileId(record.id),
                    abs,
                    stamp: Some(record.stamp),
                    hash: record.content_hash,
                    text: None,
                    error: None,
                },
            );
            continue;
        }
        to_read.push(Read { logical, abs, stamp, known_id });
    }
    let texts = crate::par::map(&to_read, |file| {
        let stamp = *file.stamp.as_ref().map_err(|e| format!("cannot stat source file: {e}"))?;
        let text = read_source(&file.abs)?;
        if file_stamp(&file.abs).ok() != Some(stamp) {
            return Err("source file changed while it was being read".to_string());
        }
        let hash = ebe_cache::hash(text.as_bytes());
        Ok((stamp, text, hash))
    });
    let mut taken: std::collections::HashSet<u32> =
        st.files.values().map(|entry| entry.id.0).collect();
    taken.extend(to_read.iter().filter_map(|file| file.known_id));
    for (file, text) in to_read.into_iter().zip(texts) {
        let Read { logical, abs, known_id, .. } = file;
        let id = known_id.unwrap_or_else(|| {
            let id = stable_file_id(&logical, |id| taken.contains(&id));
            taken.insert(id);
            id
        });
        let (stamp, text, hash, error) = match text {
            Ok((stamp, text, hash)) => {
                updated.push((logical.clone(), FileRecord { id, stamp, content_hash: hash }));
                (Some(stamp), Some(text), hash, None)
            }
            Err(error) => (None, None, [0; 32], Some(error)),
        };
        let entry_changed = match st.files.get(&logical) {
            None => {
                structure_changed = true;
                true
            }
            Some(old) => {
                if old.abs != abs || old.error != error {
                    structure_changed = true;
                }
                if old.hash != hash {
                    changed_files.push(logical.clone());
                }
                old.stamp != stamp || old.abs != abs || old.error != error
            }
        };
        changed |= entry_changed;
        st.files.insert(logical, FileEntry { id: FileId(id), abs, stamp, hash, text, error });
    }
    if !skip_core && st.files.iter().any(|(k, f)| k.starts_with("core/") && f.error.is_none()) {
        st.core_scanned = true;
    }
    if !updated.is_empty() {
        write_files(updated, None);
    }
    ScanOutcome { changed, structure_changed, changed_files }
}

/// The id of the file at `logical`, the same in every project: what the machine-wide cache
/// keeps for a file (its checked form, its object code, which name the symbols of its
/// definitions by the id) is then found by another project that has the file at the same
/// logical path (`core/vec.ebe`, `ebegine/app/app.ebe`). Of two paths of one project that
/// would have the same id, the one that comes later looks further.
pub(crate) fn stable_file_id(logical: &str, taken: impl Fn(u32) -> bool) -> u32 {
    let mut attempt = 0u32;
    loop {
        let mut fp = ebe_cache::Fingerprint::new("file id");
        fp.str(logical);
        if attempt > 0 {
            fp.bytes(&attempt.to_le_bytes());
        }
        let hash = fp.finish();
        let id = u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]]);
        // `u32::MAX` stands for no file (the glue's definitions)
        if id != u32::MAX && !taken(id) {
            return id;
        }
        attempt += 1;
    }
}

pub(crate) fn read_source(path: &Path) -> Result<std::sync::Arc<str>, String> {
    std::fs::read_to_string(path).map(Into::into).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            "source file is not valid UTF-8".to_string()
        } else {
            format!("cannot read source file: {error}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(text: &str) -> Result<Source, String> {
        let dep: Dependency = toml::from_str(text).map_err(|e| e.to_string())?;
        dep.source()
    }

    #[test]
    fn a_vendor_dependency_takes_nothing_else() {
        assert_eq!(source("vendor = true"), Ok(Source::Vendor));
        assert_eq!(source("vendor = true\nfeatures = [\"web\"]"), Ok(Source::Vendor));
        assert!(
            source("vendor = true\npath = \"../x\"")
                .unwrap_err()
                .contains("without a `path` or `git`")
        );
        assert!(
            source("vendor = true\ngit = \"https://x\"")
                .unwrap_err()
                .contains("without a `path` or `git`")
        );
        assert!(
            source("vendor = true\ntag = \"v1\"")
                .unwrap_err()
                .contains("are for a `git` dependency")
        );
        assert!(
            source("vendor = true\ndir = \"sub\"")
                .unwrap_err()
                .contains("are for a `git` dependency")
        );
        // `vendor = false` says nothing
        assert_eq!(
            source("vendor = false\npath = \"../x\""),
            Ok(Source::Path(PathBuf::from("../x")))
        );
        assert!(source("vendor = false").unwrap_err().contains("`vendor = true`"));
    }

    fn parse(text: &str) -> Result<Manifest, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    #[test]
    fn dev_dependencies_and_examples_are_read() {
        let m = parse(
            "[package]\nname = \"imgui\"\n\
             [dev-dependencies]\nimgui_sdl3 = { vendor = true }\nhelper = { path = \"../helper\", features = [\"x\"] }\n\
             [example.mcp-counter-bridge]\npackage = \"mcp-counter/bridge\"\n\
             [example.mcp-counter-bridge.metadata]\nname = \"Bridge\"\n\
             [example.web.native.emscripten]\nlink_args = [\"-sASYNCIFY\"]\n",
        )
        .unwrap();
        assert!(m.dependencies.is_empty());
        assert_eq!(m.dev_dependencies.keys().collect::<Vec<_>>(), ["helper", "imgui_sdl3"]);
        assert_eq!(m.dev_dependencies["imgui_sdl3"].source(), Ok(Source::Vendor));
        assert_eq!(m.dev_dependencies["helper"].features, ["x"]);
        let bridge = &m.example["mcp-counter-bridge"];
        assert_eq!(bridge.package_path(), "mcp-counter/bridge");
        use crate::metadata::MetadataSource;
        assert_eq!(
            m.example_metadata("mcp-counter-bridge").and_then(|l| l.name.as_deref()),
            Some("Bridge")
        );
        assert_eq!(m.all_example_metadata().len(), 1);
        let web = m.example["web"].native.as_ref().and_then(|n| n.emscripten.as_ref()).unwrap();
        assert_eq!(web.link_args, ["-sASYNCIFY"]);
        assert_eq!(m.example["web"].package_path(), "");
        assert_eq!(
            Example { package: Some("examples/a::b".into()), ..Example::default() }.package_path(),
            "a/b"
        );
    }

    #[test]
    fn feature_native_config_names_declared_features() {
        let good = parse(
            "[package]\nname = \"app\"\n\
             [features]\na = []\nb = []\n\
             [native]\nsources = [\"a.c\"]\n\
             [native.feature_defines]\na = [\"A=1\"]\n\
             [native.feature_defines_off]\nb = [\"B_OFF=1\"]\n\
             [native.feature_frameworks]\na = [\"KitA\"]\n\
             [native.linux.feature_defines]\nb = [\"B=1\"]\n",
        )
        .unwrap();
        let mut errors = Vec::new();
        check_native_feature_config(&good.native, &good, Path::new("ebe.toml"), &mut errors);
        assert!(errors.is_empty(), "{errors:?}");

        let bad = parse(
            "[package]\nname = \"app\"\n\
             [features]\na = []\n\
             [native]\n\
             [native.feature_defines]\na = [\"A=1\"]\n\
             [native.macos.feature_defines_off]\ntypo = [\"B_OFF=1\"]\n\
             [native.ios.feature_frameworks]\nnope = [\"KitB\"]\n",
        )
        .unwrap();
        let mut errors = Vec::new();
        check_native_feature_config(&bad.native, &bad, Path::new("ebe.toml"), &mut errors);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().all(|(_, e)| e.contains("does not declare it")), "{errors:?}");
    }

    #[test]
    fn an_example_table_takes_only_what_it_knows() {
        let e =
            parse("[package]\nname = \"p\"\n[example.demo]\npath = \"demo.ebe\"\n").unwrap_err();
        assert!(e.contains("unknown field `path`"), "{e}");
        let e = parse("[package]\nname = \"p\"\n[example.demo.native]\nlinks = []\n").unwrap_err();
        assert!(e.contains("unknown field `links`"), "{e}");
        let e = parse("[package]\nname = \"p\"\n[dev-dependencies]\nx = { paht = \"../x\" }\n")
            .unwrap_err();
        assert!(e.contains("unknown field `paht`"), "{e}");
    }

    /// A directory for one test, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ebe-workspace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A package at `dir`, with a `src` directory and this manifest.
    fn package(dir: &Path, manifest: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(MANIFEST), manifest).unwrap();
    }

    fn vendor_at(dir: &Path) -> Option<Result<crate::vendor::VendorRoot, String>> {
        let dir = dunce::canonicalize(dir).unwrap();
        Some(Ok(crate::vendor::VendorRoot { dir, origin: crate::vendor::Origin::Env }))
    }

    fn errors(ws: &Workspace) -> Vec<String> {
        ws.errors.iter().map(|(_, e)| e.clone()).collect()
    }

    /// Every file of the copy of the core library at `dir`, with its text.
    fn core_copy(dir: &Path) -> BTreeMap<String, String> {
        let (mut files, mut errors) = (Vec::new(), BTreeMap::new());
        collect(dir, &mut files, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        files
            .into_iter()
            .map(|p| (relative(dir, &p), std::fs::read_to_string(&p).unwrap()))
            .collect()
    }

    fn write_over(path: &Path, text: &str) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(path, permissions).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_core_library_is_written_read_only_and_kept_as_it_is_built_in() {
        let dir = scratch("core-copy").join("core");
        materialise_core(&dir).unwrap();
        let original = core_copy(&dir);
        assert!(
            original.len() > 50
                && original.contains_key("vec.ebe")
                && original.contains_key("fs/fs.ebe")
        );
        for name in original.keys() {
            assert!(
                std::fs::metadata(dir.join(name)).unwrap().permissions().readonly(),
                "{name} is writable"
            );
        }
        let marker = dir.join(ebe_cache::shared::CORE_VERIFIED);
        let listed = std::fs::read_to_string(&marker).unwrap();
        let listed_ebe = listed.lines().skip(1).filter(|l| l.ends_with(".ebe")).count();
        assert_eq!(listed_ebe, original.len(), "{listed}");
        assert!(listed.lines().any(|l| l.ends_with("panic/guard.c")), "{listed}");

        // a start that finds everything as listed writes nothing
        let written = |name: &str| std::fs::metadata(dir.join(name)).unwrap().modified().unwrap();
        let before = (written("vec.ebe"), written(ebe_cache::shared::CORE_VERIFIED));
        materialise_core(&dir).unwrap();
        assert_eq!((written("vec.ebe"), written(ebe_cache::shared::CORE_VERIFIED)), before);

        // an edit, a file cut short, a file that is gone, a file made writable, a source
        // that is not the library's, and a file with a link in its place
        write_over(
            &dir.join("vec.ebe"),
            &original["vec.ebe"].replace("pub fn len", "pub fn length"),
        );
        write_over(&dir.join("option.ebe"), "");
        std::fs::remove_file(dir.join("string.ebe")).unwrap();
        write_over(&dir.join("box.ebe"), &original["box.ebe"]);
        std::fs::write(dir.join("fs").join("stray.ebe"), "fn broken( {\n").unwrap();
        #[cfg(unix)]
        {
            let elsewhere = dir.parent().unwrap().join("elsewhere.ebe");
            std::fs::write(&elsewhere, &original["result.ebe"]).unwrap();
            std::fs::remove_file(dir.join("result.ebe")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, dir.join("result.ebe")).unwrap();
        }
        materialise_core(&dir).unwrap();
        assert!(core_copy(&dir) == original, "the copy is not what the compiler has built in");
        for name in ["vec.ebe", "option.ebe", "string.ebe", "box.ebe", "result.ebe"] {
            let meta = std::fs::symlink_metadata(dir.join(name)).unwrap();
            assert!(meta.file_type().is_file() && meta.permissions().readonly(), "{name}");
        }
        assert_ne!(std::fs::read_to_string(&marker).unwrap(), listed);

        // without the marker every file is compared, whatever its size and times say
        let name = dir.join("vec.ebe");
        let modified = std::fs::metadata(&name).unwrap().modified().unwrap();
        write_over(&name, &original["vec.ebe"].replace("pub fn len", "pub fn nel"));
        std::fs::File::options().write(true).open(&name).unwrap().set_modified(modified).unwrap();
        ebe_cache::shared::set_read_only(&name).unwrap();
        std::fs::remove_file(&marker).unwrap();
        materialise_core(&dir).unwrap();
        assert!(core_copy(&dir) == original);
        let _ = ebe_cache::shared::remove_tree(dir.parent().unwrap());
    }

    /// Compilers that start together write the same copy: each file is whole whenever it is
    /// read, and what is left is the library.
    #[test]
    fn the_core_library_is_written_by_several_at_once() {
        let dir = scratch("core-together").join("core");
        let reference = scratch("core-reference").join("core");
        materialise_core(&reference).unwrap();
        let original = core_copy(&reference);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                // no reader sees half a file: one that is there is whole
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    for name in ["vec.ebe", "string.ebe", "map.ebe"] {
                        if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
                            assert!(text == original[name], "{name} was read half written");
                        }
                    }
                }
            });
            let writers: Vec<_> = (0..6)
                .map(|n| {
                    let dir = &dir;
                    scope.spawn(move || {
                        for round in 0..4 {
                            // some of them find a file changed under them
                            if (n + round) % 3 == 0 && dir.join("vec.ebe").is_file() {
                                let _ = ebe_cache::shared::write_read_only(
                                    &dir.join("vec.ebe"),
                                    original_bytes(),
                                );
                                let _ = ebe_cache::shared::remove_file(
                                    &dir.join(ebe_cache::shared::CORE_VERIFIED),
                                );
                            }
                            materialise_core(dir).unwrap();
                        }
                    })
                })
                .collect();
            for writer in writers {
                writer.join().unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            reader.join().unwrap();
        });
        materialise_core(&dir).unwrap();
        assert!(core_copy(&dir) == original);
        let partial = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".partial-"))
            .count();
        assert_eq!(partial, 0, "half-written files were left behind");
        let _ = ebe_cache::shared::remove_tree(dir.parent().unwrap());
        let _ = ebe_cache::shared::remove_tree(reference.parent().unwrap());
    }

    /// The embedded text of `vec.ebe`.
    fn original_bytes() -> &'static [u8] {
        CORE.get_file("vec.ebe").unwrap().contents()
    }

    #[test]
    fn the_variables_native_builds_read_are_gathered_from_every_package() {
        let dir = scratch("declared-env");
        let cargo = |env: &str| {
            format!("[native.cargo]\nmanifest = \"rust/Cargo.toml\"\nlib = \"x\"\nenv = [{env}]\n")
        };
        package(
            &dir.join("dep"),
            &format!("[package]\nname = \"dep\"\n{}", cargo("\"B_VAR\", \"A_VAR\"")),
        );
        package(
            &dir.join("app"),
            &format!(
                "[package]\nname = \"app\"\n[dependencies]\ndep = {{ path = \"../dep\" }}\n{}",
                cargo("\"A_VAR\"")
            ),
        );
        let ws = Workspace::load_with(&dir.join("app"), None).unwrap();
        assert_eq!(ws.declared_env(), ["A_VAR", "B_VAR"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn example_names_and_packages_are_checked() {
        let dir = scratch("example-names");
        package(&dir, "[package]\nname = \"p\"\n[example.\"a/b\"]\n");
        assert!(
            read_manifest(&dir)
                .unwrap_err()
                .contains("`[example.a/b]`: the name of an example must be a single file name")
        );
        package(&dir, "[package]\nname = \"p\"\n[example.demo]\npackage = \"../src/tools\"\n");
        assert!(read_manifest(&dir).unwrap_err().contains("names a package inside `examples/`"));
        package(&dir, "[package]\nname = \"p\"\n[example.demo]\npackage = \"demo/tools\"\n");
        assert!(read_manifest(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sources_are_told_apart_by_their_directory() {
        let dir = scratch("canonical");
        package(&dir.join("vendor/imgui"), "[package]\nname = \"imgui\"\n");
        package(&dir.join("other/imgui"), "[package]\nname = \"imgui\"\n");
        // `vendor = true` and a path to the same directory are the same package
        package(
            &dir.join("app"),
            "[package]\nname = \"app\"\n[dependencies]\nimgui = { vendor = true }\n\
             [dev-dependencies]\nimgui = { path = \"../other/../vendor/imgui\" }\n",
        );
        let ws = Workspace::load_with(&dir.join("app"), vendor_at(&dir.join("vendor"))).unwrap();
        assert_eq!(errors(&ws), Vec::<String>::new());
        assert_eq!(ws.dev_deps["imgui"].root, ws.deps["imgui"].root);
        assert!(!ws.dev_deps["imgui"].is_project);
        // a dev-dependency is loaded with the dependencies, for the examples and tests
        package(
            &dir.join("app"),
            "[package]\nname = \"app\"\n[dev-dependencies]\nimgui = { vendor = true }\n",
        );
        let ws = Workspace::load_with(&dir.join("app"), vendor_at(&dir.join("vendor"))).unwrap();
        assert_eq!(errors(&ws), Vec::<String>::new());
        assert_eq!(ws.deps.keys().collect::<Vec<_>>(), ["imgui"]);
        assert!(ws.direct_deps(None).is_empty());
        assert_eq!(ws.dev_roots().into_iter().collect::<Vec<_>>(), ["imgui"]);
        assert_eq!(
            ws.dev_deps["imgui"].root,
            dunce::canonicalize(dir.join("vendor/imgui")).unwrap()
        );
        // another copy is another package
        package(
            &dir.join("app"),
            "[package]\nname = \"app\"\n[dependencies]\nimgui = { vendor = true }\n\
             [dev-dependencies]\nimgui = { path = \"../other/imgui\" }\n",
        );
        let ws = Workspace::load_with(&dir.join("app"), vendor_at(&dir.join("vendor"))).unwrap();
        let found = errors(&ws);
        assert!(
            found.iter().any(|e| e.contains(
                "dependency and dev-dependency `imgui` resolves to two different directories"
            ) && e.contains("one is the vendor package")),
            "{found:#?}"
        );
        assert!(!ws.dev_deps.contains_key("imgui"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_dev_dependency_may_be_the_project_itself() {
        let dir = scratch("self");
        package(
            &dir.join("vendor/imgui_sdl3"),
            "[package]\nname = \"imgui_sdl3\"\n[dependencies]\nimgui = { vendor = true }\n",
        );
        let imgui = dir.join("vendor/imgui");
        package(
            &imgui,
            "[package]\nname = \"imgui\"\n[dev-dependencies]\nimgui_sdl3 = { vendor = true }\nimgui = { path = \".\" }\n",
        );
        let ws = Workspace::load_with(&imgui, vendor_at(&dir.join("vendor"))).unwrap();
        assert_eq!(errors(&ws), Vec::<String>::new());
        assert!(ws.dev_deps["imgui"].is_project);
        assert_eq!(ws.dev_deps["imgui"].root, dunce::canonicalize(&imgui).unwrap());
        assert!(!ws.dev_deps["imgui_sdl3"].is_project);
        // `vendor = true` from the vendor package itself names it too
        package(
            &imgui,
            "[package]\nname = \"imgui\"\n[dev-dependencies]\nimgui = { vendor = true }\n",
        );
        let ws = Workspace::load_with(&imgui, vendor_at(&dir.join("vendor"))).unwrap();
        assert_eq!(errors(&ws), Vec::<String>::new());
        assert!(ws.dev_deps["imgui"].is_project);
        // under its own name only
        package(&imgui, "[package]\nname = \"imgui\"\n[dev-dependencies]\nme = { path = \".\" }\n");
        let ws = Workspace::load_with(&imgui, vendor_at(&dir.join("vendor"))).unwrap();
        assert!(errors(&ws).iter().any(|e| {
            e.contains("dev-dependency `me` points at the project itself, package `imgui`")
        }));
        // not as a dependency
        package(&imgui, "[package]\nname = \"imgui\"\n[dependencies]\nimgui = { path = \".\" }\n");
        let ws = Workspace::load_with(&imgui, vendor_at(&dir.join("vendor"))).unwrap();
        assert!(
            errors(&ws)
                .iter()
                .any(|e| e.contains("dependency `imgui` points at the project itself"))
        );
        // nor as an optional dev-dependency, which nothing could turn on
        package(
            &imgui,
            "[package]\nname = \"imgui\"\n[dev-dependencies]\nimgui_sdl3 = { vendor = true, optional = true }\n",
        );
        let ws = Workspace::load_with(&imgui, vendor_at(&dir.join("vendor"))).unwrap();
        assert!(
            errors(&ws)
                .iter()
                .any(|e| e.contains("dev-dependency `imgui_sdl3` cannot be `optional`"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
