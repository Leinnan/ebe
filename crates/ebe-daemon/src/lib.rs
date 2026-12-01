//! The Ebe daemon: one long-lived process per workspace that owns the compiler engine and the
//! redb cache. Editors (through `ebe lsp`) and the command line are thin clients that talk to
//! it over a Unix domain socket, or on Windows over an authenticated loopback connection.

pub mod client;
mod lsp;
pub mod proto;
pub mod server;
pub mod transport;
