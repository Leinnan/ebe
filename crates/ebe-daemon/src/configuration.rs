//! The target and feature inputs shared by a compiler daemon and its editor clients.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use ebe_cache::Fingerprint;
use ebe_engine::target::{self, Target};
use serde::{Deserialize, Serialize};

use crate::transport;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    pub target: String,
    pub features: Vec<String>,
    pub no_default_features: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            target: "host".into(),
            features: Vec::new(),
            no_default_features: false,
        }
    }
}

impl Configuration {
    pub fn parse(
        name: Option<&str>,
        features: &[String],
        no_default_features: bool,
    ) -> Result<Self, String> {
        let name = name.unwrap_or("host");
        let target = Target::parse(name).ok_or_else(|| {
            format!(
                "unknown target `{name}`; the targets are {}",
                Target::names()
            )
        })?;
        let mut features: Vec<_> = features
            .iter()
            .flat_map(|group| group.split([',', ' ']))
            .filter(|feature| !feature.is_empty())
            .map(str::to_owned)
            .collect();
        features.sort();
        features.dedup();
        Ok(Self {
            target: target.name().into(),
            features,
            no_default_features,
        })
    }

    pub fn decode(json: &str) -> Result<Self, String> {
        let config: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        Self::parse(
            Some(&config.target),
            &config.features,
            config.no_default_features,
        )
    }

    pub fn is_default(&self) -> bool {
        self.target == "host" && self.features.is_empty() && !self.no_default_features
    }

    pub fn apply(&self) -> Result<(), String> {
        let target = Target::parse(&self.target)
            .ok_or_else(|| format!("unknown target `{}`", self.target))?;
        target::set(target)?;
        ebe_engine::select_features(ebe_engine::FeatureSelection {
            features: self.features.clone(),
            no_default: self.no_default_features,
        })
    }

    /// A feature the project of `root` does not declare is an error here, in the client:
    /// a daemon started for a selection that nothing can be built with would only wait out
    /// its idle time. (`dependency/name` is for the build to look at.)
    pub fn check_features(&self, root: &Path) -> Result<(), String> {
        let Ok(manifest) = ebe_engine::read_manifest(root) else { return Ok(()) };
        match self.features.iter().find(|name| !name.contains('/') && *name != "default" && !manifest.features.contains_key(*name)) {
            Some(name) => Err(format!("the project has no feature `{name}`")),
            None => Ok(()),
        }
    }

    pub fn apply_minimum(&self, root: &Path) -> Result<(), String> {
        Self::set_minimum(self.minimum(root).as_deref())
    }

    pub(crate) fn set_minimum(minimum: Option<&str>) -> Result<(), String> {
        minimum.map_or(Ok(()), ebe_engine::toolchain::set_project_minimum)
    }

    pub(crate) fn minimum(&self, root: &Path) -> Option<String> {
        let target = Target::parse(&self.target).filter(|target| target.is_mobile())?;
        let manifest = ebe_engine::read_manifest(root).ok()?;
        ebe_engine::metadata::minimum_system(
            &manifest,
            ebe_engine::metadata::MetadataTarget::for_target(target),
        )
    }

    /// The default instance keeps its existing directory and endpoint. The suffix is safe in a filename.
    pub(crate) fn instance(&self, build: &str) -> String {
        if self.is_default() {
            return build.into();
        }
        let mut fp = Fingerprint::new("daemon configuration v1");
        fp.str(&self.target)
            .bytes(&[u8::from(self.no_default_features)]);
        for feature in &self.features {
            fp.str(feature);
        }
        format!("{build}.cfg-{}", &ebe_cache::hex(&fp.finish())[..24])
    }

    /// What the compiler and its native builds read of the environment they inherit: the
    /// variables [builds_read] names, and those the packages say their builds read
    /// (`declared`, `[native.cargo] env`). Any other variable (a terminal's, an editor's, a
    /// benchmark tool's) can differ from command to command without starting the daemon
    /// anew.
    pub(crate) fn build_context(minimum: Option<&str>, declared: &[String]) -> Result<String, String> {
        let mut fp = Fingerprint::new("daemon build context v2");
        let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
        fp.bytes(cwd.as_os_str().as_encoded_bytes());
        fp.str(minimum.unwrap_or_default());
        let mut vars: Vec<_> = std::env::vars_os()
            .filter(|(key, _)| key.to_str().is_some_and(|key| builds_read(key) || declared.iter().any(|d| d == key)))
            .collect();
        vars.sort();
        for (key, value) in vars {
            fp.bytes(key.as_encoded_bytes())
                .bytes(value.as_encoded_bytes());
        }
        Ok(ebe_cache::hex(&fp.finish()))
    }
}

/// Whether a build can depend on the environment variable `name`: the compiler's own
/// (`EBE_*`), and what C compilers, linkers, Apple's and Android's tools, Emscripten, cargo,
/// rustc and build scripts read (by the prefixes they share), `PATH` and the home folders.
pub(crate) fn builds_read(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "PATH", "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "ProgramFiles", "ProgramFiles(x86)", "SystemRoot",
        "SDKROOT", "DEVELOPER_DIR", "TOOLCHAINS", "CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "OBJC_INCLUDE_PATH",
        "LIBRARY_PATH", "SOURCE_DATE_EPOCH", "ZERO_AR_DATE", "CROSS_COMPILE", "JAVA_HOME",
    ];
    const PREFIXES: &[&str] = &[
        "EBE_", "CARGO", "RUST", "CC", "CXX", "CPP", "CFLAGS", "CXXFLAGS", "LDFLAGS", "LD_", "AR", "RANLIB", "NM",
        "STRIP", "OBJC", "PKG_CONFIG", "MACOSX_", "IPHONEOS_", "XROS_", "TVOS_", "WATCHOS_", "DYLD_", "XCODE",
        "LIBCLANG", "CLANG", "LLVM", "BINDGEN", "ANDROID", "NDK", "GRADLE", "EMSDK", "EM_", "EMCC", "TARGET_",
        "HOST_", "OPENSSL", "SCCACHE", "VULKAN",
    ];
    // what only decides how the compiler talks, or how long its daemon waits
    if matches!(name, "EBE_DAEMON_IDLE_SECS" | "EBE_PROGRESS" | "EBE_LSP_TIMINGS" | "EBE_TIMING_DETAILS") {
        return false;
    }
    NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

impl fmt::Display for Configuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let target = Target::parse(&self.target).unwrap_or_else(Target::host);
        let name = if target.is_host() {
            "host"
        } else if target.is_simulator() {
            "ios-sim"
        } else if target.is_ios() {
            "ios"
        } else if target.is_android() {
            "android"
        } else {
            target.name()
        };
        f.write_str(name)?;
        if !self.features.is_empty() {
            write!(f, " · features={}", self.features.join(","))?;
        }
        if self.no_default_features {
            f.write_str(" · no default features")?;
        }
        Ok(())
    }
}

pub(crate) fn compiler_build(instance: &str) -> &str {
    instance
        .split_once(".cfg-")
        .map_or(instance, |(build, _)| build)
}

#[derive(Serialize, Deserialize)]
struct Selection {
    version: u32,
    configuration: Configuration,
}

const SELECTION: &str = ".ebe/lsp-selection.json";

pub fn read_selection(root: &Path) -> Result<Configuration, String> {
    let path = root.join(SELECTION);
    let read = || -> Result<Configuration, String> {
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Configuration::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        let selection: Selection =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        if selection.version != 1 {
            return Err(format!("unknown selection version {}", selection.version));
        }
        let config = selection.configuration;
        Configuration::parse(
            Some(&config.target),
            &config.features,
            config.no_default_features,
        )
    };
    read().map_err(|error| format!("{}: {error}", path.display()))
}

pub fn write_selection(root: &Path, config: &Configuration) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = root.join(SELECTION);
    let mut desired = serde_json::to_vec(&Selection {
        version: 1,
        configuration: config.clone(),
    })
    .map_err(|error| error.to_string())?;
    desired.push(b'\n');
    // A default configuration is what an absent selection says already. Builds must not
    // rewrite the file they just read, and a terminal with no editor never needs it at all.
    if config.is_default() && !path.exists() {
        return Ok(());
    }
    if fs::read(&path).ok().as_deref() == Some(desired.as_slice()) {
        return Ok(());
    }
    let _guard = lifecycle_lock(root)?;
    // Another client may have written the same selection while this one waited.
    if fs::read(&path).ok().as_deref() == Some(desired.as_slice()) {
        return Ok(());
    }
    let temporary = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> io::Result<()> {
        fs::create_dir_all(root.join(".ebe"))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = (|| {
            file.write_all(&desired)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    };
    write().map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// A short-lived workspace lock outside .ebe, which clean can detach while holding it.
pub(crate) fn lifecycle_lock(root: &Path) -> Result<File, String> {
    named_lock(root, "workspace-lifecycle")
}

/// Coordinate CLI dependency edits with cleanup of their workspace state.
pub fn dependency_lock(root: &Path) -> Result<File, String> {
    named_lock(root, "workspace-dependencies")
}

pub(crate) fn named_lock(root: &Path, name: &str) -> Result<File, String> {
    let path = transport::endpoint(root, name).with_extension("coordination");
    transport::secure_dir(&path)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    file.lock()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::builds_read;

    #[test]
    fn a_build_depends_on_the_variables_its_tools_read_only() {
        for name in ["PATH", "CC", "CC_aarch64_apple_ios", "CFLAGS", "SDKROOT", "DEVELOPER_DIR", "RUSTFLAGS", "CARGO_HOME", "EBE_HOME", "EBE_SHARED_CACHE", "IPHONEOS_DEPLOYMENT_TARGET", "ANDROID_NDK_HOME", "PKG_CONFIG_PATH", "BINDGEN_EXTRA_CLANG_ARGS"] {
            assert!(builds_read(name), "{name}");
        }
        for name in ["TERM", "TERM_SESSION_ID", "HYPERFINE_RANDOMIZED_ENVIRONMENT_OFFSET", "VSCODE_PID", "SHLVL", "PWD", "OLDPWD", "_", "EBE_PROGRESS", "EBE_DAEMON_IDLE_SECS", "SSH_AUTH_SOCK"] {
            assert!(!builds_read(name), "{name}");
        }
    }
}
