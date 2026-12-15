//! Canonical OpenAPI 3.1 intermediate representation, JSON/YAML spanned parser,
//! deterministic OpenAPI 3.1 emitter, compile-time Thompson NFA regex compiler,
//! and structural breaking-change diffing.

pub mod codegen_ebe;
pub mod diff;
pub mod emit;
pub mod ir;
pub mod nfa;
pub mod parse;
pub mod value;

#[cfg(test)]
mod tests;

pub use codegen_ebe::{SourceMap, SynthesizedEbe, lower_to_ebe};
pub use diff::{Change, ChangeKind, DiffReport, diff_docs};
pub use emit::{emit_json, emit_schema_json, emit_yaml};
pub use ir::*;
pub use parse::{ParseError, ParseOutput, parse_openapi};
