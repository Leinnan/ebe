//! MIR for Ebe: lowering from typed HIR, move checking and drop elaboration.

pub mod analysis;
pub mod assignments;
pub mod borrows;
pub mod build;
pub mod const_eval;
pub mod dynamic;
pub mod glue;
pub mod inline;
pub mod inspect;
pub mod mir;
pub mod mono;
pub mod passes;
pub mod reflect;
pub mod schema_info;
pub mod sroa;
pub mod stale;

pub use build::{DISCR_TY, LangItems, Source};
pub use glue::GlueLang;
pub use mir::*;
pub use mono::{Collected, Instance, Item, fn_value, needs_drop};

use ebe_sema::hir;
use ebe_sema::scope::Env;
use ebe_sema::ty::{Diagnostic, Severity};

/// Lower a type-checked function body to MIR and run move checking on it.
pub fn lower(body: &hir::Body, env: &Env, source: &Source) -> (Body, Vec<Diagnostic>) {
    let lang = LangItems::find(env);
    let (mir, diags, _) = lower_with_lang(body, env, source, lang.as_ref());
    (mir, diags)
}

/// What could not be said of a body without knowing what the functions it calls do.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pending {
    /// For [borrows].
    pub borrows: bool,
    /// For [stale].
    pub stale: bool,
}

/// Lower a type-checked function body reusing pre-fetched `LangItems` across bodies in one file.
/// Then report the references that certainly dangle or may be stale, as far as the signatures
/// of the called functions tell. The flag says that what a called function does could matter as well.
pub fn lower_with_lang(
    body: &hir::Body,
    env: &Env,
    source: &Source,
    lang: Option<&LangItems>,
) -> (Body, Vec<Diagnostic>, Pending) {
    let (mut mir, mut diags, moves, once, used_up) =
        build::lower_body_with_moves(body, env, source, lang);
    let mut found = analysis::analyze_with_moves(&mut mir, &moves, &once);
    // where the value went, when that was into a call of itself
    for (span, note) in found.iter_mut().flat_map(|d| &mut d.notes) {
        if used_up.contains(span) {
            *note = note.replacen(
                "the value was moved here",
                "this call of the `once` closure used it up",
                1,
            );
        }
    }
    diags.extend(found);
    let mut pending = Pending::default();
    if !diags.iter().any(|d| d.severity == Severity::Error) {
        let closure_env = lang.map(|l| l.closure_env);
        let (found, more) =
            borrows::check(&mir, env, closure_env, &mut |id| borrows::declared(env, id));
        diags.extend(found);
        // a warning, so only of interest in the project's own files
        pending.borrows = more;
        if source.is_project() {
            match stale::check(&mir, env, closure_env, [0; 32], &mut |_| None) {
                stale::Verdict::Found(found) => diags.extend(found),
                stale::Verdict::Needs(_) => pending.stale = true,
            }
        }
    }
    (mir, diags, pending)
}
