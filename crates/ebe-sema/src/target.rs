//! The machine programs are built for.
//!
//! A process builds for one target, chosen before any work starts: the machine the compiler
//! runs on unless `ebe build --target` names another. What `#[cfg(..)]` sees, how wide
//! `usize` is and how big a pointer is all follow it.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    /// The machine the compiler runs on.
    #[default]
    Host,
    /// WebAssembly in a browser (or node), through Emscripten.
    Wasm32Emscripten,
}

static CURRENT: OnceLock<Target> = OnceLock::new();

impl Target {
    /// The name `--target` takes.
    pub fn name(self) -> &'static str {
        match self {
            Target::Host => "host",
            Target::Wasm32Emscripten => "wasm32-emscripten",
        }
    }

    pub fn parse(name: &str) -> Option<Target> {
        match name {
            "host" => Some(Target::Host),
            "wasm32-emscripten" | "wasm32-unknown-emscripten" | "wasm" | "web" => Some(Target::Wasm32Emscripten),
            _ => None,
        }
    }

    pub fn is_host(self) -> bool {
        self == Target::Host
    }

    pub fn is_wasm(self) -> bool {
        self == Target::Wasm32Emscripten
    }

    /// Bytes in a pointer and in a `usize`.
    pub fn pointer_bytes(self) -> u64 {
        match self {
            Target::Host => 8,
            Target::Wasm32Emscripten => 4,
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
