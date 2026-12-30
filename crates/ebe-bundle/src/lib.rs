//! Application metadata, PNG icon scaling, `.icns`/`.ico`/Windows `.res` emission, and
//! platform application bundling (`ebe bundle`).

pub mod android;
pub mod app;
pub mod bundle;
pub mod ios;
pub mod library;
pub mod metadata;
pub mod plist;
pub mod project;
pub mod signing;
