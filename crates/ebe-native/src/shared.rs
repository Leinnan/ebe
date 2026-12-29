//! The archives of C packages and Rust crates in the machine-wide cache
//! ([`ebe_cache::shared`]), for projects that build the same package in other places.
//!
//! A project's own archive is found by stamps (see the top of `lib.rs`); this cache is looked
//! at only when that finds none. Here an archive is named after what its files hold, and the
//! files are named by their place in the package, so that another checkout of the package,
//! or a project that has it in another directory, finds the same archive.
//!
//! What the compiler reads beyond the package's own directories (the headers of other
//! packages and of the system) is known only once it has compiled, from its depfiles; so an
//! entry is found in two steps, as ccache's manifests are: the configuration with the
//! package's files names a list of those headers with what they held, and when they still
//! hold that, the list names the archive.

use std::path::{Path, PathBuf};

use ebe_cache::shared::SharedStore;
use ebe_cache::{Fingerprint, Hash};
use serde::{Deserialize, Serialize};

/// The namespace of native archives and their lists of headers.
pub(crate) const NATIVE: &str = "native";

/// The namespace of Rust archives and what they need at link time.
pub(crate) const CARGO: &str = "cargo";

/// The namespace of the shared libraries of dev builds.
pub const DYLIB: &str = "native-dylib";

/// How a file a build read is named here: by its place in the package when it is under the
/// package's directory (as `-I ../other` reaches its neighbours too), else by its path.
pub(crate) fn name(dir: &Path, path: &Path) -> String {
    match path.strip_prefix(dir) {
        Ok(relative) => format!("pkg:{}", relative.to_string_lossy()),
        Err(_) => format!("abs:{}", path.to_string_lossy()),
    }
}

/// The path a [`name`] stands for, in the package at `dir`.
pub(crate) fn resolve(dir: &Path, name: &str) -> PathBuf {
    match name.split_once(':') {
        Some(("pkg", relative)) => dir.join(relative),
        Some((_, path)) => PathBuf::from(path),
        None => PathBuf::from(name),
    }
}

/// What a file holds, or a mark for none.
pub(crate) fn content(path: &Path) -> Hash {
    match std::fs::read(path) {
        Ok(bytes) => ebe_cache::hash(&bytes),
        Err(_) => [0; 32],
    }
}

/// The contents of many files, read on every core: a package such as SDL has thousands.
pub(crate) fn contents(paths: &[PathBuf]) -> Vec<Hash> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 16);
    if paths.len() < 64 || workers == 1 {
        return paths.iter().map(|p| content(p)).collect();
    }
    let chunk = paths.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let parts: Vec<_> = paths
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().map(|p| content(p)).collect::<Vec<_>>()))
            .collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
    })
}

/// The first step of a native archive's key: the configuration (without the package's
/// directory) and the package's files, by name and content.
pub(crate) fn native_prekey(config: &Hash, dir: &Path, tracked: &[PathBuf]) -> Hash {
    let mut fp = Fingerprint::new("native shared v1");
    fp.hash(config);
    for (path, held) in tracked.iter().zip(contents(tracked)) {
        fp.str(&name(dir, path)).hash(&held);
    }
    fp.finish()
}

/// What the cache keeps for a native archive under its first key.
#[derive(Serialize, Deserialize)]
pub(crate) struct NativeEntry {
    /// The archive's name in the cache.
    pub key: Hash,
    /// Every header the compiler read, by [`name`].
    pub headers: Vec<String>,
    /// The headers outside the package's files (those of a platform SDK stood for by its
    /// settings file), with what they held.
    pub checks: Vec<(String, Hash)>,
}

/// The headers outside `tracked` that decide an archive besides them, with what they hold:
/// those of a platform SDK are stood for by its settings file, as in the project's own
/// fingerprints.
pub(crate) fn checks(
    dir: &Path,
    tracked: &[PathBuf],
    headers: &[PathBuf],
    sdk_of: impl Fn(&Path) -> Option<&Path>,
) -> Vec<(String, Hash)> {
    let tracked: std::collections::HashSet<&PathBuf> = tracked.iter().collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut checked: Vec<PathBuf> = Vec::new();
    for header in headers {
        if tracked.contains(header) {
            continue;
        }
        let file = match sdk_of(header) {
            Some(sdk) => sdk.join("SDKSettings.json"),
            None => header.clone(),
        };
        if seen.insert(file.clone()) {
            checked.push(file);
        }
    }
    let held = contents(&checked);
    checked.iter().zip(held).map(|(path, held)| (name(dir, path), held)).collect()
}

/// The name of an archive in the cache, from its first key and the headers that decided it.
pub(crate) fn native_key(prekey: &Hash, checks: &[(String, Hash)]) -> Hash {
    let mut fp = Fingerprint::new("native shared archive");
    fp.hash(prekey);
    for (name, held) in checks {
        fp.str(name).hash(held);
    }
    fp.finish()
}

/// The entry for `prekey` when the headers it lists still hold what they held, with every
/// header it names as a path of the package at `dir`.
pub(crate) fn find_native(
    store: &SharedStore,
    prekey: &Hash,
    dir: &Path,
) -> Option<(NativeEntry, Vec<PathBuf>)> {
    let entry: NativeEntry = postcard::from_bytes(&store.get(NATIVE, prekey)?).ok()?;
    let paths: Vec<PathBuf> = entry.checks.iter().map(|(name, _)| resolve(dir, name)).collect();
    let held = contents(&paths);
    if entry.checks.iter().zip(held).any(|((_, expected), now)| *expected != now) {
        return None;
    }
    if native_key(prekey, &entry.checks) != entry.key {
        return None;
    }
    let headers = entry.headers.iter().map(|name| resolve(dir, name)).collect();
    Some((entry, headers))
}

/// Keep a native archive in the cache: the archive first, so that its entry never names
/// one that is not there.
pub(crate) fn keep_native(
    store: &SharedStore,
    prekey: &Hash,
    dir: &Path,
    archive: &Path,
    headers: &[PathBuf],
    checks: Vec<(String, Hash)>,
    extension: &str,
) {
    let key = native_key(prekey, &checks);
    if store.store_file(NATIVE, &key, extension, archive).is_err() {
        return;
    }
    let entry =
        NativeEntry { key, headers: headers.iter().map(|h| name(dir, h)).collect(), checks };
    if let Ok(bytes) = postcard::to_stdvec(&entry) {
        let _ = store.put_now(NATIVE, prekey, &bytes);
    }
}

/// What the cache keeps beside a Rust archive: what it needs at link time.
#[derive(Serialize, Deserialize)]
pub(crate) struct CargoEntry {
    pub libs: Vec<String>,
    pub frameworks: Vec<String>,
    pub flags: Vec<String>,
}

/// The name of a Rust archive in the cache: the configuration and the crate's files, by
/// their place in the crate and what they hold.
pub(crate) fn cargo_key(config: &Hash, crate_dir: &Path, files: &[PathBuf]) -> Hash {
    let mut fp = Fingerprint::new("native cargo shared v1");
    fp.hash(config);
    for (path, held) in files.iter().zip(contents(files)) {
        fp.str(&name(crate_dir, path)).hash(&held);
    }
    fp.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_in_the_package_are_named_by_their_place_in_it() {
        let dir = Path::new("/a/pkg");
        assert_eq!(name(dir, Path::new("/a/pkg/src/x.c")), "pkg:src/x.c");
        assert_eq!(
            name(dir, Path::new("/a/pkg/../sdl3/include/SDL.h")),
            "pkg:../sdl3/include/SDL.h"
        );
        assert_eq!(name(dir, Path::new("/usr/include/stdio.h")), "abs:/usr/include/stdio.h");
        let other = Path::new("/b/checkout/pkg");
        assert_eq!(resolve(other, "pkg:src/x.c"), other.join("src/x.c"));
        assert_eq!(
            resolve(other, "abs:/usr/include/stdio.h"),
            PathBuf::from("/usr/include/stdio.h")
        );
    }

    #[test]
    fn the_same_package_in_two_places_has_one_key() {
        let root = std::env::temp_dir().join(format!("ebe-native-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (one, two) = (root.join("one/pkg"), root.join("two/pkg"));
        for dir in [&one, &two] {
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("src/a.c"), "int a(void) { return 1; }\n").unwrap();
        }
        let config = ebe_cache::hash(b"config");
        let key = |dir: &Path| native_prekey(&config, dir, &[dir.join("src/a.c")]);
        assert_eq!(key(&one), key(&two));
        std::fs::write(two.join("src/a.c"), "int a(void) { return 2; }\n").unwrap();
        assert_ne!(key(&one), key(&two));
        let _ = std::fs::remove_dir_all(&root);
    }
}
