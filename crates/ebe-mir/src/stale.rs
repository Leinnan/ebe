//! Warns about a reference into the memory that a value owns, used after a call or an
//! assignment that may move or free that memory: `&v[0]`, then `v.push(x)`, then the
//! reference.
//!
//! This is a warning, because a call such as `push` does not always move the elements. It is a
//! *may* analysis: a change on one way to a use is enough. What it cannot follow is silent:
//! raw pointers in the function itself, `dyn` and function pointer calls, trait methods of
//! type parameters, `static`s, and references that are kept in collections.
//!
//! The state at a point lists what each local may point at. A target is a [Loc], a local or a
//! place reached from one, and whether the reference points at the place itself or into memory
//! that the value there owns. A change of a place marks every reference into its memory as
//! stale.
//!
//! The same pass makes the [Summary] of a function from its body: what it may change of what
//! its parameters refer to, and where its result points. Changes start at the two functions of
//! `core` that move and free memory, which `#[frees_argument]` marks.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use ebe_sema::dependencies::Reads;
use ebe_sema::item_tree::Memory;
use ebe_sema::scope::{AdtKind, Env, FnSig, is_core_package};
use ebe_sema::traits::may_borrow;
use ebe_sema::ty::{Code, DefId, Diagnostic, Span, Ty};
use serde::{Deserialize, Serialize};

use crate::borrows::{Step, is_loop_step, read_once, written_name};
use crate::mir::*;

/// A place, found from a local. A `Deref` step goes to what the reference there points at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Loc {
    base: LocalIdx,
    path: Vec<Step>,
}

impl Loc {
    fn local(base: LocalIdx) -> Loc {
        Loc { base, path: Vec::new() }
    }

    fn with(&self, step: Step) -> Loc {
        let mut loc = self.clone();
        loc.path.push(step);
        loc
    }

    /// Whether `other` is this place or a part that this place owns.
    fn owns(&self, other: &Loc) -> bool {
        self.base == other.base
            && other.path.starts_with(&self.path)
            && !other.path[self.path.len()..].contains(&Step::Deref)
    }
}

/// How a reference relates to its [Loc].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// The value that a parameter was given: the parameter is the base of the `Loc`, and its
    /// path leads to the part of the parameter.
    Same,
    /// It points at the place itself, which stays where it is.
    At,
    /// It points into memory that the value in the place owns, such as the elements of a `Vec`.
    In,
    /// It points into memory that an element of that memory owns, which does not move when
    /// the outer memory does.
    Under,
}

/// What happened to the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
enum Why {
    /// It may have moved or been freed.
    Moved,
    /// The values in it were dropped, by `clear`.
    Emptied,
    /// The value that owned it was dropped, mostly to assign another one.
    Replaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    span: Span,
    why: Why,
    by: Option<DefId>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    local: LocalIdx,
    /// Where in the value of `local` the reference is.
    vpath: Vec<Step>,
    kind: Kind,
    loc: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Info {
    /// Where the reference was taken.
    made: Span,
    stale: Option<Change>,
}

#[derive(Debug, Clone, Default)]
struct State {
    /// Sorted by key.
    held: Vec<(Key, Info)>,
    /// The places that have reserved room, so that growing is taken not to move them.
    roomy: BTreeSet<Loc>,
}

impl State {
    fn of(&self, local: LocalIdx) -> &[(Key, Info)] {
        let start = self.held.partition_point(|(k, _)| k.local < local);
        let len = self.held[start..].partition_point(|(k, _)| k.local == local);
        &self.held[start..start + len]
    }

    fn insert(&mut self, key: Key, info: Info) {
        match self.held.binary_search_by(|(k, _)| k.cmp(&key)) {
            Ok(at) => {
                let have = &mut self.held[at].1;
                have.stale = have.stale.or(info.stale);
                have.made = have.made.min(info.made);
            }
            Err(at) => self.held.insert(at, (key, info)),
        }
    }

    fn forget(&mut self, local: LocalIdx) {
        self.held.retain(|(k, _)| k.local != local);
    }

    /// The local gets another value: what was said of the old one no longer holds.
    fn overwritten(&mut self, local: LocalIdx) {
        self.held.retain(|(k, _)| k.kind == Kind::Same || k.loc.base != local);
        self.roomy.retain(|loc| loc.base != local);
    }

    /// The whole value of `from` moves to `to`.
    fn moved(&mut self, from: LocalIdx, to: &Loc) {
        let rename = |loc: &mut Loc| {
            if loc.base == from && !loc.path.contains(&Step::Deref) {
                let mut path = to.path.clone();
                path.append(&mut loc.path);
                *loc = Loc { base: to.base, path };
                true
            } else {
                false
            }
        };
        if self.held.iter().any(|(k, _)| k.loc.base == from && k.kind != Kind::Same) {
            for (mut key, info) in std::mem::take(&mut self.held) {
                if key.kind != Kind::Same {
                    rename(&mut key.loc);
                }
                self.insert(key, info);
            }
        }
        if self.roomy.iter().any(|loc| loc.base == from) {
            self.roomy = std::mem::take(&mut self.roomy)
                .into_iter()
                .map(|mut loc| {
                    rename(&mut loc);
                    loc
                })
                .collect();
        }
    }

    /// The locals, sorted, whose contents may still be read from the start of `block`: those
    /// that are read later, and those that one of them refers to.
    fn live_locals(&self, live: &Liveness, block: BlockIdx) -> Vec<LocalIdx> {
        let mut keep: Vec<LocalIdx> = Vec::new();
        let mut at = 0;
        while at < self.held.len() {
            let local = self.held[at].0.local;
            if live.at(block, local) {
                keep.push(local);
            }
            at += self.of(local).len();
        }
        let mut next = 0;
        while let Some(&local) = keep.get(next) {
            next += 1;
            for (key, _) in self.of(local) {
                let base = key.loc.base;
                if key.kind == Kind::At && !keep.contains(&base) && !self.of(base).is_empty() {
                    keep.push(base);
                }
            }
        }
        keep.sort_unstable();
        keep
    }

    /// Adds what may be so on another way here. Returns whether anything is new.
    fn join(&mut self, other: &State, live: impl Fn(LocalIdx) -> bool) -> bool {
        let mut changed = false;
        let mut new: Vec<(Key, Info)> = Vec::new();
        let mut at = 0;
        for (key, info) in other.held.iter().filter(|(k, _)| live(k.local)) {
            while at < self.held.len() && self.held[at].0 < *key {
                at += 1;
            }
            match self.held.get_mut(at) {
                Some((have_key, have)) if have_key == key => {
                    if have.stale.is_none() && info.stale.is_some() {
                        have.stale = info.stale;
                        changed = true;
                    }
                }
                _ => new.push((key.clone(), *info)),
            }
        }
        if !new.is_empty() {
            changed = true;
            self.held.append(&mut new);
            // two sorted runs, which the sort merges in one pass
            self.held.sort_by(|a, b| a.0.cmp(&b.0));
        }
        for loc in &other.roomy {
            changed |= self.roomy.insert(loc.clone());
        }
        changed
    }
}

/// What one value holds: where in it, what it points at, and since when.
type Held = Vec<(Vec<Step>, Kind, Loc, Info)>;

/// Where a reference in the result points.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct View {
    param: u32,
    /// The part of the argument it comes from.
    from: Vec<Step>,
    kind: Kind,
    /// For what is behind the reference there: the way from it.
    rest: Vec<Step>,
    /// Where in the result it is.
    to: Vec<Step>,
}

/// Memory that a call may move or free.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Touch {
    param: u32,
    from: Vec<Step>,
    /// The way from what the reference at `from` points at to the value that owns the memory.
    /// `None` when `from` holds a raw pointer to the memory itself.
    rest: Option<Vec<Step>>,
    why: Why,
}

/// What calls of a function may do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    changes: BTreeSet<Touch>,
    views: BTreeSet<View>,
}

/// The longest way into a parameter that a summary names. A function that calls itself on a
/// part of a value would otherwise name longer and longer ones.
const DEEPEST_PATH: usize = 4;

/// The functions whose summaries [summarize] and [check] may ask for.
pub fn callees(body: &Body, env: &Env) -> Vec<DefId> {
    let mut out = BTreeSet::new();
    // what a panic calls is not looked at
    let doomed = doomed(body);
    for (block, _) in body.blocks.iter().zip(doomed).filter(|(_, doomed)| !doomed) {
        let Term::Call { callee: Callee::Fn(id, _), .. } = &block.term else { continue };
        let Some(sig) = env.fn_sig(*id) else { continue };
        if sig.has_body && !sig.is_extern && worth_reading(env, sig) {
            out.insert(*id);
        }
    }
    out.into_iter().collect()
}

/// Only a function that can write through an argument, or give back a reference, is worth
/// reading: this also keeps allocation and formatting out of the recursion.
fn worth_reading(env: &Env, sig: &FnSig) -> bool {
    sig.params.iter().any(|(_, ty)| matches!(ty, Ty::Ref(_, true) | Ty::Ptr(_)))
        || may_borrow(env, &sig.ret)
}

/// The summaries a pass may use. `None` is a function nothing is known about yet.
pub type Resolver<'a> = dyn FnMut(DefId) -> Option<Summary> + 'a;

/// A use of a stale reference.
#[derive(Clone)]
struct Found {
    span: Span,
    made: Span,
    change: Change,
    loc: Loc,
    holder: LocalIdx,
}

struct Pass<'a, 'r, 'e> {
    body: &'a Body,
    env: &'a Env,
    closure_env: Option<DefId>,
    once: Vec<bool>,
    can_hold: Vec<Option<bool>>,
    resolve: &'r mut Resolver<'e>,
    /// Takes a function nothing is known about to change all it could, to see whether anything
    /// could be reported once it is known.
    hopeful: bool,
    /// The functions that were met and that nothing is known about.
    unknown: BTreeSet<DefId>,
    /// The block that is looked at, and what is known of the callee of each one.
    block: BlockIdx,
    calls: HashMap<BlockIdx, Option<Rc<Summary>>>,
    found: Option<Vec<Found>>,
    /// Collected for the summary of the body.
    changes: Option<BTreeMap<Touch, BTreeSet<BlockIdx>>>,
    views: Option<BTreeSet<View>>,
}

impl Pass<'_, '_, '_> {
    /// The types of the prefixes of a place are needed only to tell an array from a slice.
    fn prefix_ty(&self, place: &Place, len: usize) -> Ty {
        let prefix = Place { local: place.local, proj: place.proj[..len].to_vec() };
        place_ty(&self.body.locals, &prefix, self.env)
    }

    fn derefs(&self, place: &Place) -> bool {
        place.proj.iter().enumerate().any(|(i, p)| match p {
            Proj::Deref => true,
            Proj::Index(_) => !matches!(self.prefix_ty(place, i), Ty::Array(..)),
            _ => false,
        })
    }

    fn can_hold(&mut self, local: LocalIdx) -> bool {
        let (body, env) = (self.body, self.env);
        *self.can_hold[local as usize]
            .get_or_insert_with(|| may_borrow(env, &body.locals[local as usize].ty))
    }

    fn report(&mut self, holder: LocalIdx, span: Span, kind: Kind, loc: &Loc, info: Info) {
        if let (Some(found), Some(change)) = (&mut self.found, info.stale)
            && matches!(kind, Kind::In | Kind::Under)
        {
            found.push(Found { span, made: info.made, change, loc: loc.clone(), holder });
        }
    }

    /// The contents of a place, when they are tracked: the place is in a local's own storage.
    fn contents(state: &State, loc: &Loc) -> Held {
        if loc.path.contains(&Step::Deref) {
            return Vec::new();
        }
        let held = state
            .of(loc.base)
            .iter()
            .map(|(k, i)| (k.vpath.clone(), k.kind, k.loc.clone(), *i))
            .collect();
        loc.path.iter().fold(held, |held, step| step_into(held, *step))
    }

    /// Where a place is, and what its value holds. `true` beside a `Loc` says that the place
    /// is in memory that the value at the `Loc` owns.
    fn walk(
        &mut self,
        state: &State,
        place: &Place,
        span: Span,
    ) -> (Vec<(Loc, Option<Kind>)>, Held) {
        let mut locs = vec![(Loc::local(place.local), None)];
        let mut held: Held = state
            .of(place.local)
            .iter()
            .map(|(k, i)| (k.vpath.clone(), k.kind, k.loc.clone(), *i))
            .collect();
        for (at, proj) in place.proj.iter().enumerate() {
            let step = match proj {
                Proj::Field(i) => Step::Field(*i),
                Proj::VariantField(v, i) => Step::Variant(*v, *i),
                Proj::Index(_) if matches!(self.prefix_ty(place, at), Ty::Array(..)) => Step::Elem,
                Proj::Index(_) | Proj::Deref => Step::Deref,
            };
            if step != Step::Deref {
                for (loc, inside) in &mut locs {
                    if inside.is_none() {
                        loc.path.push(step);
                    }
                }
                held = step_into(held, step);
                continue;
            }
            // a `[T]` or `str` is never a raw pointer, and types are costly to work out
            let raw =
                matches!(proj, Proj::Deref) && matches!(self.prefix_ty(place, at), Ty::Ptr(_));
            let mut next: Vec<(Loc, Option<Kind>)> = Vec::new();
            for (vpath, kind, loc, info) in &held {
                if !(vpath.is_empty() || vpath[..] == [Step::Any]) {
                    continue;
                }
                if !raw {
                    self.report(place.local, span, *kind, loc, *info);
                }
                next.push(match kind {
                    Kind::Same => (loc.with(Step::Deref), None),
                    Kind::At => (loc.clone(), None),
                    Kind::In | Kind::Under => (loc.clone(), Some(*kind)),
                });
            }
            if next.is_empty() && raw {
                // a raw pointer in a field points into memory that the struct owns
                next = locs
                    .iter()
                    .filter(|(loc, inside)| {
                        inside.is_none() && matches!(loc.path.last(), Some(Step::Field(_)))
                    })
                    .map(|(loc, _)| {
                        (
                            Loc { base: loc.base, path: loc.path[..loc.path.len() - 1].to_vec() },
                            Some(Kind::In),
                        )
                    })
                    .collect();
            }
            if next.is_empty() {
                next = locs.iter().map(|(loc, inside)| (loc.with(Step::Deref), *inside)).collect();
            }
            next.dedup();
            locs = next;
            held = Vec::new();
            for (loc, inside) in &locs {
                if inside.is_none() {
                    held.extend(Self::contents(state, loc));
                }
            }
        }
        (locs, held)
    }

    /// What the value of `place` holds.
    fn read(&mut self, state: &State, place: &Place, span: Span) -> Held {
        let (locs, mut held) = self.walk(state, place, span);
        // a raw pointer in a field points into memory that the struct owns
        if held.is_empty()
            && !place.proj.is_empty()
            && matches!(place_ty(&self.body.locals, place, self.env), Ty::Ptr(_))
        {
            for (mut loc, inside) in locs {
                if inside.is_none() && matches!(loc.path.pop(), Some(Step::Field(_))) {
                    held.push((Vec::new(), Kind::In, loc, Info { made: span, stale: None }));
                }
            }
        }
        held
    }

    fn operand(&mut self, state: &State, op: &Operand, span: Span) -> Held {
        match op {
            Operand::Copy(p) | Operand::Move(p) => self.read(state, p, span),
            Operand::Const(_) => Vec::new(),
        }
    }

    fn write(&mut self, state: &mut State, dest: &Place, held: Held, span: Span) {
        let local = dest.local;
        // a reference that goes into the result is used by the caller
        if local == RETURN {
            for (_, kind, loc, info) in &held {
                self.report(RETURN, span, *kind, loc, *info);
            }
        }
        let prefix: Vec<Step> = dest
            .proj
            .iter()
            .map(|p| match p {
                Proj::Field(i) => Step::Field(*i),
                Proj::VariantField(v, i) => Step::Variant(*v, *i),
                Proj::Index(_) | Proj::Deref => Step::Elem,
            })
            .collect();
        state.held.retain(|(k, _)| k.local != local || !k.vpath.starts_with(&prefix));
        if held.is_empty()
            || !(matches!(self.body.locals[local as usize].ty, Ty::Ptr(_)) || self.can_hold(local))
        {
            return;
        }
        let view =
            matches!(self.body.locals[local as usize].ty, Ty::Ref(..) | Ty::Slice(..) | Ty::Str);
        for (vpath, kind, loc, info) in held {
            let mut whole = prefix.clone();
            whole.extend(vpath);
            // a reference holds the target itself, not somewhere inside
            if view && dest.proj.is_empty() && whole == [Step::Any] {
                whole.clear();
            }
            if whole.len() <= 4 && loc.path.len() <= 6 {
                state.insert(Key { local, vpath: whole, kind, loc }, info);
            }
        }
    }

    fn assign(&mut self, state: &mut State, dest: &Place, rv: &Rvalue, span: Span) {
        let through = self.derefs(dest);
        let mut held: Held = Vec::new();
        // the whole locals that move into the destination, and where in it
        let mut moves: Vec<(LocalIdx, Option<Step>)> = Vec::new();
        let mut field =
            |this: &mut Self, state: &State, op: &Operand, step: Option<Step>, held: &mut Held| {
                for (mut vpath, kind, loc, info) in this.operand(state, op, span) {
                    if let Some(step) = step {
                        vpath.insert(0, step);
                    }
                    held.push((vpath, kind, loc, info));
                }
                if let Operand::Move(p) = op {
                    moves.push((p.local, step));
                }
            };
        match rv {
            Rvalue::Use(op) => field(self, state, op, None, &mut held),
            Rvalue::Unsize(op, ..) => field(self, state, op, None, &mut held),
            Rvalue::DataPtr(op) | Rvalue::Cast(op, ..) => {
                held = self.operand(state, op, span);
                // the address taken out of a reference to a `dyn` value is what its method
                // is called with: the call itself only sees a raw pointer
                if let (Rvalue::DataPtr(_), Operand::Copy(p) | Operand::Move(p)) = (rv, op) {
                    let ty = operand_ty(&self.body.locals, op, self.env);
                    if matches!(&ty, Ty::Ref(inner, _) if matches!(**inner, Ty::Dyn(_))) {
                        self.given(state, p.local, &held, &ty, span);
                    }
                }
            }
            Rvalue::MakeSlice { ptr, len } => {
                field(self, state, ptr, None, &mut held);
                self.operand(state, len, span);
            }
            Rvalue::PtrOffset { ptr, offset, .. } => {
                held = self.operand(state, ptr, span);
                self.operand(state, offset, span);
            }
            Rvalue::Ref(place) => {
                let (locs, _) = self.walk(state, place, span);
                let made = Info { made: span, stale: None };
                held = locs
                    .into_iter()
                    .map(|(loc, k)| (Vec::new(), k.unwrap_or(Kind::At), loc, made))
                    .collect();
            }
            Rvalue::Aggregate { variant, fields, .. } => {
                for (i, op) in fields.iter().enumerate() {
                    let step = match variant {
                        Some(v) => Step::Variant(*v, i as u32),
                        None => Step::Field(i as u32),
                    };
                    field(self, state, op, Some(step), &mut held);
                }
            }
            Rvalue::Array(elems) => {
                for op in elems {
                    field(self, state, op, Some(Step::Elem), &mut held);
                }
            }
            Rvalue::Repeat(op, _) => field(self, state, op, Some(Step::Elem), &mut held),
            Rvalue::Discriminant(place) | Rvalue::Len(place) => {
                self.walk(state, place, span);
            }
            Rvalue::BinOp(_, a, b) => {
                self.operand(state, a, span);
                self.operand(state, b, span);
            }
            Rvalue::UnOp(_, a) => {
                self.operand(state, a, span);
            }
            Rvalue::Atomic { .. }
            | Rvalue::Int { .. }
            | Rvalue::Simd { .. }
            | Rvalue::FrameAddress => {}
        }
        if through {
            // a write through a reference is a use of it
            self.walk(state, dest, span);
        } else if dest.proj.is_empty() {
            state.overwritten(dest.local);
        }
        for (local, step) in moves {
            if local == dest.local || through {
                continue;
            }
            let mut to = Loc::local(dest.local);
            to.path.extend(dest.proj.iter().filter_map(|p| match p {
                Proj::Field(i) => Some(Step::Field(*i)),
                Proj::VariantField(v, i) => Some(Step::Variant(*v, *i)),
                _ => None,
            }));
            to.path.extend(step);
            state.moved(local, &to);
            for (_, kind, loc, _) in &mut held {
                if *kind != Kind::Same && loc.base == local && !loc.path.contains(&Step::Deref) {
                    let mut path = to.path.clone();
                    path.append(&mut loc.path);
                    *loc = Loc { base: to.base, path };
                }
            }
            state.forget(local);
        }
        if let Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) = rv
            && self.once[p.local as usize]
        {
            state.forget(p.local);
        }
        if !through {
            self.write(state, dest, held, span);
        }
    }

    /// The memory that the value at `loc` owns may be moved or freed, or its contents dropped.
    fn change(&mut self, state: &mut State, loc: &Loc, change: Change) {
        for (key, info) in state.held.iter_mut() {
            let hit = match key.kind {
                Kind::In => true,
                Kind::Under => change.why != Why::Moved,
                Kind::At | Kind::Same => false,
            };
            if hit
                && info.stale.is_none()
                && loc.owns(&key.loc)
                && !(change.why == Why::Moved
                    && state.roomy.iter().any(|r| r.owns(&key.loc) && key.loc.owns(r)))
            {
                info.stale = Some(change);
            }
        }
        let params = 1..=self.body.arg_count;
        if let Some(changes) = &mut self.changes
            && params.contains(&loc.base)
            && let Some(at) = loc.path.iter().position(|s| *s == Step::Deref)
        {
            let (from, rest) = (loc.path[..at].to_vec(), Some(loc.path[at + 1..].to_vec()));
            if from.len() + rest.as_ref().map_or(0, Vec::len) <= DEEPEST_PATH {
                let touch = Touch { param: loc.base - 1, from, rest, why: change.why };
                changes.entry(touch).or_default().insert(self.block);
            }
        }
    }

    /// The raw pointer in a part of a parameter is freed.
    fn change_param(&mut self, loc: &Loc, why: Why) {
        if let Some(changes) = &mut self.changes {
            let touch = Touch { param: loc.base - 1, from: loc.path.clone(), rest: None, why };
            changes.entry(touch).or_default().insert(self.block);
        }
    }

    /// The places the way `rest` leads to from `loc`, following the references in locals.
    fn follow(state: &State, loc: Loc, rest: &[Step]) -> Vec<Loc> {
        let mut locs = vec![loc];
        for step in rest {
            let mut next = Vec::new();
            for loc in locs {
                if *step != Step::Deref {
                    next.push(loc.with(*step));
                    continue;
                }
                let before = next.len();
                for (vpath, kind, target, _) in Self::contents(state, &loc) {
                    match kind {
                        Kind::At if vpath.is_empty() => next.push(target),
                        Kind::Same if vpath.is_empty() => next.push(target.with(Step::Deref)),
                        _ => {}
                    }
                }
                if next.len() == before {
                    next.push(loc.with(Step::Deref));
                }
            }
            locs = next;
        }
        locs
    }

    /// The place that the value an argument gives refers to.
    fn referred(kind: Kind, loc: &Loc) -> Option<Loc> {
        match kind {
            Kind::At => Some(loc.clone()),
            Kind::Same => Some(loc.with(Step::Deref)),
            Kind::In | Kind::Under => None,
        }
    }

    fn apply(&mut self, state: &mut State, touch: &Touch, args: &[Held], span: Span, by: DefId) {
        let Some(held) = args.get(touch.param as usize) else { return };
        let held = touch.from.iter().fold(held.clone(), |held, step| step_into(held, *step));
        let change = Change { span, why: touch.why, by: Some(by) };
        // a reference that may be one of several says nothing certain about any of them: a
        // loop that walks down a tree would otherwise change the tree it starts at
        if held.iter().filter(|(vpath, ..)| vpath.is_empty()).count() > 1 {
            return;
        }
        for (vpath, kind, loc, _) in held {
            if !vpath.is_empty() {
                continue;
            }
            match &touch.rest {
                None => match kind {
                    Kind::In | Kind::Under => self.change(state, &loc, change),
                    Kind::Same => self.change_param(&loc, touch.why),
                    Kind::At => {}
                },
                Some(rest) => {
                    if let Some(at) = Self::referred(kind, &loc) {
                        for loc in Self::follow(state, at, rest) {
                            self.change(state, &loc, change);
                        }
                    }
                }
            }
        }
    }

    /// What the result of a call holds, from where the callee says it points.
    fn viewed(&self, state: &State, view: &View, args: &[Held], span: Span, out: &mut Held) {
        let Some(held) = args.get(view.param as usize) else { return };
        let held = view.from.iter().fold(held.clone(), |held, step| step_into(held, *step));
        for (vpath, kind, loc, info) in held {
            if !(vpath.is_empty() || vpath[..] == [Step::Any]) {
                continue;
            }
            let made = Info { made: span, stale: None };
            if view.kind == Kind::Same {
                out.push((view.to.clone(), kind, loc, info));
                continue;
            }
            let Some(at) = Self::referred(kind, &loc) else {
                // the argument points into owned memory already
                let kind = match view.kind {
                    Kind::At => kind,
                    _ => Kind::Under,
                };
                out.push((view.to.clone(), kind, loc, Info { stale: info.stale, ..made }));
                continue;
            };
            for loc in Self::follow(state, at, &view.rest) {
                // the memory of a value that is itself a reference, such as an iterator, is
                // the memory it refers to
                let of: Vec<_> = Self::contents(state, &loc)
                    .into_iter()
                    .filter(|(vpath, kind, ..)| {
                        view.kind == Kind::In
                            && (vpath.is_empty() || vpath[..] == [Step::Any])
                            && matches!(kind, Kind::In | Kind::Under)
                    })
                    .collect();
                if of.is_empty() {
                    out.push((view.to.clone(), view.kind, loc, made));
                } else {
                    out.extend(
                        of.into_iter()
                            .map(|(_, kind, loc, info)| (view.to.clone(), kind, loc, info)),
                    );
                }
            }
        }
    }

    /// [Self::summary_of] for the call that ends the block that is looked at, asked once.
    fn summary_at(&mut self, id: DefId, sig: &FnSig, args: &[Operand]) -> Option<Rc<Summary>> {
        if let Some(known) = self.calls.get(&self.block) {
            return known.clone();
        }
        let summary = self.summary_of(id, sig, args).map(Rc::new);
        self.calls.insert(self.block, summary.clone());
        summary
    }

    /// What is known of the callee without its body.
    fn summary_of(&mut self, id: DefId, sig: &FnSig, args: &[Operand]) -> Option<Summary> {
        if !worth_reading(self.env, sig) {
            return None;
        }
        let declared = sig.points_into_self.then(|| {
            let by_ref = matches!(sig.params.first(), Some((_, Ty::Ref(..))));
            let kind = if by_ref { Kind::In } else { Kind::Same };
            let to = result_path(&self.env.reveal(&sig.ret));
            View { param: 0, from: Vec::new(), kind, rest: Vec::new(), to }
        });
        let found = if sig.has_body && !sig.is_extern {
            (self.resolve)(id)
        } else {
            Some(Summary::default())
        };
        match found {
            Some(mut summary) => {
                if let Some(view) = declared {
                    summary.views = BTreeSet::from([view]);
                }
                Some(summary)
            }
            None => {
                self.unknown.insert(id);
                if self.hopeful {
                    Some(self.guess(sig, args, declared))
                } else {
                    declared.map(|view| Summary {
                        views: BTreeSet::from([view]),
                        changes: BTreeSet::new(),
                    })
                }
            }
        }
    }

    /// The most a function could do, from the types of what it is given.
    fn guess(&self, sig: &FnSig, args: &[Operand], declared: Option<View>) -> Summary {
        let mut summary = Summary::default();
        for (i, arg) in args.iter().enumerate() {
            let param = i as u32;
            let ty = operand_ty(&self.body.locals, arg, self.env);
            if may_change(self.env, &ty) {
                let rest = matches!(ty, Ty::Ref(..)).then(Vec::new);
                summary.changes.insert(Touch { param, from: Vec::new(), rest, why: Why::Emptied });
            }
            if declared.is_none() && may_borrow(self.env, &ty) {
                let to = vec![Step::Any];
                let view = View {
                    param,
                    from: Vec::new(),
                    kind: Kind::Same,
                    rest: Vec::new(),
                    to: to.clone(),
                };
                summary.views.insert(view);
                if matches!(ty, Ty::Ref(..)) && may_borrow(self.env, &sig.ret) {
                    summary.views.insert(View {
                        param,
                        from: Vec::new(),
                        kind: Kind::In,
                        rest: Vec::new(),
                        to,
                    });
                }
            }
        }
        summary.views.extend(declared);
        summary
    }

    /// A callee reads what it is given: the value of type `ty` in `holder`, which holds
    /// `found`.
    fn given(&mut self, state: &State, holder: LocalIdx, found: &Held, ty: &Ty, span: Span) {
        for (vpath, kind, loc, info) in found {
            if !vpath.is_empty() {
                continue;
            }
            self.report(holder, span, *kind, loc, *info);
            if *kind == Kind::At && matches!(ty, Ty::Ref(..)) {
                // an iterator is its view as a whole, unlike an `Option` of one
                let whole = loc.path.is_empty()
                    && is_struct(self.env, &self.body.locals[loc.base as usize].ty);
                for (vpath, kind, target, info) in Self::contents(state, loc) {
                    if vpath.is_empty() || (whole && vpath[..] == [Step::Any]) {
                        self.report(loc.base, span, kind, &target, info);
                    }
                }
            }
        }
    }

    fn call(
        &mut self,
        state: &mut State,
        callee: &Callee,
        args: &[Operand],
        dest: &Place,
        span: Span,
    ) {
        if let Callee::Value(op) | Callee::Ptr(op) = callee {
            self.operand(state, op, span);
        }
        let held: Vec<Held> = args.iter().map(|a| self.operand(state, a, span)).collect();
        let types: Vec<Ty> =
            args.iter().map(|a| operand_ty(&self.body.locals, a, self.env)).collect();
        // the callee reads what it is given
        for ((arg, found), ty) in args.iter().zip(&held).zip(&types) {
            let (Operand::Copy(p) | Operand::Move(p)) = arg else { continue };
            if !matches!(ty, Ty::Ptr(_)) {
                self.given(state, p.local, found, ty, span);
            }
        }
        let closure_env = matches!(callee, Callee::Fn(id, _) if Some(*id) == self.closure_env);
        let env = self.env;
        let mut result: Held = Vec::new();
        let mut roomy_result = false;
        if closure_env {
            for (_, kind, loc, info) in held.iter().flatten() {
                result.push((vec![Step::Any], *kind, loc.clone(), *info));
            }
        } else if let Callee::Fn(id, _) = callee
            && let Some(sig) = env.fn_sig(*id)
        {
            let by = *id;
            // a shared value is freed by its last owner only, which is rarely certain
            let shared: Vec<bool> = types.iter().map(|ty| is_shared(env, ty)).collect();
            if sig.memory == Some(Memory::FreesArgument) {
                let touch = Touch { param: 0, from: Vec::new(), rest: None, why: Why::Moved };
                self.apply(state, &touch, &held, span, by);
            } else if let Some(summary) = self.summary_at(by, sig, args) {
                if self.can_hold(dest.local) {
                    for view in &summary.views {
                        self.viewed(state, view, &held, span, &mut result);
                    }
                }
                for touch in &summary.changes {
                    let param = touch.param as usize;
                    if shared.get(param).copied().unwrap_or(false) {
                        continue;
                    }
                    // what a type of the core library owns, its users see as one whole
                    if touch.from.is_empty()
                        && types.get(param).is_some_and(|ty| is_core_value(env, ty))
                    {
                        let whole = Touch {
                            rest: touch.rest.as_ref().map(|_| Vec::new()),
                            ..touch.clone()
                        };
                        self.apply(state, &whole, &held, span, by);
                    } else {
                        self.apply(state, touch, &held, span, by);
                    }
                }
            }
            match sig.memory {
                Some(Memory::EmptiesSelf) => {
                    let touch = Touch {
                        param: 0,
                        from: Vec::new(),
                        rest: Some(Vec::new()),
                        why: Why::Emptied,
                    };
                    self.apply(state, &touch, &held, span, by);
                }
                Some(Memory::ReservesRoom) if sig.self_kind.is_some() => {
                    for (vpath, kind, loc, _) in held.first().into_iter().flatten() {
                        if vpath.is_empty()
                            && let Some(loc) = Self::referred(*kind, loc)
                        {
                            state.roomy.insert(loc);
                        }
                    }
                }
                Some(Memory::ReservesRoom) => roomy_result = true,
                _ => {}
            }
        }
        // a `&mut` of a value that holds references, given with another reference, may point
        // it somewhere else
        let mut may_give = None;
        for ((found, ty), arg) in held.iter().zip(&types).zip(args) {
            if matches!(ty, Ty::Ref(_, true))
                && found.iter().any(|(vpath, kind, loc, _)| {
                    vpath.is_empty() && *kind == Kind::At && loc.path.is_empty()
                })
                && *may_give.get_or_insert_with(|| {
                    types.iter().filter(|ty| may_borrow(env, ty)).count() > 1
                })
            {
                for (vpath, kind, loc, _) in found {
                    if vpath.is_empty() && *kind == Kind::At && loc.path.is_empty() {
                        state.forget(loc.base);
                    }
                }
            }
            if let Operand::Move(p) = arg {
                if closure_env {
                    state.moved(p.local, &Loc::local(dest.local));
                    for (_, _, loc, _) in &mut result {
                        if loc.base == p.local && !loc.path.contains(&Step::Deref) {
                            loc.base = dest.local;
                        }
                    }
                } else {
                    // what the callee takes is out of sight
                    state.overwritten(p.local);
                    result.retain(|(_, kind, loc, _)| {
                        *kind == Kind::Same
                            || loc.base != p.local
                            || loc.path.contains(&Step::Deref)
                    });
                }
                state.forget(p.local);
            } else if let Operand::Copy(p) = arg
                && self.once[p.local as usize]
            {
                state.forget(p.local);
            }
        }
        if self.derefs(dest) {
            self.walk(state, dest, span);
            return;
        }
        if dest.proj.is_empty() {
            state.overwritten(dest.local);
        }
        if roomy_result {
            state.roomy.insert(Loc::local(dest.local));
        }
        self.write(state, dest, result, span);
    }

    /// Notes for the summary where the result points.
    fn returned(&mut self, state: &State) {
        let Some(views) = &mut self.views else { return };
        for (Key { vpath, kind, loc, .. }, _) in state.of(RETURN) {
            if !(1..=self.body.arg_count).contains(&loc.base) {
                continue;
            }
            let param = loc.base - 1;
            let (from, rest) = match loc.path.iter().position(|s| *s == Step::Deref) {
                Some(at) if *kind != Kind::Same => {
                    (loc.path[..at].to_vec(), loc.path[at + 1..].to_vec())
                }
                None if *kind == Kind::Same => (loc.path.clone(), Vec::new()),
                _ => continue,
            };
            if from.len() + rest.len() <= DEEPEST_PATH && vpath.len() <= DEEPEST_PATH {
                views.insert(View { param, from, kind: *kind, rest, to: vpath.clone() });
            }
        }
    }

    fn transfer(&mut self, block: BlockIdx, state: &mut State) {
        self.block = block;
        let body = self.body;
        let data = &body.blocks[block as usize];
        for (stmt, span) in data.stmts.iter().zip(&data.spans) {
            match stmt {
                Stmt::Assign(dest, rv) => self.assign(state, dest, rv, *span),
                Stmt::Forget(local) => state.forget(*local),
                Stmt::StorageDead(_) => {}
            }
        }
        let span = data.term_span;
        match &data.term {
            Term::Call { callee, args, dest, .. } => self.call(state, callee, args, dest, span),
            Term::Drop { place, .. } if place.proj.is_empty() => {
                state.forget(place.local);
                state.overwritten(place.local);
            }
            // a part of a value is dropped, mostly because it gets another one
            Term::Drop { place, .. } => {
                let ty = place_ty(&body.locals, place, self.env);
                if crate::mono::needs_drop(&ty, self.env) && !is_shared(self.env, &ty) {
                    let (locs, _) = self.walk(state, place, span);
                    for (loc, inside) in locs {
                        if inside.is_none() {
                            self.change(state, &loc, Change { span, why: Why::Replaced, by: None });
                        }
                    }
                }
            }
            Term::Switch { value, .. } => {
                self.operand(state, value, span);
            }
            Term::Return => self.returned(state),
            Term::Goto(_) | Term::Unreachable => {}
        }
    }

    /// Follows every way through the body until nothing new is learned, collecting what is
    /// asked for on the way: the state only ever grows where ways join, so that what is found
    /// before the end still holds there.
    fn solve(&mut self, live: &Liveness) {
        let body = self.body;
        let mut initial = State::default();
        for l in 1..=body.arg_count {
            let ty = &body.locals[l as usize].ty;
            if matches!(ty, Ty::Ptr(_)) || self.can_hold(l) {
                let info = Info { made: body.locals[l as usize].span, stale: None };
                initial.insert(
                    Key { local: l, vpath: Vec::new(), kind: Kind::Same, loc: Loc::local(l) },
                    info,
                );
            }
        }
        // what only leads to a panic cannot be seen by anything, and following it would tie
        // the summary of each function of `core` to the formatting of its messages
        let doomed = doomed(body);
        let mut preds = vec![0u32; body.blocks.len()];
        for block in &body.blocks {
            block.term.for_each_successor(|to| preds[to as usize] += 1);
        }
        let mut entry: Vec<Option<State>> = vec![None; body.blocks.len()];
        entry[0] = Some(initial);
        // in the order of the blocks, which is close to the order they run in
        let mut work = BTreeSet::from([0 as BlockIdx]);
        while let Some(mut block) = work.pop_first() {
            let mut state = entry[block as usize].clone().expect("a queued block has a state");
            // a block with one way in is not worth a state of its own
            let successors = loop {
                self.transfer(block, &mut state);
                let mut successors = body.blocks[block as usize].term.successors();
                successors.retain(|&to| !doomed[to as usize]);
                match successors[..] {
                    [to] if to != 0 && preds[to as usize] == 1 => block = to,
                    _ => break successors,
                }
            };
            for to in successors {
                let keep = state.live_locals(live, to);
                let changed = match &mut entry[to as usize] {
                    Some(there) => there.join(&state, |local| keep.binary_search(&local).is_ok()),
                    slot => {
                        let held =
                            state.held.iter().filter(|(k, _)| keep.binary_search(&k.local).is_ok());
                        *slot = Some(State {
                            held: held.cloned().collect(),
                            roomy: state.roomy.clone(),
                        });
                        true
                    }
                };
                if changed {
                    work.insert(to);
                }
            }
        }
    }
}

/// Which locals may still be read at the start of each block, as bits.
struct Liveness {
    words: usize,
    bits: Vec<u64>,
}

impl Liveness {
    fn new(body: &Body) -> Liveness {
        let words = body.locals.len().div_ceil(64);
        let blocks = body.blocks.len();
        let set = |bits: &mut [u64], l: LocalIdx| bits[l as usize / 64] |= 1 << (l % 64);
        // what each block reads before it writes, and what it writes
        let (mut uses, mut defs) = (vec![0u64; words * blocks], vec![0u64; words * blocks]);
        for (b, block) in body.blocks.iter().enumerate() {
            let uses = &mut uses[b * words..(b + 1) * words];
            let defs = &mut defs[b * words..(b + 1) * words];
            let read = |uses: &mut [u64], defs: &[u64], l: LocalIdx| {
                if defs[l as usize / 64] & (1 << (l % 64)) == 0 {
                    set(uses, l);
                }
            };
            for stmt in &block.stmts {
                let Stmt::Assign(dest, rv) = stmt else { continue };
                reads_of(rv, &mut |p| read(uses, defs, p.local));
                if dest.proj.is_empty() {
                    set(defs, dest.local);
                } else {
                    read(uses, defs, dest.local);
                }
            }
            match &block.term {
                Term::Call { callee, args, dest, .. } => {
                    let callee = match callee {
                        Callee::Value(op) | Callee::Ptr(op) => Some(op),
                        _ => None,
                    };
                    for op in args.iter().chain(callee) {
                        if let Operand::Copy(p) | Operand::Move(p) = op {
                            read(uses, defs, p.local);
                        }
                    }
                    if !dest.proj.is_empty() {
                        read(uses, defs, dest.local);
                    }
                }
                Term::Switch { value: Operand::Copy(p) | Operand::Move(p), .. } => {
                    read(uses, defs, p.local)
                }
                Term::Drop { place, .. } if !place.proj.is_empty() => read(uses, defs, place.local),
                _ => {}
            }
        }
        let mut bits = uses.clone();
        let mut changed = true;
        while changed {
            changed = false;
            for b in (0..blocks).rev() {
                body.blocks[b].term.for_each_successor(|to| {
                    for w in 0..words {
                        let more = bits[to as usize * words + w]
                            & !defs[b * words + w]
                            & !bits[b * words + w];
                        bits[b * words + w] |= more;
                        changed |= more != 0;
                    }
                });
            }
        }
        for block in bits.chunks_mut(words) {
            set(block, RETURN);
        }
        Liveness { words, bits }
    }

    fn at(&self, block: BlockIdx, local: LocalIdx) -> bool {
        self.bits[block as usize * self.words + local as usize / 64] & (1 << (local % 64)) != 0
    }
}

/// Whether every way from the entry to a return goes through one of `blocks`.
fn always(body: &Body, blocks: &BTreeSet<BlockIdx>) -> bool {
    let mut seen = vec![false; body.blocks.len()];
    let mut work = vec![0 as BlockIdx];
    while let Some(b) = work.pop() {
        if blocks.contains(&b) || std::mem::replace(&mut seen[b as usize], true) {
            continue;
        }
        if body.blocks[b as usize].term == Term::Return {
            return false;
        }
        body.blocks[b as usize].term.for_each_successor(|to| work.push(to));
    }
    true
}

/// Whether a call that is given a value of this type could free memory through it.
fn may_change(env: &Env, ty: &Ty) -> bool {
    match ty {
        Ty::Ref(inner, true) => crate::mono::needs_drop(inner, env) || may_borrow(env, inner),
        Ty::Ptr(_) => true,
        _ => false,
    }
}

/// The blocks from which every way ends in a panic.
pub(crate) fn doomed(body: &Body) -> Vec<bool> {
    let mut doomed: Vec<bool> = body
        .blocks
        .iter()
        .map(|b| matches!(b.term, Term::Unreachable | Term::Call { target: None, .. }))
        .collect();
    loop {
        let mut changed = false;
        for (at, block) in body.blocks.iter().enumerate().rev() {
            let next = block.term.successors();
            if !doomed[at] && !next.is_empty() && next.iter().all(|&b| doomed[b as usize]) {
                doomed[at] = true;
                changed = true;
            }
        }
        if !changed {
            return doomed;
        }
    }
}

fn step_into(held: Held, step: Step) -> Held {
    held.into_iter()
        .filter_map(|(mut vpath, kind, mut loc, info)| match vpath.first() {
            Some(head) if *head == step => {
                vpath.remove(0);
                Some((vpath, kind, loc, info))
            }
            Some(Step::Any) if step != Step::Deref => Some((vpath, kind, loc, info)),
            // a part of what a parameter holds
            None if kind == Kind::Same && step != Step::Deref && loc.path.len() < 4 => {
                loc.path.push(step);
                Some((vpath, kind, loc, info))
            }
            _ => None,
        })
        .collect()
}

/// Where in a result that `#[points_into_self]` describes the reference is.
fn result_path(ret: &Ty) -> Vec<Step> {
    match ret {
        Ty::Ref(..) | Ty::Slice(..) | Ty::Str => Vec::new(),
        _ => vec![Step::Any],
    }
}

fn is_struct(env: &Env, ty: &Ty) -> bool {
    matches!(ty, Ty::Adt(id, _) if matches!(env.adt(*id).map(|a| &a.kind), Some(AdtKind::Struct(_))))
}

/// Whether the type is a `&mut` of a struct of the core library.
fn is_core_value(env: &Env, ty: &Ty) -> bool {
    let Ty::Ref(inner, _) = ty else { return false };
    let Ty::Adt(id, _) = &**inner else { return false };
    env.adt(*id)
        .is_some_and(|a| is_core_package(&a.package) && matches!(a.kind, AdtKind::Struct(_)))
}

/// Whether a value, or what a reference points at, has owners that only free it together.
fn is_shared(env: &Env, ty: &Ty) -> bool {
    match ty {
        Ty::Ref(inner, _) => is_shared(env, inner),
        Ty::Adt(id, _) => env.adt(*id).is_some_and(|a| {
            is_core_package(&a.package) && matches!(a.name.as_str(), "Arc" | "Weak")
        }),
        _ => false,
    }
}

fn pass<'a, 'r, 'e>(
    body: &'a Body,
    env: &'a Env,
    closure_env: Option<DefId>,
    resolve: &'r mut Resolver<'e>,
    hopeful: bool,
) -> Pass<'a, 'r, 'e> {
    let can_hold = vec![None; body.locals.len()];
    let once = read_once(body);
    Pass {
        body,
        env,
        closure_env,
        once,
        can_hold,
        resolve,
        hopeful,
        unknown: BTreeSet::new(),
        found: None,
        changes: None,
        views: None,
        block: 0,
        calls: HashMap::new(),
    }
}

/// Whether a reference that may point into owned memory is still to be read after something
/// that may change memory, which holds for few bodies. It saves the analysis of all others.
fn worth_a_look(body: &Body, env: &Env) -> Option<Liveness> {
    // where such references start, and the blocks that follow a change
    let mut views = vec![false; body.locals.len()];
    let mut changes: Vec<BlockIdx> = Vec::new();
    // whether each local's type can hold a reference, asked once
    let mut known: Vec<Option<bool>> = vec![None; body.locals.len()];
    let mut can_hold = |l: LocalIdx| {
        *known[l as usize].get_or_insert_with(|| may_borrow(env, &body.locals[l as usize].ty))
    };
    for block in &body.blocks {
        match &block.term {
            Term::Call { args, dest, target, .. } => {
                let (mut refers, mut writes) = (false, false);
                for arg in args {
                    let ty = operand_ty(&body.locals, arg, env);
                    writes |= may_change(env, &ty);
                    refers |= matches!(ty, Ty::Ref(..) | Ty::Slice(..) | Ty::Str);
                }
                if refers && can_hold(dest.local) {
                    views[dest.local as usize] = true;
                }
                if writes {
                    changes.extend(*target);
                }
            }
            Term::Drop { place, target }
                if !place.proj.is_empty()
                    && crate::mono::needs_drop(&place_ty(&body.locals, place, env), env) =>
            {
                changes.push(*target)
            }
            _ => {}
        }
        // a reference made from a raw pointer
        for stmt in &block.stmts {
            if let Stmt::Assign(dest, Rvalue::Ref(place)) = stmt
                && (0..place.proj.len()).any(|at| {
                    let prefix = || Place { local: place.local, proj: place.proj[..at].to_vec() };
                    matches!(place.proj[at], Proj::Deref)
                        && matches!(place_ty(&body.locals, &prefix(), env), Ty::Ptr(_))
                })
            {
                views[dest.local as usize] = true;
            }
        }
    }
    if changes.is_empty() || !views.contains(&true) {
        return None;
    }
    // the locals the references are passed on to
    loop {
        let mut grew = false;
        for block in &body.blocks {
            for stmt in &block.stmts {
                let Stmt::Assign(dest, rv) = stmt else { continue };
                if !views[dest.local as usize] {
                    let mut from = false;
                    reads_of(rv, &mut |p| from |= views[p.local as usize]);
                    views[dest.local as usize] = from;
                    grew |= from;
                }
            }
            if let Term::Call { args, dest, .. } = &block.term
                && !views[dest.local as usize]
                && args.iter().any(
                    |a| matches!(a, Operand::Copy(p) | Operand::Move(p) if views[p.local as usize]),
                )
                && can_hold(dest.local)
            {
                views[dest.local as usize] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let live = Liveness::new(body);
    let matters = changes
        .iter()
        .any(|&at| views.iter().enumerate().any(|(l, view)| *view && live.at(at, l as LocalIdx)));
    matters.then_some(live)
}

/// Calls `f` with each place that the value is made from.
fn reads_of(rv: &Rvalue, f: &mut impl FnMut(&Place)) {
    let operand = |op: &Operand, f: &mut dyn FnMut(&Place)| {
        if let Operand::Copy(p) | Operand::Move(p) = op {
            f(p);
        }
    };
    match rv {
        Rvalue::Use(a)
        | Rvalue::DataPtr(a)
        | Rvalue::Unsize(a, ..)
        | Rvalue::Cast(a, ..)
        | Rvalue::Repeat(a, _)
        | Rvalue::UnOp(_, a) => operand(a, f),
        Rvalue::MakeSlice { ptr: a, len: b } | Rvalue::PtrOffset { ptr: a, offset: b, .. } => {
            operand(a, f);
            operand(b, f);
        }
        Rvalue::BinOp(_, a, b) => {
            operand(a, f);
            operand(b, f);
        }
        Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => f(p),
        Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
            fields.iter().for_each(|a| operand(a, f))
        }
        Rvalue::Atomic { .. } | Rvalue::Int { .. } | Rvalue::Simd { .. } | Rvalue::FrameAddress => {
        }
    }
}

/// The findings of one version of a body, at places counted from its start, so that they
/// still hold when an edit above it moves it.
struct Kept {
    /// [body_hash] of the body, placed from its start.
    body: [u8; 32],
    /// What was said of the functions it calls, as the caller of [check] put it.
    given: [u8; 32],
    found: Vec<Found>,
    unknown: BTreeSet<DefId>,
    reads: Reads,
}

/// A body with fewer blocks than this is analyzed again faster than its findings are looked up.
const KEPT_FROM: usize = 32;

/// Where the findings of a function are kept. One that was checked with summaries and one that
/// was checked without have places of their own.
fn kept_at(def: DefId, given: &[u8; 32]) -> [u8; 32] {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&def.file.0.to_le_bytes());
    key[4..8].copy_from_slice(&def.index.to_le_bytes());
    key[8] = u8::from(*given != [0; 32]);
    key[9..14].copy_from_slice(b"stale");
    key
}

fn shift(span: &mut Span, by: u32) {
    // what has no place in the file stays without one
    if *span != (0, 0) {
        *span = (span.0.wrapping_add(by), span.1.wrapping_add(by));
    }
}

fn shift_found(found: &mut Found, by: u32) {
    shift(&mut found.span, by);
    shift(&mut found.made, by);
    shift(&mut found.change.span, by);
}

/// The bytes a value hashes as, to be digested at once.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Hasher for Bytes {
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn finish(&self) -> u64 {
        unreachable!("the bytes are digested whole")
    }
}

/// A digest of what a body does. Its places in the file are left out, or counted from
/// `placed`, so that an edit above the body leaves the digest alone.
pub fn body_hash(body: &Body, placed: Option<u32>) -> [u8; 32] {
    let mut out = Bytes::default();
    body.def.hash(&mut out);
    body.generics.hash(&mut out);
    (body.arg_count, body.projections, body.c_abi, body.blocks.len()).hash(&mut out);
    let place = |span: Span, out: &mut Bytes| {
        if let Some(start) = placed {
            // what has no place in the file stays without one
            let from = if span == (0, 0) { 0 } else { start };
            (span.0.wrapping_sub(from), span.1.wrapping_sub(from)).hash(out);
        }
    };
    for local in &body.locals {
        local.ty.hash(&mut out);
        local.name.hash(&mut out);
        place(local.span, &mut out);
    }
    for block in &body.blocks {
        block.stmts.hash(&mut out);
        block.term.hash(&mut out);
        block.spans.iter().for_each(|&span| place(span, &mut out));
        place(block.term_span, &mut out);
    }
    *blake3::hash(&out.0).as_bytes()
}

/// What [check] makes of a body.
pub enum Verdict {
    Found(Vec<Diagnostic>),
    /// There may be something to report, and it depends on what these functions do.
    Needs(Vec<DefId>),
}

/// Reports the uses of stale references in a body. A function `resolve` knows nothing about is
/// taken to change all it could. What is found holds as long as none of that shows in it, and
/// otherwise the functions it shows are asked for. `given` stands for everything `resolve`
/// will say.
pub fn check(
    body: &Body,
    env: &Env,
    closure_env: Option<DefId>,
    given: [u8; 32],
    resolve: &mut Resolver,
) -> Verdict {
    let Some(live) = worth_a_look(body, env) else { return Verdict::Found(Vec::new()) };
    let mut analyze = || {
        let mut pass = pass(body, env, closure_env, resolve, true);
        pass.found = Some(Vec::new());
        pass.solve(&live);
        (pass.found.unwrap_or_default(), pass.unknown)
    };
    let (found, unknown) = if body.blocks.len() < KEPT_FROM {
        analyze()
    } else {
        let (at, hash) = (kept_at(body.def, &given), body_hash(body, Some(body.span.0)));
        let kept = env.memo::<Kept>(at).filter(|kept| kept.body == hash && kept.given == given);
        match kept {
            Some(kept) => {
                kept.reads.again();
                let mut found = kept.found.clone();
                found.iter_mut().for_each(|f| shift_found(f, body.span.0));
                (found, kept.unknown.clone())
            }
            None => {
                let ((found, unknown), reads) = Reads::noted(&mut analyze);
                let mut moved = found.clone();
                let back = 0u32.wrapping_sub(body.span.0);
                moved.iter_mut().for_each(|f| shift_found(f, back));
                let kept =
                    Kept { body: hash, given, found: moved, unknown: unknown.clone(), reads };
                env.memoize(at, Arc::new(kept));
                (found, unknown)
            }
        }
    };
    if found.is_empty() {
        return Verdict::Found(Vec::new());
    }
    // a function that gives back a reference decides what the reference points at, and one
    // that shows in a finding decides whether there is a change
    let needs: Vec<DefId> = unknown
        .into_iter()
        .filter(|&id| {
            env.fn_sig(id).is_some_and(|sig| may_borrow(env, &sig.ret))
                || found.iter().any(|f| f.change.by == Some(id))
        })
        .collect();
    if !needs.is_empty() {
        return Verdict::Needs(needs);
    }
    Verdict::Found(diagnostics(body, env, found))
}

fn diagnostics(body: &Body, env: &Env, mut found: Vec<Found>) -> Vec<Diagnostic> {
    found.sort_by_key(|f| (f.span, f.change.span, f.made));
    let mut seen: Vec<(Span, Span)> = Vec::new();
    let mut used: Vec<Span> = Vec::new();
    let mut diags: Vec<Diagnostic> = Vec::new();
    for f in found {
        // one report for one reference and one change, at its first use
        if seen.iter().any(|(made, change)| *made == f.made && *change == f.change.span)
            || used.contains(&f.span)
        {
            continue;
        }
        seen.push((f.made, f.change.span));
        used.push(f.span);
        diags.push(diagnostic(body, env, &f));
    }
    diags
}

/// The callees of [callees] that give back something that may hold a reference.
pub fn gives_references(body: &Body, env: &Env) -> Vec<DefId> {
    let mut out = callees(body, env);
    out.retain(|&id| env.fn_sig(id).is_some_and(|sig| may_borrow(env, &sig.ret)));
    out
}

/// What calls of the function may do.
pub fn summarize(
    body: &Body,
    env: &Env,
    closure_env: Option<DefId>,
    resolve: &mut Resolver,
) -> Summary {
    let mut pass = pass(body, env, closure_env, resolve, false);
    pass.changes = Some(BTreeMap::new());
    let ret = &body.locals[RETURN as usize].ty;
    if may_borrow(env, ret) || matches!(ret, Ty::Ptr(_)) {
        pass.views = Some(BTreeSet::new());
    }
    pass.solve(&Liveness::new(body));
    // an old value that is only sometimes dropped is often one that holds nothing, as when a
    // field is filled on first use
    let changes = pass.changes.unwrap_or_default().into_iter();
    let changes =
        changes.filter(|(touch, blocks)| touch.why != Why::Replaced || always(body, blocks));
    Summary {
        changes: changes.map(|(touch, _)| touch).collect(),
        views: pass.views.unwrap_or_default(),
    }
}

/// The name of a place as the program writes it, when the base has a name.
fn describe(body: &Body, env: &Env, loc: &Loc) -> Option<String> {
    let decl = &body.locals[loc.base as usize];
    let mut name = decl.name.clone()?;
    let mut ty = decl.ty.clone();
    for step in &loc.path {
        match (step, &ty) {
            (Step::Deref, Ty::Ref(inner, _)) => ty = (**inner).clone(),
            (Step::Field(i), Ty::Adt(id, args)) => {
                let Some(AdtKind::Struct(fields)) = env.adt(*id).map(|a| &a.kind) else { break };
                let Some(field) = fields.get(*i as usize) else { break };
                name.push('.');
                name.push_str(&field.name);
                ty = field.ty.subst(args);
            }
            _ => break,
        }
    }
    Some(name)
}

fn diagnostic(body: &Body, env: &Env, f: &Found) -> Diagnostic {
    let owner = describe(body, env, &f.loc);
    let decl = &body.locals[f.holder as usize];
    let in_loop = is_loop_step(decl, f.span, f.change.span);
    let holder = written_name(decl).filter(|r| Some(*r) != owner.as_ref());
    let holder = holder.map_or_else(|| "the reference used here".to_string(), |r| format!("`{r}`"));
    let owner = owner.map_or_else(|| "a temporary value".to_string(), |o| format!("`{o}`"));
    let line = body.lines.line_of(f.change.span.0);
    let by = f.change.by.and_then(|id| env.fn_sig(id)).map(|s| format!("`{}`", s.name));
    let by = by.unwrap_or_else(|| "the assignment".to_string());
    if in_loop {
        let what = match f.change.why {
            Why::Moved => "may move or free its memory",
            Why::Emptied => "may drop what it holds",
            Why::Replaced => "drops its old value",
        };
        let message = format!(
            "{owner} changes while the loop goes over it: {by} on line {line} {what}; \
             collect the changes and make them after the loop, or loop over indices"
        );
        return Diagnostic::warning(Code::StaleReference, f.change.span, message)
            .with_note(f.made, format!("the loop goes over {owner} here"));
    }
    let (what, note) = match f.change.why {
        Why::Moved => (
            format!("whose memory {by} on line {line} may have moved or freed"),
            format!("{owner} may move its memory here"),
        ),
        Why::Emptied => (
            format!("whose contents {by} on line {line} may have dropped"),
            format!("{owner} is emptied here"),
        ),
        Why::Replaced => (
            format!("whose old value {by} on line {line} dropped"),
            format!("the old value of {owner} is dropped here"),
        ),
    };
    let message = format!(
        "{holder} points into {owner}, {what}; \
         take the reference again after the change, copy what you need, or use an index"
    );
    Diagnostic::warning(Code::StaleReference, f.span, message)
        .with_note(f.change.span, note)
        .with_note(f.made, "the reference is made here")
}
