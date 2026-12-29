//! The packages that come with the compiler: what `name = { vendor = true }` in `ebe.toml`
//! names. An installed `ebe` has them beside it, in `<install>/vendor` next to
//! `<install>/bin/ebe` and `<install>/toolchain.json`; an `ebe` built from a checkout of the
//! Ebe repository uses that checkout's `vendor` directory, so work on a package there shows
//! in every project at once. `EBE_VENDOR`, an absolute path, names another directory.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The variable that names the vendor packages' directory, ahead of everything else.
pub const ENV: &str = "EBE_VENDOR";

/// The file that marks an installed toolchain, beside its `bin` and `vendor` directories.
pub const TOOLCHAIN_FILE: &str = "toolchain.json";

/// The `vendor` directory of the checkout this compiler was built from, unless it was built
/// for distribution (`EBE_DIST` set while building).
const BAKED: Option<&str> = option_env!("EBE_REPO_VENDOR");

/// How the vendor packages were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `EBE_VENDOR` names them.
    Env,
    /// The checkout of the Ebe repository the compiler was built from.
    Repo,
    /// The toolchain the compiler is installed with.
    Install,
}

impl Origin {
    pub fn describe(self) -> &'static str {
        match self {
            Origin::Env => "from EBE_VENDOR",
            Origin::Repo => "from the checkout this `ebe` was built from",
            Origin::Install => "installed with this `ebe`",
        }
    }
}

/// The directory that holds the vendor packages, one directory each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorRoot {
    pub dir: PathBuf,
    pub origin: Origin,
}

/// Where this compiler's vendor packages are. Looked up each time, not remembered: a daemon
/// lives long, and a toolchain can be installed while it runs.
pub fn root() -> Result<VendorRoot, String> {
    let env = std::env::var_os(ENV);
    let exe = std::env::current_exe().ok().map(|exe| dunce::canonicalize(&exe).unwrap_or(exe));
    locate(env.as_deref(), exe.as_deref(), BAKED)
}

/// [`root`] with what it looks at given: the value of `EBE_VENDOR`, the compiler's own path
/// and the checkout it was built from. In that order, the first that is there wins.
pub fn locate(
    env: Option<&OsStr>,
    exe: Option<&Path>,
    baked: Option<&str>,
) -> Result<VendorRoot, String> {
    if let Some(value) = env.filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(value);
        // the daemon and the command that started it may run in different directories
        if !dir.is_absolute() {
            return Err(format!(
                "{ENV} has to be an absolute path, and `{}` is not",
                dir.display()
            ));
        }
        if !dir.is_dir() {
            return Err(format!("{ENV} names `{}`, which is not a directory", dir.display()));
        }
        return Ok(VendorRoot { dir: canonical(dir), origin: Origin::Env });
    }
    // ahead of the install: a compiler built from a checkout and copied into an install
    // directory keeps using the checkout's packages, which match it
    if let Some(baked) = baked {
        let dir = PathBuf::from(baked);
        if dir.is_dir() {
            return Ok(VendorRoot { dir: canonical(dir), origin: Origin::Repo });
        }
    }
    if let Some(home) = exe.and_then(Path::parent).and_then(Path::parent) {
        let dir = home.join("vendor");
        if home.join(TOOLCHAIN_FILE).is_file() && dir.is_dir() {
            return Ok(VendorRoot { dir: canonical(dir), origin: Origin::Install });
        }
    }
    let looked = match exe.and_then(Path::parent).and_then(Path::parent) {
        Some(home) => format!(" (looked for `{}`)", home.join("vendor").display()),
        None => String::new(),
    };
    Err(format!(
        "this `ebe` has no vendor packages{looked}: install a nightly build, which brings them along, or set \
         {ENV} to the `vendor` directory of a checkout of the Ebe repository"
    ))
}

fn canonical(dir: PathBuf) -> PathBuf {
    dunce::canonicalize(&dir).unwrap_or(dir)
}

/// The names of the packages in a vendor directory, sorted.
pub fn packages(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join(crate::workspace::MANIFEST).is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// What sets a compiler apart when `EBE_VENDOR` points it elsewhere: a daemon keeps the
/// environment it started with, so two settings must not share one.
pub(crate) fn build_id_salt() -> String {
    match std::env::var_os(ENV) {
        Some(value) if !value.is_empty() => {
            let hash = ebe_cache::hex(&ebe_cache::hash(value.to_string_lossy().as_bytes()));
            format!("-v{}", &hash[..8])
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ebe-vendor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        canonical(dir)
    }

    #[test]
    fn env_comes_first_and_must_be_absolute() {
        let base = temp("env");
        let env = base.join("mine");
        std::fs::create_dir_all(&env).unwrap();
        let baked = base.join("repo");
        std::fs::create_dir_all(&baked).unwrap();
        let found = locate(Some(env.as_os_str()), None, baked.to_str()).unwrap();
        assert_eq!(found, VendorRoot { dir: env.clone(), origin: Origin::Env });
        let err = locate(Some(OsStr::new("relative/vendor")), None, baked.to_str()).unwrap_err();
        assert!(err.contains("absolute"), "{err}");
        let err = locate(Some(base.join("missing").as_os_str()), None, None).unwrap_err();
        assert!(err.contains("not a directory"), "{err}");
        // empty is unset
        let found = locate(Some(OsStr::new("")), None, baked.to_str()).unwrap();
        assert_eq!(found.origin, Origin::Repo);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn checkout_comes_before_install() {
        let base = temp("order");
        let home = base.join("install");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(home.join("vendor")).unwrap();
        std::fs::write(home.join(TOOLCHAIN_FILE), "{}").unwrap();
        let exe = home.join("bin").join("ebe");
        let baked = base.join("repo");
        std::fs::create_dir_all(&baked).unwrap();
        assert_eq!(locate(None, Some(&exe), baked.to_str()).unwrap().origin, Origin::Repo);
        // a checkout that is gone no longer counts
        let gone = base.join("gone");
        let found = locate(None, Some(&exe), gone.to_str()).unwrap();
        assert_eq!(found, VendorRoot { dir: home.join("vendor"), origin: Origin::Install });
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_install_needs_its_toolchain_file() {
        let base = temp("marker");
        let home = base.join("somewhere");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(home.join("vendor")).unwrap();
        let exe = home.join("bin").join("ebe");
        let err = locate(None, Some(&exe), None).unwrap_err();
        assert!(err.contains("no vendor packages") && err.contains(ENV), "{err}");
        std::fs::write(home.join(TOOLCHAIN_FILE), "{}").unwrap();
        assert_eq!(locate(None, Some(&exe), None).unwrap().origin, Origin::Install);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn packages_are_directories_with_a_manifest() {
        let base = temp("list");
        for name in ["zeta", "alpha"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
            std::fs::write(base.join(name).join("ebe.toml"), "").unwrap();
        }
        std::fs::create_dir_all(base.join("notes")).unwrap();
        assert_eq!(packages(&base), ["alpha", "zeta"]);
        let _ = std::fs::remove_dir_all(&base);
    }
}
