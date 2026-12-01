//! Wire protocol between the daemon and its clients.
//!
//! A connection starts with one JSON line from the client (`Hello`) and one JSON line back
//! (`HelloReply`). After that an `lsp` connection carries plain LSP JSON-RPC, and a `cli` or
//! `control` connection carries one JSON request line and one JSON response line.

use std::path::PathBuf;

use ebe_engine::{Counters, Timings};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Lsp,
    Cli,
    /// `status` and `stop` only, from a client of any compiler build: how `ebe daemon status`
    /// and `ebe clean` reach the daemons of the other builds that serve the workspace.
    Control,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub version: String,
    pub channel: Channel,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HelloReply {
    pub ok: bool,
    pub version: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    Check,
    Build {
        #[serde(default)]
        options: ebe_engine::BuildOptions,
        /// Which programs of the project.
        #[serde(default)]
        bins: ebe_engine::Bins,
    },
    /// Build a patch of what changed since the last hot build of a program, for the running
    /// program to load: `patch` in the response, or `restart` with why it cannot be patched.
    #[serde(rename = "hot-patch")]
    HotPatch {
        #[serde(default)]
        options: ebe_engine::BuildOptions,
        #[serde(default)]
        bins: ebe_engine::Bins,
    },
    /// Build the executable that runs the project's tests.
    Test { #[serde(default)] options: ebe_engine::BuildOptions },
    Fmt { paths: Vec<PathBuf>, check: bool },
    /// Describe the public items of the project's packages, for `ebe doc`.
    /// Describe packages for `ebe doc`.
    Doc { scope: ebe_engine::DocScope },
    /// Answer once the workspace on disk is no longer at revision `after` (what a build
    /// reported in `Response::revision`), with the new revision: how `ebe watch` learns that
    /// there is something to build. The answer may take as long as the files stay as they are.
    Watch { after: u64 },
    Status,
    Stop,
    Clean,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireDiagnostic {
    pub path: PathBuf,
    pub span: (u32, u32),
    pub error: bool,
    pub message: String,
    /// Related places in the same file, each with what it has to do with the problem.
    #[serde(default)]
    pub notes: Vec<((u32, u32), String)>,
    /// What kind of problem it is: `unknown-name`, `unused-variable`, ...
    #[serde(default)]
    pub code: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Response {
    pub diagnostics: Vec<WireDiagnostic>,
    /// Path of the built executable.
    pub output: Option<PathBuf>,
    /// Every program built, by name.
    #[serde(default)]
    pub outputs: Vec<(String, PathBuf)>,
    /// The shared library of `[lib]`, when it was built.
    #[serde(default)]
    pub libraries: Vec<PathBuf>,
    /// Failure not tied to a source location.
    pub error: Option<String>,
    /// Stage executions caused by this request.
    pub counters: Option<Counters>,
    /// Where the daemon spent its time on this request.
    #[serde(default)]
    pub timings: Option<Timings>,
    /// Files rewritten (or that would be rewritten) by `fmt`.
    pub changed: Vec<PathBuf>,
    /// The tests in a test executable, in the order of the numbers that select them.
    #[serde(default)]
    pub tests: Vec<ebe_engine::TestInfo>,
    pub info: Option<String>,
    /// What `doc` found to document.
    #[serde(default)]
    pub docs: Option<ebe_engine::Docs>,
    /// The disk revision a build was made from, or that `watch` saw.
    #[serde(default)]
    pub revision: Option<u64>,
    /// The patch a `hot-patch` request made.
    #[serde(default)]
    pub patch: Option<ebe_engine::HotPatch>,
    /// Why a `hot-patch` request could not patch the running program.
    #[serde(default)]
    pub restart: Option<String>,
}
