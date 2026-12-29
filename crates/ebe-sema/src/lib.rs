//! Semantic analysis for Ebe: item trees, package scopes, name resolution and type checking.

pub mod cfg;
pub mod check;
pub mod consteval;
pub mod dependencies;
mod exhaust;
pub mod hir;
pub mod ide;
mod infer;
pub mod item_tree;
pub mod layout;
pub mod schema_check;
pub mod scope;
pub mod std_paths;
pub use ebe_target as target;
pub mod traits;
pub mod ty;

pub use check::{
    FileCheck, IdeRef, IncludeFile, IncludeReader, Symbol, check_file, check_file_for_ide,
    hidden_types, no_includes,
};
pub use scope::{Env, PackageInput, PackageScope, build_package, package_deps};
pub use ty::{DefId, Diagnostic, FileId, Lit, Severity, Span, Ty};
