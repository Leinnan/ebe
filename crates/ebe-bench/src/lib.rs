//! Measures how long Ebe and cargo take to build and check the same projects.
//!
//! A project exists as an Ebe port and a Rust port. Each is copied to a temporary directory,
//! built or checked in a handful of situations (from nothing, with nothing changed, after an
//! edit), and the wall-clock times are written to a report. See `benchmarks/README.md`.

pub mod alloc;
pub mod generate;
pub mod measure;
pub mod project;
pub mod report;
pub mod scenario;
pub mod tool;
