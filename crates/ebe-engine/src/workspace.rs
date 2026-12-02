//! Workspace discovery: the manifest, dependencies, the embedded core library and the file
//! table.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ebe_cache::{Cache, FileRecord, FileStamp};
use ebe_sema::ty::FileId;
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};

use crate::{FileEntry, State};

/// The core library sources, embedded in the compiler binary.
static CORE: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../core");

pub const MANIFEST: &str = "ebe.toml";

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub package: PackageSection,
    /// Packages this one imports, by import name.
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    #[serde(default)]
    pub native: Option<Native>,
    /// Programs the project builds besides (or in place of) the one of its root package,
    /// by executable name.
    #[serde(default)]
    pub bin: BTreeMap<String, Bin>,
    /// What the programs are called and look like to the systems they run on.
    #[serde(default)]
    pub metadata: Option<crate::metadata::MetadataLayer>,
    /// The project is a library for other programs too: its root package's `#[export]`
    /// functions in a shared library.
    #[serde(default)]
    pub lib: Option<Lib>,
}

/// `[lib]`: what kind of library the project makes, and its name.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lib {
    /// `"dynamic"`: a shared library, `lib<name>.dylib` on macOS, `lib<name>.so` on Linux and
    /// `<name>.dll` on Windows.
    pub kind: LibKind,
    /// What the library is called; the package's name when not given.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibKind {
    Dynamic,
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
}

impl Manifest {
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
/// when none is given), with `dir` for a package that is not at the top of its repository.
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
}

/// Where a dependency comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Path(PathBuf),
    Git { url: String, reference: crate::deps::GitRef, dir: PathBuf },
}

impl Dependency {
    /// Where the dependency comes from, or what is wrong with how it says so.
    pub fn source(&self) -> Result<Source, String> {
        use crate::deps::GitRef;
        let refs = [&self.branch, &self.tag, &self.rev].iter().filter(|r| r.is_some()).count();
        match (&self.path, &self.git) {
            (Some(_), Some(_)) => Err("a dependency comes from a `path` or from `git`, not both".to_string()),
            (None, None) => Err("a dependency needs a `path` or a `git` address".to_string()),
            (Some(path), None) => {
                if refs > 0 || self.dir.is_some() {
                    return Err("`branch`, `tag`, `rev` and `dir` are for a `git` dependency".to_string());
                }
                Ok(Source::Path(path.clone()))
            }
            (None, Some(url)) => {
                if refs > 1 {
                    return Err("a git dependency takes one of `branch`, `tag` and `rev`".to_string());
                }
                let reference = if let Some(b) = &self.branch {
                    GitRef::Branch(b.clone())
                } else if let Some(t) = &self.tag {
                    GitRef::Tag(t.clone())
                } else if let Some(r) = &self.rev {
                    GitRef::Rev(r.clone())
                } else {
                    GitRef::Default
                };
                let dir = self.dir.clone().unwrap_or_default();
                if dir.is_absolute() || dir.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                    return Err("`dir` names a directory inside the repository".to_string());
                }
                Ok(Source::Git { url: url.clone(), reference, dir })
            }
        }
    }
}

/// The `[native]` section: C sources built and linked with the package. `[native.macos]`,
/// `[native.linux]` and `[native.windows]` add to it on that host, `[native.desktop]` on all
/// three, and `[native.emscripten]` in a build for the browser (`--target wasm32-emscripten`),
/// which takes neither the desktop nor the host's section.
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
    /// Problems found while resolving, each with the manifest it belongs to.
    pub errors: Vec<(PathBuf, String)>,
    stamps: Vec<(PathBuf, Stamp)>,
    /// Where the core library's sources are written out: one copy for each compiler build,
    /// in its directory under `.ebe/builds`.
    pub core: PathBuf,
}

/// Names a dependency cannot have: they are roots of logical paths.
const RESERVED: &[&str] = &["core", "src"];

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Workspace {
    /// Read the project's manifest and resolve its dependencies. Fails only when the
    /// project's own manifest cannot be read; dependency problems are collected in `errors`.
    pub fn load(root: &Path) -> Result<Workspace, String> {
        let manifest_path = root.join(MANIFEST);
        let stamps = vec![(manifest_path.clone(), stamp(&manifest_path))];
        let manifest = read_manifest(root)?;
        let core = root.join(".ebe").join("core");
        let mut ws = Workspace { manifest, deps: BTreeMap::new(), errors: Vec::new(), stamps, core };
        let manifest = ws.manifest.clone();
        ws.visit(root, root, &manifest, &mut Vec::new());
        Ok(ws)
    }

    /// The workspace to fall back on when the project's manifest became unreadable: the last
    /// good one, plus the error.
    fn broken(&self, root: &Path, error: String) -> Workspace {
        let manifest_path = root.join(MANIFEST);
        let mut ws = self.clone();
        ws.errors = vec![(manifest_path.clone(), error)];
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
    }

    fn visit(&mut self, project: &Path, dir: &Path, manifest: &Manifest, stack: &mut Vec<String>) {
        let declaring = dir.join(MANIFEST);
        let lockfile = project.join(crate::deps::LOCKFILE);
        for (name, dep) in &manifest.dependencies {
            let fail = |ws: &mut Workspace, message: String| {
                ws.errors.push((declaring.clone(), message));
            };
            if !is_identifier(name) {
                fail(self, format!("dependency name `{name}` is not a valid identifier"));
                continue;
            }
            if RESERVED.contains(&name.as_str()) {
                fail(self, format!("a dependency cannot be named `{name}`"));
                continue;
            }
            let source = match dep.source() {
                Ok(source) => source,
                Err(e) => {
                    fail(self, format!("dependency `{name}`: {e}"));
                    continue;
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
                            continue;
                        }
                    };
                    let Some(pinned) = lock.find(name, url, reference) else {
                        fail(self, format!("dependency `{name}` from `{url}` is not fetched yet; run `ebe fetch`"));
                        continue;
                    };
                    let checkout = crate::deps::checkout_dir(url, &pinned.commit);
                    let marker = checkout.join(".ebe-checkout");
                    self.stamps.push((marker.clone(), stamp(&marker)));
                    if !crate::deps::is_checked_out(&checkout) {
                        fail(self, format!("dependency `{name}` from `{url}` is not fetched yet; run `ebe fetch`"));
                        continue;
                    }
                    checkout.join(inner)
                }
            };
            let Ok(target) = dunce::canonicalize(&wanted) else {
                // watch for the directory being created later
                let manifest_path = wanted.join(MANIFEST);
                self.stamps.push((manifest_path.clone(), stamp(&manifest_path)));
                let shown = match &source {
                    Source::Path(path) => path.display().to_string(),
                    Source::Git { dir: inner, .. } => inner.display().to_string(),
                };
                fail(self, format!("dependency `{name}`: directory `{shown}` does not exist"));
                continue;
            };
            let target_manifest = target.join(MANIFEST);
            self.stamps.push((target_manifest.clone(), stamp(&target_manifest)));
            if target == project {
                fail(self, format!("dependency `{name}` points at the project itself"));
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
                    fail(
                        self,
                        format!(
                            "dependency `{name}` resolves to two different directories: `{}` and `{}`",
                            existing.root.display(),
                            target.display()
                        ),
                    );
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
                ResolvedDep { name: name.clone(), root: target.clone(), manifest: dep_manifest.clone() },
            );
            stack.push(name.clone());
            self.visit(project, &target, &dep_manifest, stack);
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
        self.deps.values().find_map(|dep| under(&dep.root.join("src"), &dep.name))
    }

    pub fn absolute(&self, root: &Path, logical: &str) -> PathBuf {
        let (first, rest) = logical.split_once('/').unwrap_or((logical, ""));
        // Joined part by part: `/` is no separator in a verbatim Windows path.
        let join = |base: PathBuf, rest: &str| rest.split('/').filter(|p| !p.is_empty()).fold(base, |p, part| p.join(part));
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
        manifest.map(|m| m.dependencies.keys().cloned().collect()).unwrap_or_default()
    }

    /// Resolution errors plus directories in `src/` that shadow a dependency or `core`.
    pub fn problems<'a>(
        &self,
        root: &Path,
        logical_paths: impl Iterator<Item = &'a String>,
    ) -> Vec<(PathBuf, String)> {
        let mut out = self.errors.clone();
        out.extend(crate::metadata::problems(&self.manifest, root).into_iter().map(|p| (root.join(MANIFEST), p)));
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for path in logical_paths {
            let Some(first) = path.strip_prefix("src/").and_then(|rest| rest.split_once('/')) else {
                continue;
            };
            let first = first.0;
            if !seen.insert(first) {
                continue;
            }
            if first == "core" {
                out.push((
                    root.join(MANIFEST),
                    "the directory `src/core` conflicts with the core library; rename it".to_string(),
                ));
            } else if self.deps.contains_key(first) {
                out.push((
                    root.join(MANIFEST),
                    format!("the directory `src/{first}` conflicts with the dependency `{first}`"),
                ));
            }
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
    let manifest: Manifest = toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
    let name = manifest.package.name.as_str();
    if !is_file_name(name) {
        return Err(format!("invalid {}: package name must be a single file name", path.display()));
    }
    let mut packages: BTreeMap<String, &str> = BTreeMap::new();
    for (bin, entry) in &manifest.bin {
        if !is_file_name(bin) {
            return Err(format!("invalid {}: `[bin.{bin}]`: the name of a program must be a single file name", path.display()));
        }
        if let Some(other) = packages.insert(entry.package_path(), bin) {
            let package = entry.package_path();
            let package = if package.is_empty() { "the root package".to_string() } else { format!("package `{package}`") };
            return Err(format!("invalid {}: `[bin.{other}]` and `[bin.{bin}]` are both {package}", path.display()));
        }
    }
    Ok(manifest)
}

/// Write the embedded core library to `target` so editors can open it. `target` is scoped to
/// one compiler build id, so once a sentinel marks it complete, subsequent restarts skip
/// reading every file back.
pub fn materialise_core(target: &Path) -> Result<(), String> {
    let sentinel = target.join(".ready");
    if sentinel.is_file() {
        return Ok(());
    }
    let target = target.to_path_buf();
    let mut expected: BTreeSet<PathBuf> = BTreeSet::new();
    fn walk(dir: &Dir, target: &Path, expected: &mut BTreeSet<PathBuf>) -> Result<(), String> {
        for file in dir.files() {
            if file.path().extension().and_then(|e| e.to_str()) != Some("ebe") {
                continue;
            }
            let dest = target.join(file.path());
            expected.insert(dest.clone());
            if std::fs::read(&dest).ok().as_deref() == Some(file.contents()) {
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&dest, file.contents())
                .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        }
        for sub in dir.dirs() {
            walk(sub, target, expected)?;
        }
        Ok(())
    }
    walk(&CORE, &target, &mut expected)?;
    // remove files left over from an older compiler
    let mut existing = Vec::new();
    let mut errors = BTreeMap::new();
    collect(&target, &mut existing, &mut errors);
    if let Some((path, error)) = errors.into_iter().next() {
        return Err(format!("{}: {error}", path.display()));
    }
    for path in existing {
        if !expected.contains(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
    let _ = std::fs::write(&sentinel, b"1");
    Ok(())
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
}

/// The source files under `dir`. Directories named `testdata` hold what tests read, not
/// code, and are passed over.
fn collect(dir: &Path, out: &mut Vec<PathBuf>, errors: &mut BTreeMap<PathBuf, String>) {
    collect_in(dir, out, errors, true);
}

fn collect_in(dir: &Path, out: &mut Vec<PathBuf>, errors: &mut BTreeMap<PathBuf, String>, parallel: bool) {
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
    // The embedded core library under `.ebe/builds/<build>/core` is immutable for this
    // compiler build; once scanned into `st.files`, skip re-walking and re-statting it.
    let skip_core = st.core_scanned && scope != TestScope::Core;
    if !skip_core {
        // the tests of the core library and of dependencies are left out unless they are run
        let core = ws.core.clone();
        let mut files = Vec::new();
        collect(&core, &mut files, &mut errors);
        found.extend(
            files
                .into_iter()
                .map(|p| (format!("core/{}", relative(&core, &p)), p))
                .filter(|(logical, _)| scope == TestScope::Core || !is_test_file(logical)),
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
    let mut id_changed = false;
    let mut present: BTreeSet<String> = found.iter().map(|f| f.0.clone()).collect();
    if skip_core {
        present.extend(st.files.keys().filter(|path| path.starts_with("core/")).cloned());
    }
    let before = st.files.len();
    st.files.retain(|path, _| present.contains(path));
    let removed = st.files.len() != before;
    let errors_changed = st.scan_errors != errors;
    let mut changed = removed || errors_changed;
    let mut structure_changed = removed || errors_changed;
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
        let packages: BTreeSet<String> = present.iter().map(|p| crate::package_of(p)).collect();
        if let Err(e) = cache.retain(ebe_cache::Stage::Packages, &|pkg| packages.contains(pkg)) {
            eprintln!("ebe: {e}");
        }
        st.forget_files(&present);
    }

    // Which files have to be read: the ones that are new or changed. They are read and
    // hashed on every core, which is most of what opening a large project for the first
    // time takes, and then taken in the order they were found, so that the ids they get do
    // not depend on which was read first.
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
        let known_id = st.files.get(&logical).map(|e| e.id.0)
            .or_else(|| persisted.get(&logical).map(|r| r.id));
        // Unchanged since a previous run: trust the recorded hash and read the text lazily.
        if let Some(record) = persisted.get(&logical)
            && !st.files.contains_key(&logical) && stamp.as_ref().ok() == Some(&record.stamp)
        {
            changed = true;
            structure_changed = true;
            st.files.insert(logical, FileEntry {
                id: FileId(record.id), abs, stamp: Some(record.stamp),
                hash: record.content_hash, text: None, error: None,
            });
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
    for (file, text) in to_read.into_iter().zip(texts) {
        let Read { logical, abs, known_id, .. } = file;
        let id = known_id.unwrap_or_else(|| {
            let id = st.next_file_id;
            st.next_file_id += 1;
            id_changed = true;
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
    if !updated.is_empty() || id_changed {
        write_files(updated, id_changed.then_some(st.next_file_id));
    }
    ScanOutcome { changed, structure_changed, changed_files }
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
