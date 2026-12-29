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
    words: usize,
    /// Three packed bitsets stored back-to-back in one allocation:
    /// `[0..words]` = init, `[words..2*words]` = uninit, `[2*words..3*words]` = moved.
    bits: Vec<u64>,
}

impl State {
    fn new_all_uninit(n: usize) -> Self {
        let words = n.div_ceil(64);
        let mut bits = vec![0u64; words * 3];
        if words > 0 {
            for w in &mut bits[words..2 * words] {
                *w = !0u64;
            }
            let rem = n % 64;
            if rem != 0 {
                bits[2 * words - 1] = (1u64 << rem) - 1;
            }
        }
        State { words, bits }
    }

    #[inline]
    fn is_init(&self, l: LocalIdx) -> bool {
        let i = l as usize;
        (self.bits[i >> 6] & (1u64 << (i & 63))) != 0
    }

    #[inline]
    fn is_uninit(&self, l: LocalIdx) -> bool {
        let i = l as usize;
        (self.bits[self.words + (i >> 6)] & (1u64 << (i & 63))) != 0
    }

    #[inline]
    fn is_moved(&self, l: LocalIdx) -> bool {
        let i = l as usize;
        (self.bits[2 * self.words + (i >> 6)] & (1u64 << (i & 63))) != 0
    }

    fn join(&mut self, other: &State) -> bool {
        let mut changed = false;
        for (a, &b) in self.bits.iter_mut().zip(&other.bits) {
            let next = *a | b;
            if next != *a {
                *a = next;
                changed = true;
            }
        }
        changed
    }

    #[inline]
    fn set_init(&mut self, l: LocalIdx) {
        let i = l as usize;
        let w = i >> 6;
        let mask = 1u64 << (i & 63);
        self.bits[w] |= mask;
        self.bits[self.words + w] &= !mask;
        self.bits[2 * self.words + w] &= !mask;
    }

    #[inline]
    fn set_moved(&mut self, l: LocalIdx) {
        let i = l as usize;
        let w = i >> 6;
        let mask = 1u64 << (i & 63);
        self.bits[w] &= !mask;
        self.bits[self.words + w] |= mask;
        self.bits[2 * self.words + w] |= mask;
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
        Rvalue::Use(op)
        | Rvalue::UnOp(_, op)
        | Rvalue::Cast(op, _, _)
        | Rvalue::DataPtr(op)
        | Rvalue::Repeat(op, _)
        | Rvalue::Unsize(op, ..) => operand_uses(op, out),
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
        Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => {
            args.iter().for_each(|a| operand_uses(a, out))
        }
        Rvalue::Aggregate { fields, .. } => fields.iter().for_each(|f| operand_uses(f, out)),
        Rvalue::Array(elems) => elems.iter().for_each(|f| operand_uses(f, out)),
        Rvalue::FrameAddress => {}
    }
}

/// Uses performed by a statement (appended into `uses`), and the whole local it initialises, if any.
fn stmt_effects(stmt: &Stmt, uses: &mut Vec<(LocalIdx, UseKind)>) -> Option<LocalIdx> {
    uses.clear();
    match stmt {
        Stmt::Assign(dest, rv) => {
            rvalue_uses(rv, uses);
            if dest.proj.is_empty() {
                Some(dest.local)
            } else {
                place_uses(dest, uses);
                None
            }
        }
        Stmt::Forget(l) => {
            uses.push((*l, UseKind::Move));
            None
        }
        Stmt::StorageDead(_) => None,
    }
}

fn term_effects(term: &Term, uses: &mut Vec<(LocalIdx, UseKind)>) -> Option<LocalIdx> {
    uses.clear();
    match term {
        Term::Switch { value, .. } => {
            operand_uses(value, uses);
            None
        }
        Term::Call { callee, args, dest, .. } => {
            if let Callee::Ptr(op) | Callee::Value(op) = callee {
                operand_uses(op, uses);
            }
            args.iter().for_each(|a| operand_uses(a, uses));
            if dest.proj.is_empty() {
                Some(dest.local)
            } else {
                place_uses(dest, uses);
                None
            }
        }
        Term::Drop { place, .. } => {
            if place.proj.is_empty() {
                // The decision whether this drop runs is made by elaboration; afterwards the
                // local is gone either way.
                uses.push((place.local, UseKind::Move));
            } else {
                place_uses(place, uses);
            }
            None
        }
        Term::Goto(_) | Term::Return | Term::Unreachable => None,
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

fn collect_move_sites(body: &Body) -> Vec<(LocalIdx, Span)> {
    let mut move_sites = Vec::new();
    let mut uses = Vec::new();
    for block in &body.blocks {
        for (stmt, &span) in block.stmts.iter().zip(&block.spans) {
            stmt_effects(stmt, &mut uses);
            move_sites.extend(
                uses.iter().filter(|(_, kind)| *kind == UseKind::Move).map(|(l, _)| (*l, span)),
            );
        }
        let whole_drop = matches!(&block.term, Term::Drop { place, .. } if place.proj.is_empty());
        if !whole_drop {
            term_effects(&block.term, &mut uses);
            move_sites.extend(
                uses.iter()
                    .filter(|(_, kind)| *kind == UseKind::Move)
                    .map(|(l, _)| (*l, block.term_span)),
            );
        }
    }
    move_sites
}

pub fn analyze(body: &mut Body) -> Vec<Diagnostic> {
    analyze_with_moves(body, &[], &[])
}

/// As [analyze]. `moves` says where the source moves each local (the span of the expression
/// that names it), so that two moves of one local in one statement are reported at the
/// operands and not at the whole statement. `once` lists the assignments to variables of a
/// `let` without a value that are not `mut`: one to a variable that may have its value
/// already is an error.
pub(crate) fn analyze_with_moves(
    body: &mut Body,
    moves: &[(LocalIdx, Span)],
    once: &[crate::build::OnceAssign],
) -> Vec<Diagnostic> {
    let n = body.locals.len();
    let mut entry = State::new_all_uninit(n);
    for l in 1..=body.arg_count {
        entry.set_init(l);
    }

    // --- fixpoint ---------------------------------------------------------------------------
    let n_blocks = body.blocks.len();
    let mut in_states: Vec<Option<State>> = vec![None; n_blocks];
    in_states[0] = Some(entry);
    let mut work: std::collections::VecDeque<BlockIdx> =
        std::collections::VecDeque::with_capacity(n_blocks);
    let mut in_work = vec![0u64; n_blocks.div_ceil(64)];
    work.push_back(0);
    in_work[0] |= 1;
    let mut uses: Vec<(LocalIdx, UseKind)> = Vec::with_capacity(16);
    let mut state = State::new_all_uninit(n);
    while let Some(b) = work.pop_front() {
        let bi = b as usize;
        in_work[bi >> 6] &= !(1u64 << (bi & 63));
        let existing = in_states[bi].as_ref().expect("visited block has a state");
        state.bits.copy_from_slice(&existing.bits);
        let block = &body.blocks[bi];
        for stmt in &block.stmts {
            let init = stmt_effects(stmt, &mut uses);
            apply(&mut state, &uses, init);
        }
        let init = term_effects(&block.term, &mut uses);
        apply(&mut state, &uses, init);
        block.term.for_each_successor(|succ| {
            let si = succ as usize;
            let changed = match &mut in_states[si] {
                Some(existing) => existing.join(&state),
                slot @ None => {
                    *slot = Some(state.clone());
                    true
                }
            };
            if changed {
                let word = &mut in_work[si >> 6];
                let mask = 1u64 << (si & 63);
                if (*word & mask) == 0 {
                    *word |= mask;
                    work.push_back(succ);
                }
            }
        });
    }

    // --- diagnostics and drop decisions -----------------------------------------------------
    // Computed lazily only if an actual use-of-moved-value diagnostic is emitted.
    let mut move_sites: Option<Vec<(LocalIdx, Span)>> = None;
    let mut diags = Vec::new();
    let mut reported: HashSet<(LocalIdx, Span)> = HashSet::new();
    let mut again: Vec<Diagnostic> = Vec::new();
    let mut assigned_again = |state: &State, block: usize, stmt: usize| {
        for assign in once.iter().filter(|a| a.block as usize == block && a.stmt == stmt) {
            if state.is_init(assign.local)
                && let Some(name) = &body.locals[assign.local as usize].name
                && !again.iter().any(|d| d.span == assign.span)
            {
                again.push(Diagnostic::error(
                    assign.span,
                    format!("cannot assign to `{name}` a second time: it is not declared `mut`"),
                ));
            }
        }
    };
    let mut decisions: HashMap<BlockIdx, DropDecision> = HashMap::new();
    let mut flagged: BTreeSet<LocalIdx> = BTreeSet::new();
    let mut has_dead_drop = false;
    let mut has_unreachable = false;
    let zero_sized = |ty: &Ty| matches!(ty, Ty::Unit | Ty::Never | Ty::Error);

    for (b, block) in body.blocks.iter().enumerate() {
        let Some(existing) = in_states[b].as_ref() else {
            has_unreachable = true;
            continue;
        };
        state.bits.copy_from_slice(&existing.bits);
        let mut check = |state: &State, uses: &[(LocalIdx, UseKind)], span: Span, is_drop: bool| {
            for (l, kind) in uses {
                // The implicit drop at scope exit is not a user-visible use.
                if is_drop && *kind == UseKind::Move {
                    continue;
                }
                let i = *l as usize;
                if !state.is_uninit(*l) || zero_sized(&body.locals[i].ty) {
                    continue;
                }
                if !reported.insert((*l, span)) {
                    continue;
                }
                let name = body.locals[i].name.clone();
                let moved = state.is_moved(*l);
                let init = state.is_init(*l);
                let msg = match (name, moved, init) {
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
                    let sites = move_sites.get_or_insert_with(|| collect_move_sites(body));
                    // the move that reaches this use: the last one written before it, or the
                    // use itself when a loop brings the moved value back around
                    let before = sites.iter().filter(|(local, at)| local == l && at.0 < span.0);
                    match before.max_by_key(|(_, at)| at.0) {
                        Some((_, at)) => diag = diag.with_note(*at, "the value was moved here"),
                        None if sites.contains(&(*l, span)) => {
                            diag = diag.with_note(
                                span,
                                "the value was moved here, the previous time around the loop",
                            );
                        }
                        None => {}
                    }
                }
                diags.push(diag);
            }
            // The operands of one statement are evaluated in order, and a move by an earlier
            // one leaves nothing for a later one: `take(d, d)`, `(d, d)`, `[d, d]`. The state
            // above is the one from before the statement and cannot see that.
            if is_drop {
                return;
            }
            for (at, (l, kind)) in uses.iter().enumerate() {
                if *kind != UseKind::Move {
                    continue;
                }
                let i = *l as usize;
                if state.is_uninit(*l) || zero_sized(&body.locals[i].ty) {
                    continue;
                }
                let earlier =
                    uses[..at].iter().any(|(other, kind)| other == l && *kind == UseKind::Move);
                if earlier || !uses[at + 1..].iter().any(|(other, _)| other == l) {
                    continue;
                }
                // the expressions of this statement that move the local, in source order: the
                // first is where the value went, the next is the use that finds it gone
                let mut inside: Vec<Span> = moves
                    .iter()
                    .filter(|(local, at)| local == l && span.0 <= at.0 && at.1 <= span.1)
                    .map(|(_, at)| *at)
                    .collect();
                inside.sort_unstable();
                inside.dedup();
                let first = inside.first().copied().unwrap_or(span);
                let second = inside.get(1).copied().unwrap_or(span);
                if !reported.insert((*l, second)) {
                    continue;
                }
                let msg = match &body.locals[i].name {
                    Some(n) => format!("use of moved value `{n}`"),
                    None => "use of a moved temporary value".to_string(),
                };
                diags.push(
                    Diagnostic::error(second, msg).with_note(first, "the value was moved here"),
                );
            }
        };
        for (at, (stmt, span)) in block.stmts.iter().zip(&block.spans).enumerate() {
            let init = stmt_effects(stmt, &mut uses);
            let is_forget = matches!(stmt, Stmt::Forget(_));
            check(&state, &uses, *span, is_forget);
            if !once.is_empty() {
                assigned_again(&state, b, at);
            }
            apply(&mut state, &uses, init);
        }
        term_effects(&block.term, &mut uses);
        let whole_drop = matches!(&block.term, Term::Drop { place, .. } if place.proj.is_empty());
        check(&state, &uses, block.term_span, whole_drop);
        if !once.is_empty() {
            assigned_again(&state, b, block.stmts.len());
        }
        if let Term::Drop { place, .. } = &block.term
            && place.proj.is_empty()
        {
            let decision = match (state.is_init(place.local), state.is_uninit(place.local)) {
                (true, false) => DropDecision::Live,
                (true, true) => {
                    flagged.insert(place.local);
                    DropDecision::Flag
                }
                _ => {
                    has_dead_drop = true;
                    DropDecision::Dead
                }
            };
            decisions.insert(b as BlockIdx, decision);
        }
    }

    diags.append(&mut again);

    // --- elaboration ------------------------------------------------------------------------
    if flagged.is_empty() {
        if has_unreachable || has_dead_drop {
            for b in 0..n_blocks {
                if in_states[b].is_none() {
                    let block = &mut body.blocks[b];
                    block.stmts.clear();
                    block.spans.clear();
                    block.term = Term::Unreachable;
                } else if has_dead_drop
                    && let Term::Drop { place, target } = &body.blocks[b].term
                    && place.proj.is_empty()
                    && decisions.get(&(b as BlockIdx)).copied().unwrap_or(DropDecision::Dead)
                        == DropDecision::Dead
                {
                    body.blocks[b].term = Term::Goto(*target);
                }
            }
        }
        return diags;
    }

    let mut flags: BTreeMap<LocalIdx, LocalIdx> = BTreeMap::new();
    for l in &flagged {
        body.locals.push(LocalDecl {
            ty: Ty::Bool,
            name: None,
            span: body.locals[*l as usize].span,
        });
        flags.insert(*l, body.locals.len() as LocalIdx - 1);
    }
    let set_flag = |flag: LocalIdx, value: bool| {
        Stmt::Assign(Place::local(flag), Rvalue::Use(Operand::Const(Const::Bool(value))))
    };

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
            let init = stmt_effects(&stmt, &mut uses);
            stmts.push(stmt);
            spans.push(sp);
            for &(l, kind) in &uses {
                if kind == UseKind::Move
                    && let Some(flag) = flags.get(&l)
                {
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
        let init = term_effects(&term, &mut uses);
        let is_whole_drop = matches!(&term, Term::Drop { place, .. } if place.proj.is_empty());
        if !is_whole_drop {
            for &(l, kind) in &uses {
                if kind == UseKind::Move
                    && let Some(flag) = flags.get(&l)
                {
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
