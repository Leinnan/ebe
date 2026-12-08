//! Compiler daemons for each workspace configuration. Editors and command-line clients talk
//! to them over Unix domain sockets or authenticated loopback connections on Windows.

pub mod client;
pub mod configuration;
mod lsp;
mod lsp_bridge;
pub mod proto;
pub mod server;
pub mod transport;
