//! The machine programs are built for.
//!
//! A process builds for one target, chosen before any work starts: the machine the compiler
//! runs on unless `ebe build --target` names another. What `#[cfg(..)]` sees, how wide
//! `usize` is and how big a pointer is all follow it.
//!
//! A target is a processor, an operating system and, where one system has several kinds,
//! what tells them apart ([`Env`]). Code that needs to know about the machine asks the
//! target, never `cfg!(target_os = ..)`, which answers for the machine the compiler was
//! built for.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// The processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Arch {
    Aarch64,
    X86_64,
    Wasm32,
}

/// The operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Os {
    Macos,
    Linux,
    Windows,
    Ios,
    Android,
    /// A browser (or node), through Emscripten.
    Emscripten,
}

/// What tells apart two targets of one system and processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Env {
    /// The system has one kind.
    None,
    /// Linux with glibc.
    Gnu,
    /// Linux with musl.
    Musl,
    /// Windows with Microsoft's C runtime and linker.
    Msvc,
    /// The iOS simulator of a Mac, not a phone.
    Simulator,
    /// A browser build with threads, on shared memory.
    Threads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Target {
    pub arch: Arch,
    pub os: Os,
    pub env: Env,
}

impl Default for Target {
    fn default() -> Self {
        Target::host()
    }
}

static CURRENT: OnceLock<Target> = OnceLock::new();

impl Target {
    /// WebAssembly in a browser (or node), through Emscripten.
    pub const WASM32_EMSCRIPTEN: Target =
        Target { arch: Arch::Wasm32, os: Os::Emscripten, env: Env::None };
    /// [`Target::WASM32_EMSCRIPTEN`] with threads: the program's memory is shared between
    /// web workers. A project asks for it with `threads = true` in `[native.emscripten]`.
    pub const WASM32_EMSCRIPTEN_THREADS: Target =
        Target { arch: Arch::Wasm32, os: Os::Emscripten, env: Env::Threads };
    /// An iPhone or iPad.
    pub const IOS: Target = Target { arch: Arch::Aarch64, os: Os::Ios, env: Env::None };
    /// The iOS simulator of a Mac with Apple's processor.
    pub const IOS_SIMULATOR: Target =
        Target { arch: Arch::Aarch64, os: Os::Ios, env: Env::Simulator };
    /// A 64-bit ARM phone or tablet with Android.
    pub const ANDROID: Target = Target { arch: Arch::Aarch64, os: Os::Android, env: Env::None };

    /// The targets `--target` takes besides the host, under their first names.
    pub const OTHERS: [Target; 4] =
        [Target::WASM32_EMSCRIPTEN, Target::IOS, Target::IOS_SIMULATOR, Target::ANDROID];

    /// The machine the compiler runs on. A compiler built for a machine not listed here
    /// would take itself for Linux on x86-64; none is built for one.
    pub const fn host() -> Target {
        let arch = if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 };
        if cfg!(target_os = "macos") {
            Target { arch, os: Os::Macos, env: Env::None }
        } else if cfg!(target_os = "windows") {
            Target { arch, os: Os::Windows, env: Env::Msvc }
        } else if cfg!(target_env = "musl") {
            Target { arch, os: Os::Linux, env: Env::Musl }
        } else {
            Target { arch, os: Os::Linux, env: Env::Gnu }
        }
    }

    /// The name `--target` takes and build directories carry: `host` for the machine the
    /// compiler runs on, the [triple](Target::triple) for another.
    pub fn name(self) -> &'static str {
        if self.is_host() {
            "host"
        } else if self == Target::WASM32_EMSCRIPTEN_THREADS {
            // a name apart, so that its build directory and caches are too
            "wasm32-emscripten-threads"
        } else {
            self.triple()
        }
    }

    /// Whether programs for the target can start threads: every system can, and the browser
    /// only in a build with shared memory.
    pub fn has_threads(self) -> bool {
        !self.is_wasm() || self.env == Env::Threads
    }

    /// The target written out, as `aarch64-apple-ios-sim`.
    pub fn triple(self) -> &'static str {
        match (self.arch, self.os, self.env) {
            (Arch::Wasm32, ..) | (_, Os::Emscripten, _) => "wasm32-emscripten",
            (Arch::Aarch64, Os::Macos, _) => "aarch64-apple-darwin",
            (Arch::X86_64, Os::Macos, _) => "x86_64-apple-darwin",
            (Arch::Aarch64, Os::Linux, Env::Musl) => "aarch64-unknown-linux-musl",
            (Arch::Aarch64, Os::Linux, _) => "aarch64-unknown-linux-gnu",
            (Arch::X86_64, Os::Linux, Env::Musl) => "x86_64-unknown-linux-musl",
            (Arch::X86_64, Os::Linux, _) => "x86_64-unknown-linux-gnu",
            (Arch::Aarch64, Os::Windows, _) => "aarch64-pc-windows-msvc",
            (Arch::X86_64, Os::Windows, _) => "x86_64-pc-windows-msvc",
            (Arch::Aarch64, Os::Ios, Env::Simulator) => "aarch64-apple-ios-sim",
            (Arch::Aarch64, Os::Ios, _) => "aarch64-apple-ios",
            (Arch::X86_64, Os::Ios, _) => "x86_64-apple-ios",
            (Arch::Aarch64, Os::Android, _) => "aarch64-linux-android",
            (Arch::X86_64, Os::Android, _) => "x86_64-linux-android",
        }
    }

    /// What Rust and cargo call the target.
    pub fn rust_triple(self) -> &'static str {
        if self.is_wasm() { "wasm32-unknown-emscripten" } else { self.triple() }
    }

    /// The target `--target name` asks for: `host`, the host's own triple, or one of
    /// [`Target::OTHERS`] by its triple or a short name.
    pub fn parse(name: &str) -> Option<Target> {
        let host = Target::host();
        match name {
            "host" => Some(host),
            "wasm32-unknown-emscripten" | "wasm" | "web" => Some(Target::WASM32_EMSCRIPTEN),
            "wasm32-emscripten-threads" => Some(Target::WASM32_EMSCRIPTEN_THREADS),
            "ios" | "iphone" => Some(Target::IOS),
            "ios-sim" | "ios-simulator" => Some(Target::IOS_SIMULATOR),
            "android" => Some(Target::ANDROID),
            _ if name == host.triple() => Some(host),
            _ => Target::OTHERS.into_iter().find(|t| t.triple() == name),
        }
    }

    /// The names `--target` takes, for a message that lists them.
    pub fn names() -> String {
        let mut out = "`host`".to_string();
        let last = Target::OTHERS.len() - 1;
        for (i, t) in Target::OTHERS.into_iter().enumerate() {
            out.push_str(if i == last { " and " } else { ", " });
            out.push_str(&format!("`{}`", t.triple()));
        }
        out
    }

    pub fn is_host(self) -> bool {
        self == Target::host()
    }

    pub fn is_wasm(self) -> bool {
        self.arch == Arch::Wasm32
    }

    /// macOS or iOS: Darwin underneath, Mach-O files, frameworks, Objective-C.
    pub fn is_apple(self) -> bool {
        matches!(self.os, Os::Macos | Os::Ios)
    }

    pub fn is_macos(self) -> bool {
        self.os == Os::Macos
    }

    pub fn is_ios(self) -> bool {
        self.os == Os::Ios
    }

    /// The iOS simulator rather than a phone.
    pub fn is_simulator(self) -> bool {
        self.env == Env::Simulator
    }

    pub fn is_android(self) -> bool {
        self.os == Os::Android
    }

    /// A phone or tablet: iOS (the simulator too) or Android.
    pub fn is_mobile(self) -> bool {
        matches!(self.os, Os::Ios | Os::Android)
    }

    pub fn is_windows(self) -> bool {
        self.os == Os::Windows
    }

    /// Linux itself, not Android and not the browser.
    pub fn is_linux(self) -> bool {
        self.os == Os::Linux
    }

    /// A system whose kernel interface or C library is Linux's: Linux, Android, and the
    /// browser, where Emscripten's C library is musl's.
    pub fn is_linux_like(self) -> bool {
        matches!(self.os, Os::Linux | Os::Android | Os::Emscripten)
    }

    /// Bytes in a pointer and in a `usize`.
    pub fn pointer_bytes(self) -> u64 {
        match self.arch {
            Arch::Aarch64 | Arch::X86_64 => 8,
            Arch::Wasm32 => 4,
        }
    }

    /// What `#[cfg(os = "..")]` compares with. The browser answers `"linux"`, whose C
    /// library Emscripten's (from musl) is; `arch = "wasm32"` tells it apart.
    pub fn cfg_os(self) -> &'static str {
        match self.os {
            Os::Macos => "macos",
            Os::Linux | Os::Emscripten => "linux",
            Os::Windows => "windows",
            Os::Ios => "ios",
            Os::Android => "android",
        }
    }

    /// What `#[cfg(family = "..")]` compares with: `"windows"` for Windows, `"unix"` for
    /// every other system.
    pub fn cfg_family(self) -> &'static str {
        match self.os {
            Os::Windows => "windows",
            Os::Macos | Os::Linux | Os::Ios | Os::Android | Os::Emscripten => "unix",
        }
    }

    /// What `#[cfg(arch = "..")]` compares with.
    pub fn cfg_arch(self) -> &'static str {
        match self.arch {
            Arch::Aarch64 => "aarch64",
            Arch::X86_64 => "x86_64",
            Arch::Wasm32 => "wasm32",
        }
    }

    /// What ends the name of a program's file.
    pub fn exe_suffix(self) -> &'static str {
        if self.is_windows() { ".exe" } else { "" }
    }

    /// The extension of a shared library.
    pub fn dylib_ext(self) -> &'static str {
        match self.os {
            Os::Macos | Os::Ios => "dylib",
            Os::Windows => "dll",
            Os::Linux | Os::Android | Os::Emscripten => "so",
        }
    }
}

/// Build for `target` from now on. Only the first call counts, and it must come before the
/// compiler does anything that depends on the target; a later call for another target fails.
pub fn set(target: Target) -> Result<(), String> {
    let now = *CURRENT.get_or_init(|| target);
    if now == target {
        Ok(())
    } else {
        Err(format!("this process already builds for {}, not {}", now.name(), target.name()))
    }
}

/// The target this process builds for.
pub fn current() -> Target {
    CURRENT.get().copied().unwrap_or_default()
}

/// Bytes in a pointer and in a `usize` on the current target.
pub fn pointer_bytes() -> u64 {
    current().pointer_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_build_with_threads_has_a_name_of_its_own() {
        let threads = Target::WASM32_EMSCRIPTEN_THREADS;
        assert_eq!(Target::parse(threads.name()), Some(threads));
        assert_ne!(threads.name(), Target::WASM32_EMSCRIPTEN.name());
        assert_eq!(threads.triple(), Target::WASM32_EMSCRIPTEN.triple());
        assert!(threads.has_threads() && !Target::WASM32_EMSCRIPTEN.has_threads());
        assert!(Target::host().has_threads());
    }

    #[test]
    fn names_are_read_back() {
        assert_eq!(Target::parse("host"), Some(Target::host()));
        assert_eq!(Target::parse(Target::host().triple()), Some(Target::host()));
        assert_eq!(Target::host().name(), "host");
        for target in Target::OTHERS {
            assert_eq!(Target::parse(target.triple()), Some(target));
            assert_eq!(target.name(), target.triple());
            assert!(!target.is_host());
        }
        assert_eq!(Target::parse("web"), Some(Target::WASM32_EMSCRIPTEN));
        assert_eq!(Target::parse("wasm32-unknown-emscripten"), Some(Target::WASM32_EMSCRIPTEN));
        assert_eq!(Target::parse("ios"), Some(Target::IOS));
        assert_eq!(Target::parse("ios-sim"), Some(Target::IOS_SIMULATOR));
        assert_eq!(Target::parse("android"), Some(Target::ANDROID));
        assert_eq!(Target::parse("amiga"), None);
        assert_eq!(
            Target::names(),
            "`host`, `wasm32-emscripten`, `aarch64-apple-ios`, `aarch64-apple-ios-sim` and `aarch64-linux-android`"
        );
    }

    #[test]
    fn what_cfg_sees() {
        let seen =
            |t: Target| (t.cfg_os(), t.cfg_family(), t.cfg_arch(), t.is_apple(), t.is_linux_like());
        assert_eq!(seen(Target::WASM32_EMSCRIPTEN), ("linux", "unix", "wasm32", false, true));
        assert_eq!(seen(Target::IOS), ("ios", "unix", "aarch64", true, false));
        assert_eq!(seen(Target::IOS_SIMULATOR), ("ios", "unix", "aarch64", true, false));
        assert_eq!(seen(Target::ANDROID), ("android", "unix", "aarch64", false, true));
        let mac = Target { arch: Arch::Aarch64, os: Os::Macos, env: Env::None };
        assert_eq!(seen(mac), ("macos", "unix", "aarch64", true, false));
        let windows = Target { arch: Arch::X86_64, os: Os::Windows, env: Env::Msvc };
        assert_eq!(seen(windows), ("windows", "windows", "x86_64", false, false));
        assert_eq!((windows.exe_suffix(), windows.dylib_ext()), (".exe", "dll"));
        assert_eq!((Target::IOS.dylib_ext(), Target::ANDROID.dylib_ext()), ("dylib", "so"));
        assert_eq!(Target::WASM32_EMSCRIPTEN.pointer_bytes(), 4);
        assert_eq!(Target::ANDROID.pointer_bytes(), 8);
        assert!(Target::IOS_SIMULATOR.is_simulator() && Target::IOS_SIMULATOR.is_mobile());
        assert_eq!(Target::WASM32_EMSCRIPTEN.rust_triple(), "wasm32-unknown-emscripten");
        assert_eq!(Target::IOS_SIMULATOR.rust_triple(), "aarch64-apple-ios-sim");
    }
}
