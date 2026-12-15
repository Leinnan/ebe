//! MIR for Ebe: lowering from typed HIR, move checking and drop elaboration.

pub mod analysis;
pub mod build;
pub mod const_eval;
pub mod dynamic;
pub mod glue;
pub mod inspect;
pub mod mir;
pub mod mono;
pub mod passes;
pub mod reflect;
pub mod schema_info;

pub use build::{DISCR_TY, LangItems, Source};
pub use glue::GlueLang;
pub use mir::*;
pub use mono::{Collected, Instance, Item, fn_value, needs_drop};

use ebe_sema::hir;
use ebe_sema::scope::Env;
use ebe_sema::ty::Diagnostic;

/// Lower a type-checked function body to MIR and run move checking on it.
pub fn lower(body: &hir::Body, env: &Env, source: &Source) -> (Body, Vec<Diagnostic>) {
    let (mut mir, mut diags, moves, once) = build::lower_body_with_moves(body, env, source, LangItems::find(env).as_ref());
    diags.extend(analysis::analyze_with_moves(&mut mir, &moves, &once));
    (mir, diags)
}

/// Lower a type-checked function body reusing pre-fetched `LangItems` across bodies in one file.
pub fn lower_with_lang(
    body: &hir::Body,
    env: &Env,
    source: &Source,
    lang: Option<&LangItems>,
) -> (Body, Vec<Diagnostic>) {
    let (mut mir, mut diags, moves, once) = build::lower_body_with_moves(body, env, source, lang);
    diags.extend(analysis::analyze_with_moves(&mut mir, &moves, &once));
    (mir, diags)
}
