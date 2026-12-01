//! Move checking and drop elaboration.
//!
//! A forward dataflow analysis tracks, for every local, whether it may be initialised and
//! whether it may be uninitialised (never assigned, or moved out). From that we
//!
//! * report uses of moved or uninitialised values, and
//! * rewrite the drops scheduled by the builder: drops of definitely-moved values are removed,
//!   drops of definitely-live values stay, and the rest are guarded by a runtime drop flag.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ebe_sema::ty::{Diagnostic, Span, Ty};

use crate::mir::*;

#[derive(Clone, PartialEq)]
struct State {
    init: Vec<bool>,
    uninit: Vec<bool>,
    /// The local was moved out (as opposed to never initialised); only for diagnostics.
    moved: Vec<bool>,
}

impl State {
    fn join(&mut self, other: &State) -> bool {
        let mut changed = false;
        for i in 0..self.init.len() {
            for (a, b) in [
                (&mut self.init[i], other.init[i]),
                (&mut self.uninit[i], other.uninit[i]),
                (&mut self.moved[i], other.moved[i]),
            ] {
                if b && !*a {
                    *a = true;
                    changed = true;
                }
            }
        }
        changed
    }

    fn set_init(&mut self, l: LocalIdx) {
        self.init[l as usize] = true;
        self.uninit[l as usize] = false;
        self.moved[l as usize] = false;
    }

    fn set_moved(&mut self, l: LocalIdx) {
        self.init[l as usize] = false;
        self.uninit[l as usize] = true;
        self.moved[l as usize] = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum UseKind {
    Read,
    Move,
}

fn place_uses(place: &Place, out: &mut Vec<(LocalIdx, UseKind)>) {
    out.push((place.local, UseKind::Read));
    for p in &place.proj {
        if let Proj::Index(i) = p {
            out.push((*i, UseKind::Read));
        }
    }
}

fn operand_uses(op: &Operand, out: &mut Vec<(LocalIdx, UseKind)>) {
    match op {
        Operand::Copy(p) => place_uses(p, out),
        Operand::Move(p) => {
            place_uses(p, out);
            out.push((p.local, UseKind::Move));
        }
        Operand::Const(_) => {}
    }
}

fn rvalue_uses(rv: &Rvalue, out: &mut Vec<(LocalIdx, UseKind)>) {
    match rv {
        Rvalue::Use(op) | Rvalue::UnOp(_, op) | Rvalue::Cast(op, _, _) | Rvalue::DataPtr(op) | Rvalue::Repeat(op, _) => {
            operand_uses(op, out)
        }
        Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => place_uses(p, out),
        Rvalue::BinOp(_, a, b) => {
            operand_uses(a, out);
            operand_uses(b, out);
        }
        Rvalue::MakeSlice { ptr, len } => {
            operand_uses(ptr, out);
            operand_uses(len, out);
        }
        Rvalue::PtrOffset { ptr, offset, .. } => {
            operand_uses(ptr, out);
            operand_uses(offset, out);
        }
        Rvalue::Atomic { ptr, args, .. } => {
            operand_uses(ptr, out);
            args.iter().for_each(|a| operand_uses(a, out));
        }
        Rvalue::Int { args, .. } => args.iter().for_each(|a| operand_uses(a, out)),
        Rvalue::Aggregate { fields, .. } => fields.iter().for_each(|f| operand_uses(f, out)),
        Rvalue::Array(elems) => elems.iter().for_each(|f| operand_uses(f, out)),
    }
}

/// Uses performed by a statement, and the whole local it initialises, if any.
fn stmt_effects(stmt: &Stmt) -> (Vec<(LocalIdx, UseKind)>, Option<LocalIdx>) {
    let mut uses = Vec::new();
    match stmt {
        Stmt::Assign(dest, rv) => {
            rvalue_uses(rv, &mut uses);
            if dest.proj.is_empty() {
                (uses, Some(dest.local))
            } else {
                place_uses(dest, &mut uses);
                (uses, None)
            }
        }
        Stmt::Forget(l) => {
            uses.push((*l, UseKind::Move));
            (uses, None)
        }
    }
}

fn term_effects(term: &Term) -> (Vec<(LocalIdx, UseKind)>, Option<LocalIdx>) {
    let mut uses = Vec::new();
    match term {
        Term::Switch { value, .. } => {
            operand_uses(value, &mut uses);
            (uses, None)
        }
        Term::Call { callee, args, dest, .. } => {
            if let Callee::Ptr(op) | Callee::Value(op) = callee {
                operand_uses(op, &mut uses);
            }
            args.iter().for_each(|a| operand_uses(a, &mut uses));
            if dest.proj.is_empty() {
                (uses, Some(dest.local))
            } else {
                place_uses(dest, &mut uses);
                (uses, None)
            }
        }
        Term::Drop { place, .. } => {
            if place.proj.is_empty() {
                // The decision whether this drop runs is made by elaboration; afterwards the
                // local is gone either way.
                uses.push((place.local, UseKind::Move));
            } else {
                place_uses(place, &mut uses);
            }
            (uses, None)
        }
        Term::Goto(_) | Term::Return | Term::Unreachable => (uses, None),
    }
}

fn apply(state: &mut State, uses: &[(LocalIdx, UseKind)], init: Option<LocalIdx>) {
    for (l, kind) in uses {
        if *kind == UseKind::Move {
            state.set_moved(*l);
        }
    }
    if let Some(l) = init {
        state.set_init(l);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum DropDecision {
    Dead,
    Live,
    Flag,
}

pub fn analyze(body: &mut Body) -> Vec<Diagnostic> {
    let n = body.locals.len();
    let mut entry = State { init: vec![false; n], uninit: vec![true; n], moved: vec![false; n] };
    for l in 1..=body.arg_count {
        entry.set_init(l);
    }

    // --- fixpoint ---------------------------------------------------------------------------
    let mut in_states: Vec<Option<State>> = vec![None; body.blocks.len()];
    in_states[0] = Some(entry);
    let mut work: Vec<BlockIdx> = vec![0];
    while let Some(b) = work.pop() {
        let mut state = in_states[b as usize].clone().expect("visited block has a state");
        let block = &body.blocks[b as usize];
        for stmt in &block.stmts {
            let (uses, init) = stmt_effects(stmt);
            apply(&mut state, &uses, init);
        }
        let (uses, init) = term_effects(&block.term);
        apply(&mut state, &uses, init);
        for succ in block.term.successors() {
            match &mut in_states[succ as usize] {
                Some(existing) => {
                    if existing.join(&state) {
                        work.push(succ);
                    }
                }
                slot @ None => {
                    *slot = Some(state.clone());
                    work.push(succ);
                }
            }
        }
    }

    // --- diagnostics and drop decisions -----------------------------------------------------
    // every place a named value is moved away from, to point at from a later use
    let mut move_sites: Vec<(LocalIdx, Span)> = Vec::new();
    for block in &body.blocks {
        let stmts = block.stmts.iter().zip(&block.spans).map(|(s, span)| (stmt_effects(s).0, *span));
        let whole_drop = matches!(&block.term, Term::Drop { place, .. } if place.proj.is_empty());
        let term = (!whole_drop).then(|| (term_effects(&block.term).0, block.term_span));
        for (uses, span) in stmts.chain(term) {
            move_sites.extend(
                uses.iter().filter(|(_, kind)| *kind == UseKind::Move).map(|(l, _)| (*l, span)),
            );
        }
    }
    let mut diags = Vec::new();
    let mut reported: HashSet<(LocalIdx, Span)> = HashSet::new();
    let mut decisions: HashMap<BlockIdx, DropDecision> = HashMap::new();
    let mut flagged: BTreeSet<LocalIdx> = BTreeSet::new();
    let zero_sized = |ty: &Ty| matches!(ty, Ty::Unit | Ty::Never | Ty::Error);

    for (b, block) in body.blocks.iter().enumerate() {
        let Some(mut state) = in_states[b].clone() else { continue };
        let mut check = |state: &State, uses: &[(LocalIdx, UseKind)], span: Span, is_drop: bool| {
            for (l, kind) in uses {
                // The implicit drop at scope exit is not a user-visible use.
                if is_drop && *kind == UseKind::Move {
                    continue;
                }
                let i = *l as usize;
                if !state.uninit[i] || zero_sized(&body.locals[i].ty) {
                    continue;
                }
                if !reported.insert((*l, span)) {
                    continue;
                }
                let name = body.locals[i].name.clone();
                let moved = state.moved[i];
                let msg = match (name, state.moved[i], state.init[i]) {
                    (Some(n), true, false) => format!("use of moved value `{n}`"),
                    (Some(n), true, true) => format!(
                        "use of possibly moved value `{n}`: it is moved on another path or in a previous loop iteration"
                    ),
                    (Some(n), false, false) => format!("`{n}` is used before it is initialised"),
                    (Some(n), false, true) => format!("`{n}` may be used before it is initialised"),
                    (None, _, _) => "use of a moved temporary value".to_string(),
                };
                let mut diag = Diagnostic::error(span, msg);
                if moved {
                    // the move that reaches this use: the last one written before it, or the
                    // use itself when a loop brings the moved value back around
                    let before = move_sites.iter().filter(|(local, at)| local == l && at.0 < span.0);
                    match before.max_by_key(|(_, at)| at.0) {
                        Some((_, at)) => diag = diag.with_note(*at, "the value was moved here"),
                        None if move_sites.contains(&(*l, span)) => {
                            diag = diag
                                .with_note(span, "the value was moved here, the previous time around the loop");
                        }
                        None => {}
                    }
                }
                diags.push(diag);
            }
        };
        for (stmt, span) in block.stmts.iter().zip(&block.spans) {
            let (uses, init) = stmt_effects(stmt);
            let is_forget = matches!(stmt, Stmt::Forget(_));
            check(&state, &uses, *span, is_forget);
            apply(&mut state, &uses, init);
        }
        let (uses, _) = term_effects(&block.term);
        let whole_drop = matches!(&block.term, Term::Drop { place, .. } if place.proj.is_empty());
        check(&state, &uses, block.term_span, whole_drop);
        if let Term::Drop { place, .. } = &block.term
            && place.proj.is_empty() {
                let i = place.local as usize;
                let decision = match (state.init[i], state.uninit[i]) {
                    (true, false) => DropDecision::Live,
                    (true, true) => {
                        flagged.insert(place.local);
                        DropDecision::Flag
                    }
                    _ => DropDecision::Dead,
                };
                decisions.insert(b as BlockIdx, decision);
            }
    }

    // --- elaboration ------------------------------------------------------------------------
    let mut flags: BTreeMap<LocalIdx, LocalIdx> = BTreeMap::new();
    for l in &flagged {
        body.locals.push(LocalDecl { ty: Ty::Bool, name: None, span: body.locals[*l as usize].span });
        flags.insert(*l, body.locals.len() as LocalIdx - 1);
    }
    let set_flag = |flag: LocalIdx, value: bool| {
        Stmt::Assign(Place::local(flag), Rvalue::Use(Operand::Const(Const::Bool(value))))
    };

    let n_blocks = body.blocks.len();
    for b in 0..n_blocks {
        if in_states[b].is_none() {
            let block = &mut body.blocks[b];
            block.stmts.clear();
            block.spans.clear();
            block.term = Term::Unreachable;
            continue;
        }
        let span = body.blocks[b].term_span;
        // statements
        let old_stmts = std::mem::take(&mut body.blocks[b].stmts);
        let old_spans = std::mem::take(&mut body.blocks[b].spans);
        let mut stmts = Vec::with_capacity(old_stmts.len());
        let mut spans = Vec::with_capacity(old_spans.len());
        if b == 0 {
            for (l, flag) in &flags {
                let is_arg = *l >= 1 && *l <= body.arg_count;
                stmts.push(set_flag(*flag, is_arg));
                spans.push(span);
            }
        }
        for (stmt, sp) in old_stmts.into_iter().zip(old_spans) {
            let (uses, init) = stmt_effects(&stmt);
            stmts.push(stmt);
            spans.push(sp);
            for (l, kind) in uses {
                if kind == UseKind::Move
                    && let Some(flag) = flags.get(&l) {
                        stmts.push(set_flag(*flag, false));
                        spans.push(sp);
                    }
            }
            if let Some(flag) = init.and_then(|l| flags.get(&l)) {
                stmts.push(set_flag(*flag, true));
                spans.push(sp);
            }
        }
        // terminator
        let term = body.blocks[b].term.clone();
        let (uses, init) = term_effects(&term);
        let is_whole_drop = matches!(&term, Term::Drop { place, .. } if place.proj.is_empty());
        if !is_whole_drop {
            for (l, kind) in &uses {
                if *kind == UseKind::Move
                    && let Some(flag) = flags.get(l) {
                        stmts.push(set_flag(*flag, false));
                        spans.push(span);
                    }
            }
        }
        let mut new_term = term.clone();
        match &term {
            Term::Call { callee, args, dest, target: Some(target) } => {
                if let Some(flag) = init.and_then(|l| flags.get(&l)) {
                    body.blocks.push(Block {
                        stmts: vec![set_flag(*flag, true)],
                        spans: vec![span],
                        term: Term::Goto(*target),
                        term_span: span,
                    });
                    let edge = body.blocks.len() as BlockIdx - 1;
                    new_term = Term::Call {
                        callee: callee.clone(),
                        args: args.clone(),
                        dest: dest.clone(),
                        target: Some(edge),
                    };
                }
            }
            Term::Drop { place, target } if place.proj.is_empty() => {
                match decisions.get(&(b as BlockIdx)).copied().unwrap_or(DropDecision::Dead) {
                    DropDecision::Dead => new_term = Term::Goto(*target),
                    DropDecision::Live => {
                        if let Some(flag) = flags.get(&place.local) {
                            stmts.push(set_flag(*flag, false));
                            spans.push(span);
                        }
                    }
                    DropDecision::Flag => {
                        let flag = flags[&place.local];
                        body.blocks.push(Block {
                            stmts: vec![set_flag(flag, false)],
                            spans: vec![span],
                            term: Term::Drop { place: place.clone(), target: *target },
                            term_span: span,
                        });
                        let drop_block = body.blocks.len() as BlockIdx - 1;
                        new_term = Term::Switch {
                            value: Operand::Copy(Place::local(flag)),
                            cases: vec![(0, *target)],
                            default: drop_block,
                        };
                    }
                }
            }
            _ => {}
        }
        let block = &mut body.blocks[b];
        block.stmts = stmts;
        block.spans = spans;
        block.term = new_term;
    }
    diags
}
