//! The hash `ebe inspect diff` compares functions by: what a function does, whatever lines
//! it is on, whichever file of its package it is in and in whatever order the file's items
//! are written.
//!
//! [crate::build::code_hash] is not that hash. It decides whether the code of a function has
//! to be generated again, and code changes when a line above the function is added: the
//! place a panic reports is a constant of the code, and the ids of the definitions it
//! mentions are in the names of its symbols.

use ebe_mir::mir::{Body, Callee, Const, Operand, Rvalue, Stmt, Term};
use ebe_sema::ty::{DefId, FileId, Span};

/// What a place a panic reports is replaced by.
const LOCATION: &str = "<location>";

/// The hash of `body` as a hex string. `name` gives the name a definition keeps when it is
/// moved (see [crate::inspect::build_symbol_ids]).
pub(crate) fn behavior_hash(body: &Body, name: &dyn Fn(DefId) -> Option<String>) -> String {
    let mut body = body.clone();
    forget_locations(&mut body);
    body.span = (0, 0);
    body.lines = Default::default();
    for local in &mut body.locals {
        local.span = (0, 0);
        local.name = None;
    }
    for block in &mut body.blocks {
        block.spans.iter_mut().for_each(|span| *span = (0, 0));
        block.term_span = (0, 0);
    }
    stable_hash(&body, name)
}

/// The hash of anything that mentions definitions, with each named as `name` says.
pub(crate) fn stable_hash(
    value: &impl std::fmt::Debug,
    name: &dyn Fn(DefId) -> Option<String>,
) -> String {
    let text = name_definitions(&format!("{value:?}"), name);
    ebe_cache::hex(&ebe_cache::hash(text.as_bytes()))
}

/// Replace the places panics report (`src/main.ebe:12`, a `str` constant made when the
/// statement on that line was lowered) by one text. A constant is such a place when it
/// names the line its own statement is on, so a string the program wrote stays what it is
/// unless it happens to say where it stands.
fn forget_locations(body: &mut Body) {
    if body.lines.file.is_empty() {
        return;
    }
    let lines = body.lines.clone();
    let is_here = |text: &str, span: Span| {
        text.strip_prefix(lines.file.as_str())
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|line| line.parse::<u32>().ok())
            .is_some_and(|line| line == lines.line_of(span.0))
    };
    let forget = |operand: &mut Operand, span: Span| {
        if let Operand::Const(Const::Str(text)) = operand
            && is_here(text, span)
        {
            *text = LOCATION.to_string();
        }
    };
    for block in &mut body.blocks {
        for (stmt, &span) in block.stmts.iter_mut().zip(&block.spans) {
            if let Stmt::Assign(_, rvalue) = stmt {
                for_each_operand(rvalue, |operand| forget(operand, span));
            }
        }
        let span = block.term_span;
        match &mut block.term {
            Term::Switch { value, .. } => forget(value, span),
            Term::Call { callee, args, .. } => {
                if let Callee::Ptr(function) | Callee::Value(function) = callee {
                    forget(function, span);
                }
                args.iter_mut().for_each(|arg| forget(arg, span));
            }
            Term::Goto(_) | Term::Return | Term::Unreachable | Term::Drop { .. } => {}
        }
    }
}

fn for_each_operand(rvalue: &mut Rvalue, mut f: impl FnMut(&mut Operand)) {
    match rvalue {
        Rvalue::Use(a)
        | Rvalue::UnOp(_, a)
        | Rvalue::Cast(a, _, _)
        | Rvalue::Repeat(a, _)
        | Rvalue::DataPtr(a)
        | Rvalue::Unsize(a, ..) => f(a),
        Rvalue::BinOp(_, a, b) => {
            f(a);
            f(b);
        }
        Rvalue::Aggregate { fields: operands, .. } | Rvalue::Array(operands) => {
            operands.iter_mut().for_each(f)
        }
        Rvalue::MakeSlice { ptr, len } => {
            f(ptr);
            f(len);
        }
        Rvalue::PtrOffset { ptr, offset, .. } => {
            f(ptr);
            f(offset);
        }
        Rvalue::Atomic { ptr, args, .. } => {
            f(ptr);
            args.iter_mut().for_each(f);
        }
        Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => args.iter_mut().for_each(f),
        Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) | Rvalue::FrameAddress => {}
    }
}

/// `text` is the `Debug` form of a value; every `DefId { file: FileId(3), index: 7 }` in it
/// is replaced by the name of that definition. One that has no name stays as it is.
fn name_definitions(text: &str, name: &dyn Fn(DefId) -> Option<String>) -> String {
    const OPEN: &str = "DefId { file: FileId(";
    const MIDDLE: &str = "), index: ";
    const CLOSE: &str = " }";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let parsed = (|| {
            let (file, after) = after.split_once(MIDDLE)?;
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            let index = after[..digits].parse::<u32>().ok()?;
            let after = after[digits..].strip_prefix(CLOSE)?;
            Some((DefId { file: FileId(file.parse().ok()?), index }, after))
        })();
        match parsed.and_then(|(def, after)| name(def).map(|name| (name, after))) {
            Some((name, after)) => {
                out.push_str("Def(");
                out.push_str(&name);
                out.push(')');
                rest = after;
            }
            None => {
                out.push_str(OPEN);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_are_named_and_unknown_ones_are_kept() {
        let def = |file, index| DefId { file: FileId(file), index };
        let text = format!("{:?}", (def(3, 7), "between", def(4, 1), vec![def(3, 7)]));
        let named = name_definitions(&text, &|d| (d == def(3, 7)).then(|| "pkg::f".to_string()));
        assert_eq!(
            named,
            "(Def(pkg::f), \"between\", DefId { file: FileId(4), index: 1 }, [Def(pkg::f)])"
        );
    }
}
