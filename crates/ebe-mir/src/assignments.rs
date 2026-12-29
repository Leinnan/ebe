//! Values given to a local that nothing reads: each is overwritten, or the function ends.
//!
//! A backward pass over the blocks finds, for each local, whether its value may still be read
//! at each point. Only what certainly holds is reported: a local whose address goes anywhere
//! but to a comparison or a formatting of it can be read where this pass cannot see, and one
//! whose type has a destructor is read by it.

use std::collections::{HashMap, HashSet};

use ebe_sema::scope::Env;
use ebe_sema::ty::{Code, DiagData, Diagnostic, Span, Ty};

use crate::mir::*;
use crate::needs_drop;

type Locals = HashSet<LocalIdx>;

/// The warnings about one body.
pub fn unused(body: &Body, env: &Env) -> Vec<Diagnostic> {
    let mut candidates = candidates(body, env);
    if candidates.is_empty() {
        return Vec::new();
    }
    for local in borrowed_elsewhere(body) {
        candidates.remove(&local);
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    // A local that nothing reads at all is an unused variable, which is said of it once.
    let mut read = Locals::new();
    for block in &body.blocks {
        block.stmts.iter().for_each(|stmt| stmt_uses(stmt, &mut |l| _ = read.insert(l)));
        term_uses(&block.term, &mut |l| _ = read.insert(l));
    }
    candidates.retain(|l| read.contains(l));

    let order = postorder(body);
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut bits = vec![None; body.locals.len()];
    for (bit, local) in candidates.iter().enumerate() {
        bits[*local as usize] = Some(bit as u32);
    }
    let none = Live::none(&bits, candidates.len());
    let live_in = live_in(body, &order, &none);
    // by the place in the source: code written once can be lowered more than once, as a
    // `defer` is, and is unused only if every copy of it is
    let mut found: HashMap<(Span, LocalIdx), bool> = HashMap::new();
    let mut note = |span: Span, local: LocalIdx, is_read: bool| {
        *found.entry((span, local)).or_insert(true) &= !is_read;
    };
    for &index in &order {
        let block = &body.blocks[index];
        let mut live = live_out(block, &live_in, &none);
        if let Term::Call { dest, target: Some(_), .. } = &block.term
            && dest.proj.is_empty()
            && candidates.contains(&dest.local)
        {
            note(block.term_span, dest.local, live.contains(dest.local));
            live.set(dest.local, false);
        }
        term_uses(&block.term, &mut |l| live.set(l, true));
        for (stmt, span) in block.stmts.iter().zip(&block.spans).rev() {
            if let Some(local) = stmt_defines(stmt) {
                if candidates.contains(&local) {
                    note(*span, local, live.contains(local));
                }
                live.set(local, false);
            }
            stmt_uses(stmt, &mut |l| live.set(l, true));
        }
    }

    let mut out: Vec<Diagnostic> = found
        .into_iter()
        .filter(|((span, _), dead)| *dead && *span != (0, 0))
        .filter_map(|((span, local), _)| {
            let decl = &body.locals[local as usize];
            let name = decl.name.as_deref()?;
            let message =
                format!("the value assigned to `{name}` is never read; remove the assignment or use the value");
            let data = DiagData { name: Some(name.to_string()), ..Default::default() };
            Some(Diagnostic::warning(Code::UnusedAssignment, span, message).with_data(data))
        })
        .collect();
    out.sort_by_key(|d| d.span);
    out
}

/// The variables of the program whose values are plain: nothing runs when one is dropped.
fn candidates(body: &Body, env: &Env) -> Locals {
    body.locals
        .iter()
        .enumerate()
        .skip(1 + body.arg_count as usize)
        .filter(|(_, decl)| {
            decl.name.as_deref().is_some_and(|n| !n.starts_with('_') && n != "self")
                && decl.span != (0, 0)
                && decl.ty != Ty::Unit
                && !decl.ty.has_param()
                && !decl.ty.has_proj()
                && !needs_drop(&decl.ty, env)
        })
        .map(|(i, _)| i as LocalIdx)
        .collect()
}

/// The locals a reference to which is kept, or handed to code that might keep it.
fn borrowed_elsewhere(body: &Body) -> Locals {
    // the temporaries that hold a reference to a local, and the local
    let mut temporaries: HashMap<LocalIdx, LocalIdx> = HashMap::new();
    let mut kept = Locals::new();
    for block in &body.blocks {
        for stmt in &block.stmts {
            if let Stmt::Assign(dest, Rvalue::Ref(place)) = stmt
                && !place.proj.contains(&Proj::Deref)
            {
                if dest.proj.is_empty() && body.locals[dest.local as usize].name.is_none() {
                    // one temporary that is given two addresses is not followed
                    if temporaries
                        .insert(dest.local, place.local)
                        .is_some_and(|was| was != place.local)
                    {
                        kept.insert(place.local);
                    }
                } else {
                    kept.insert(place.local);
                }
            }
        }
    }
    if temporaries.is_empty() {
        return kept;
    }
    // A comparison or a formatting reads through the reference and keeps none of it.
    let mut escapes = |local: LocalIdx| {
        if let Some(of) = temporaries.get(&local) {
            kept.insert(*of);
        }
    };
    for block in &body.blocks {
        for stmt in &block.stmts {
            stmt_uses(stmt, &mut escapes);
        }
        match &block.term {
            Term::Call { callee: Callee::Glue(..) | Callee::Order(..), .. } => {}
            term => term_uses(term, &mut escapes),
        }
    }
    kept
}

/// The local the statement gives a new value to as a whole.
fn stmt_defines(stmt: &Stmt) -> Option<LocalIdx> {
    match stmt {
        Stmt::Assign(dest, _) if dest.proj.is_empty() => Some(dest.local),
        _ => None,
    }
}

fn place_uses(place: &Place, f: &mut impl FnMut(LocalIdx)) {
    f(place.local);
    for proj in &place.proj {
        if let Proj::Index(index) = proj {
            f(*index);
        }
    }
}

fn operand_uses(operand: &Operand, f: &mut impl FnMut(LocalIdx)) {
    if let Operand::Copy(place) | Operand::Move(place) = operand {
        place_uses(place, f);
    }
}

/// Calls `f` with each local the statement reads. Writing a part of a local counts, since
/// the rest of the value stays.
fn stmt_uses(stmt: &Stmt, f: &mut impl FnMut(LocalIdx)) {
    let Stmt::Assign(dest, rvalue) = stmt else { return };
    if !dest.proj.is_empty() {
        place_uses(dest, f);
    }
    match rvalue {
        Rvalue::Use(a)
        | Rvalue::UnOp(_, a)
        | Rvalue::Cast(a, ..)
        | Rvalue::Repeat(a, _)
        | Rvalue::DataPtr(a)
        | Rvalue::Unsize(a, ..) => {
            operand_uses(a, f);
        }
        Rvalue::Ref(place) | Rvalue::Discriminant(place) | Rvalue::Len(place) => {
            place_uses(place, f)
        }
        Rvalue::BinOp(_, a, b)
        | Rvalue::MakeSlice { ptr: a, len: b }
        | Rvalue::PtrOffset { ptr: a, offset: b, .. } => {
            operand_uses(a, f);
            operand_uses(b, f);
        }
        Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
            fields.iter().for_each(|a| operand_uses(a, f))
        }
        Rvalue::Atomic { ptr, args, .. } => {
            operand_uses(ptr, f);
            args.iter().for_each(|a| operand_uses(a, f));
        }
        Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => {
            args.iter().for_each(|a| operand_uses(a, f))
        }
        Rvalue::FrameAddress => {}
    }
}

fn term_uses(term: &Term, f: &mut impl FnMut(LocalIdx)) {
    match term {
        Term::Switch { value, .. } => operand_uses(value, f),
        Term::Call { callee, args, dest, .. } => {
            if let Callee::Ptr(callee) | Callee::Value(callee) = callee {
                operand_uses(callee, f);
            }
            args.iter().for_each(|a| operand_uses(a, f));
            if !dest.proj.is_empty() {
                place_uses(dest, f);
            }
        }
        Term::Return => f(RETURN),
        // a candidate has no destructor, so dropping it reads nothing
        Term::Goto(_) | Term::Unreachable | Term::Drop { .. } => {}
    }
}

/// The blocks that can run, each after those it leads to, loops aside. Going backwards in
/// this order, the pass settles in a few rounds.
fn postorder(body: &Body) -> Vec<usize> {
    let mut seen = vec![false; body.blocks.len()];
    let mut order = Vec::with_capacity(body.blocks.len());
    // a block is taken twice: to push what follows it, and after all of that to be listed
    let mut stack = vec![(0, false)];
    while let Some((block, followed)) = stack.pop() {
        if followed {
            order.push(block);
        } else if !std::mem::replace(&mut seen[block], true) {
            stack.push((block, true));
            body.blocks[block].term.for_each_successor(|next| stack.push((next as usize, false)));
        }
    }
    order
}

/// Which of the candidates may still be read: one bit for each, since large functions have
/// many blocks and locals.
#[derive(Clone)]
struct Live<'a> {
    /// The bit of each local that is a candidate.
    bits: &'a [Option<u32>],
    words: Vec<u64>,
}

impl<'a> Live<'a> {
    fn none(bits: &'a [Option<u32>], count: usize) -> Live<'a> {
        Live { bits, words: vec![0; count.div_ceil(64)] }
    }

    fn set(&mut self, local: LocalIdx, live: bool) {
        if let Some(bit) = self.bits[local as usize] {
            let (word, mask) = ((bit / 64) as usize, 1 << (bit % 64));
            match live {
                true => self.words[word] |= mask,
                false => self.words[word] &= !mask,
            }
        }
    }

    fn contains(&self, local: LocalIdx) -> bool {
        self.bits[local as usize]
            .is_some_and(|bit| self.words[(bit / 64) as usize] & (1 << (bit % 64)) != 0)
    }
}

/// The candidates that may be read after the end of `block`, before its terminator writes.
fn live_out<'a>(block: &Block, live_in: &[Live<'a>], none: &Live<'a>) -> Live<'a> {
    let mut live = none.clone();
    block.term.for_each_successor(|next| {
        for (word, more) in live.words.iter_mut().zip(&live_in[next as usize].words) {
            *word |= more;
        }
    });
    live
}

fn live_in<'a>(body: &Body, order: &[usize], none: &Live<'a>) -> Vec<Live<'a>> {
    let mut live_in = vec![none.clone(); body.blocks.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for &index in order {
            let block = &body.blocks[index];
            let mut live = live_out(block, &live_in, none);
            if let Term::Call { dest, target: Some(_), .. } = &block.term
                && dest.proj.is_empty()
            {
                live.set(dest.local, false);
            }
            term_uses(&block.term, &mut |l| live.set(l, true));
            for stmt in block.stmts.iter().rev() {
                if let Some(local) = stmt_defines(stmt) {
                    live.set(local, false);
                }
                stmt_uses(stmt, &mut |l| live.set(l, true));
            }
            if live.words != live_in[index].words {
                live_in[index] = live;
                changed = true;
            }
        }
    }
    live_in
}
