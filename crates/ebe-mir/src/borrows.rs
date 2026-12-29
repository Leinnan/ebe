//! Reports the references that certainly dangle: a function that returns a reference into one
//! of its own locals, and a use of a reference after its value was moved or dropped.
//!
//! This is not a borrow checker. Nothing is rejected for lack of a proof, so every step
//! follows only what is certain, and everything else is silent: what a raw pointer, a `dyn`
//! or function pointer call, a `static` or an unknown function gives is not tracked.
//!
//! Each `&local` is one *borrow*. The state at a point lists, for each borrow, the places
//! that hold it on every path from the statement that makes it to the point, and whether
//! the borrowed value is gone on every one of those paths. All borrows are followed in one
//! pass, so a path that has not made a borrow says nothing about it. A borrow is
//! reported when the statement comes before the point on every path, or when the point
//! follows the statement on every path, so that no condition decides between the two.
//!
//! The same pass, started at the entry of a function with its parameters as the borrows,
//! makes the function's [Summary]: what of the parameters the result certainly points into.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

use ebe_sema::scope::Env;
use ebe_sema::traits::{may_borrow, may_change_when_shared};
use ebe_sema::ty::{Code, DefId, Diagnostic, Span, Ty};

use crate::mir::*;

/// A step from a value to a part of it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Step {
    Field(u32),
    Variant(u32, u32),
    Elem,
    Deref,
    /// Somewhere inside: what a function that is only described by its signature gives.
    Any,
}

/// What a reference points into.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Region {
    /// The storage of a local: the variable itself.
    Slot(LocalIdx),
    /// Memory that the value in a local owns and frees when it is dropped.
    Heap(LocalIdx),
    /// Where the reference at `path` of parameter `index` points, or, when `owned`, memory
    /// that the value there owns.
    Param { index: u32, path: Vec<Step>, owned: bool },
}

impl Region {
    fn of(&self) -> Option<LocalIdx> {
        match self {
            Region::Slot(l) | Region::Heap(l) => Some(*l),
            Region::Param { .. } => None,
        }
    }

    fn owned(self) -> Region {
        match self {
            Region::Slot(l) | Region::Heap(l) => Region::Heap(l),
            Region::Param { index, path, .. } => Region::Param { index, path, owned: true },
        }
    }
}

/// How the borrowed value went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gone {
    Moved,
    Dropped,
    Replaced,
}

/// A place that holds a borrow: `path` into the value of `local`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    local: LocalIdx,
    path: Vec<Step>,
    region: Region,
    borrow: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Info {
    /// Which borrow this is.
    borrow: u32,
    gone: Option<(Gone, Span)>,
    /// The variable the reference came through, to name it in a message.
    via: Option<LocalIdx>,
    /// The variable that owned the memory before its value moved into a temporary, which
    /// has no name of its own for a message.
    owner: Option<LocalIdx>,
    /// Where the value was written to where it is now.
    at: Span,
}

#[derive(Debug, Clone, Default)]
struct State {
    /// What holds the borrows, sorted by key.
    held: Vec<(Key, Info)>,
    /// The borrows that some path to here has made.
    made: Vec<u64>,
}

impl State {
    fn has_made(&self, borrow: u32) -> bool {
        self.made.get(borrow as usize / 64).is_some_and(|w| w & (1 << (borrow % 64)) != 0)
    }

    fn make(&mut self, borrow: u32) {
        let at = borrow as usize / 64;
        if self.made.len() <= at {
            self.made.resize(at + 1, 0);
        }
        self.made[at] |= 1 << (borrow % 64);
    }
}

/// What one operand holds: a path into its value, what that points into, and since when.
type Held = Vec<(Vec<Step>, Region, Info)>;

/// One way the result of a function points into a parameter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct Source {
    pub param: u32,
    pub from: Vec<Step>,
    pub owned: bool,
    pub to: Vec<Step>,
}

/// What a call of a function certainly does to what its arguments point into.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Summary {
    pub returns: Vec<Source>,
    /// The parameters whose value the function drops on every path.
    pub drops: Vec<u32>,
}

/// The summary of a function that is not made from its body: `#[points_into_self]`, and
/// `Box::new`, which puts its argument behind a raw pointer that the analysis cannot follow.
pub fn declared(env: &Env, id: DefId) -> Option<Summary> {
    let sig = env.fn_sig(id)?;
    if env.core_type("Box").and_then(|boxed| env.method(boxed, "new")) == Some(id) {
        let held = Source { param: 0, from: Vec::new(), owned: false, to: vec![Step::Any] };
        return Some(Summary { returns: vec![held], drops: Vec::new() });
    }
    if !sig.points_into_self {
        return None;
    }
    let owned = matches!(sig.params.first(), Some((_, Ty::Ref(..))));
    let to = match *env.reveal(&sig.ret) {
        Ty::Ref(..) | Ty::Slice(..) | Ty::Str => Vec::new(),
        _ => vec![Step::Any],
    };
    Some(Summary {
        returns: vec![Source { param: 0, from: Vec::new(), owned, to }],
        drops: Vec::new(),
    })
}

/// The functions whose summaries [summarize] may ask for.
pub fn callees(body: &Body, env: &Env) -> Vec<DefId> {
    let mut out = BTreeSet::new();
    // what a panic calls says nothing about what returns
    let doomed = crate::stale::doomed(body);
    for (block, _) in body.blocks.iter().zip(doomed).filter(|(_, doomed)| !doomed) {
        let Term::Call { callee: Callee::Fn(id, _), .. } = &block.term else { continue };
        let Some(sig) = env.fn_sig(*id) else { continue };
        // only one that can give back a reference or drop what it is given says anything
        let says = may_borrow(env, &sig.ret)
            || sig
                .params
                .iter()
                .any(|(_, ty)| !matches!(ty, Ty::Ref(..) | Ty::Ptr(_)) && !env.is_copy(ty));
        if sig.has_body && !sig.points_into_self && says {
            out.insert(*id);
        }
    }
    out.into_iter().collect()
}

/// The summaries a pass may use. `None` is a function nothing is known about yet.
pub type Resolver<'a> = dyn FnMut(DefId) -> Option<Summary> + 'a;

struct Facts<'a> {
    body: &'a Body,
    env: &'a Env,
    closure_env: Option<DefId>,
    /// Whether each local's type can hold a reference, found out when first asked, and whether
    /// it is a raw pointer.
    can_hold: Vec<OnceCell<bool>>,
    raw: Vec<bool>,
    /// Locals whose value may be changed through a `&mut` or a raw pointer: they are never
    /// said to hold a particular borrow.
    opaque: Vec<bool>,
    /// Locals whose memory may be moved out through a `&mut` that is kept or through a raw
    /// pointer: nothing is said of what they own.
    lent: Vec<bool>,
    /// The temporaries that hold a `&mut` of a local, and the local.
    exclusive: HashMap<LocalIdx, LocalIdx>,
    /// The temporaries that are read once: what they hold is forgotten when they are read,
    /// which keeps the states of long functions small.
    once: Vec<bool>,
}

impl<'a> Facts<'a> {
    fn new(body: &'a Body, env: &'a Env, closure_env: Option<DefId>) -> Facts<'a> {
        let n = body.locals.len();
        let can_hold = vec![OnceCell::new(); n];
        let raw = body.locals.iter().map(|l| matches!(l.ty, Ty::Ptr(_))).collect();
        let (opaque, lent, exclusive) = (vec![false; n], vec![false; n], HashMap::new());
        let once = read_once(body);
        let mut facts =
            Facts { body, env, closure_env, can_hold, raw, opaque, lent, exclusive, once };
        facts.find_escapes();
        facts
    }

    fn find_escapes(&mut self) {
        // the temporaries that hold a `&mut` of a local
        let mut exclusive: HashMap<LocalIdx, LocalIdx> = HashMap::new();
        for block in &self.body.blocks {
            for stmt in &block.stmts {
                let Stmt::Assign(dest, rv) = stmt else { continue };
                // the pointer of a `Box<dyn ..>` is what a method of its value is called
                // with, and nothing here shows what the method replaces
                if let Rvalue::Use(Operand::Copy(p)) | Rvalue::DataPtr(Operand::Copy(p)) = rv
                    && self.boxed_dyn(p)
                {
                    self.opaque[p.local as usize] = true;
                }
                match rv {
                    Rvalue::Ref(place)
                        if matches!(self.body.locals[dest.local as usize].ty, Ty::Ref(_, true)) =>
                    {
                        if !self.derefs(place) {
                            self.opaque[place.local as usize] = true;
                            if self.body.locals[dest.local as usize].name.is_some()
                                || !dest.proj.is_empty()
                            {
                                self.lent[place.local as usize] = true;
                            } else {
                                exclusive.insert(dest.local, place.local);
                            }
                        }
                    }
                    // a value that changes through a `&` is as open as one lent by `&mut`,
                    // whether the `&` is of the value itself or of what a `Box` holds of it
                    Rvalue::Ref(place)
                        if (!self.derefs(place) || self.through_raw(place))
                            && self.can_hold(place.local)
                            && may_change_when_shared(
                                self.env,
                                &place_ty(&self.body.locals, place, self.env),
                            ) =>
                    {
                        self.opaque[place.local as usize] = true;
                    }
                    Rvalue::Cast(Operand::Copy(p) | Operand::Move(p), from, Ty::Ptr(_)) if !matches!(from, Ty::Ref(inner, _) if matches!(**inner, Ty::Array(..))) => {
                        if let Some(source) = self.address_of(p.local) {
                            self.opaque[source as usize] = true;
                            self.lent[source as usize] = true;
                        }
                    }
                    Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) => {
                        if let Some(source) = exclusive.get(&p.local)
                            && (self.body.locals[dest.local as usize].name.is_some()
                                || !dest.proj.is_empty())
                        {
                            self.lent[*source as usize] = true;
                        }
                    }
                    Rvalue::Aggregate { fields, .. } => {
                        for f in fields {
                            if let Operand::Copy(p) | Operand::Move(p) = f
                                && let Some(source) = exclusive.get(&p.local)
                            {
                                self.lent[*source as usize] = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.exclusive = exclusive;
    }

    /// What [Info::owner] is once a value moves from `from` to `to`.
    fn owner_after_move(
        &self,
        owner: Option<LocalIdx>,
        from: LocalIdx,
        to: LocalIdx,
    ) -> Option<LocalIdx> {
        let named = |l: LocalIdx| self.body.locals[l as usize].name.is_some();
        match named(to) {
            true => None,
            false => Some(from).filter(|&l| named(l)).or(owner),
        }
    }

    /// The local whose address the temporary `l` holds.
    fn address_of(&self, l: LocalIdx) -> Option<LocalIdx> {
        self.body.blocks.iter().flat_map(|b| &b.stmts).find_map(|s| match s {
            Stmt::Assign(dest, Rvalue::Ref(place))
                if dest.local == l && (!self.derefs(place) || self.through_raw(place)) =>
            {
                Some(place.local)
            }
            _ => None,
        })
    }

    /// The types of the prefixes of a place are needed only to tell an array from a view.
    fn prefix_ty(&self, place: &Place, len: usize) -> Ty {
        place_ty(
            &self.body.locals,
            &Place { local: place.local, proj: place.proj[..len].to_vec() },
            self.env,
        )
    }

    /// Whether the way to a place goes through a reference, a view or a raw pointer.
    fn derefs(&self, place: &Place) -> bool {
        place.proj.iter().enumerate().any(|(i, p)| match p {
            Proj::Deref => true,
            Proj::Index(_) => !matches!(self.prefix_ty(place, i), Ty::Array(..)),
            _ => false,
        })
    }

    /// Whether a place is the pointer that a `Box<dyn ..>` holds.
    fn boxed_dyn(&self, place: &Place) -> bool {
        let Some((Proj::Field(0), before)) = place.proj.split_last() else { return false };
        let boxed = self.prefix_ty(place, before.len());
        matches!(&boxed, Ty::Adt(id, args)
            if matches!(args.as_slice(), [Ty::Dyn(_)]) && self.env.core_type("Box") == Some(*id))
    }

    /// Whether the way to a place goes through a raw pointer, as it does into a `Box`.
    fn through_raw(&self, place: &Place) -> bool {
        place
            .proj
            .iter()
            .enumerate()
            .any(|(i, p)| *p == Proj::Deref && matches!(self.prefix_ty(place, i), Ty::Ptr(_)))
    }

    fn can_hold(&self, local: LocalIdx) -> bool {
        let l = local as usize;
        *self.can_hold[l].get_or_init(|| may_borrow(self.env, &self.body.locals[l].ty))
    }

    /// Whether `local` may be written down as holding a borrow.
    fn holds(&self, local: LocalIdx) -> bool {
        let l = local as usize;
        !self.opaque[l]
            && (!self.raw[l] || self.body.locals[l].name.is_none())
            && self.can_hold(local)
    }
}

pub(crate) fn read_once(body: &Body) -> Vec<bool> {
    let mut reads = vec![0u8; body.locals.len()];
    let mut place = |p: &Place| reads[p.local as usize] = reads[p.local as usize].saturating_add(1);
    for block in &body.blocks {
        for stmt in &block.stmts {
            let Stmt::Assign(dest, rv) = stmt else { continue };
            if !dest.proj.is_empty() {
                place(dest);
            }
            let ops: &[&Operand] = match rv {
                Rvalue::Use(a)
                | Rvalue::DataPtr(a)
                | Rvalue::Unsize(a, ..)
                | Rvalue::Cast(a, ..)
                | Rvalue::Repeat(a, _) => &[a],
                Rvalue::UnOp(_, a) => &[a],
                Rvalue::MakeSlice { ptr: a, len: b }
                | Rvalue::PtrOffset { ptr: a, offset: b, .. } => &[a, b],
                Rvalue::BinOp(_, a, b) => &[a, b],
                Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => {
                    place(p);
                    &[]
                }
                Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
                    for field in fields {
                        if let Operand::Copy(p) | Operand::Move(p) = field {
                            place(p);
                        }
                    }
                    &[]
                }
                _ => &[],
            };
            for op in ops {
                if let Operand::Copy(p) | Operand::Move(p) = op {
                    place(p);
                }
            }
        }
        match &block.term {
            Term::Call { callee, args, .. } => {
                let callee = match callee {
                    Callee::Value(op) | Callee::Ptr(op) => Some(op),
                    _ => None,
                };
                for op in args.iter().chain(callee) {
                    if let Operand::Copy(p) | Operand::Move(p) = op {
                        place(p);
                    }
                }
            }
            Term::Switch { value: Operand::Copy(p) | Operand::Move(p), .. } => place(p),
            _ => {}
        }
    }
    let locals = body.locals.iter().enumerate();
    locals
        .map(|(l, decl)| reads[l] == 1 && decl.name.is_none() && l > body.arg_count as usize)
        .collect()
}

fn get_range(state: &State, local: LocalIdx) -> &[(Key, Info)] {
    let start = state.held.partition_point(|(k, _)| k.local < local);
    let len = state.held[start..].partition_point(|(k, _)| k.local == local);
    &state.held[start..start + len]
}

fn insert(state: &mut Vec<(Key, Info)>, key: Key, info: Info) {
    match state.binary_search_by(|(k, _)| k.cmp(&key)) {
        Ok(at) => state[at].1 = info,
        Err(at) => state.insert(at, (key, info)),
    }
}

/// Keeps what both states say of the borrows both have made, and all that one says of the
/// borrows only it has made. Returns whether `into` changed.
fn join(into: &mut State, other: &State) -> bool {
    let mut changed = false;
    let mut joined = Vec::with_capacity(into.held.len().max(other.held.len()));
    let mut ours = std::mem::take(&mut into.held).into_iter().peekable();
    let mut theirs = other.held.iter().peekable();
    loop {
        let order = match (ours.peek(), theirs.peek()) {
            (Some(a), Some(b)) => a.0.cmp(&b.0),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => break,
        };
        match order {
            Ordering::Less => {
                let (key, info) = ours.next().expect("peeked");
                if other.has_made(key.borrow) {
                    changed = true;
                } else {
                    joined.push((key, info));
                }
            }
            Ordering::Greater => {
                let (key, info) = theirs.next().expect("peeked");
                if !into.has_made(key.borrow) {
                    changed = true;
                    joined.push((key.clone(), *info));
                }
            }
            Ordering::Equal => {
                let (key, info) = ours.next().expect("peeked");
                let b = theirs.next().expect("peeked").1;
                let gone = match (info.gone, b.gone) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    _ => None,
                };
                let next = Info {
                    gone,
                    via: info.via.or(b.via),
                    owner: info.owner.or(b.owner),
                    at: info.at.min(b.at),
                    borrow: info.borrow,
                };
                changed |= next != info;
                joined.push((key, next));
            }
        }
    }
    into.held = joined;
    if into.made.len() < other.made.len() {
        into.made.resize(other.made.len(), 0);
    }
    for (word, more) in into.made.iter_mut().zip(&other.made) {
        changed |= *more & !*word != 0;
        *word |= more;
    }
    changed
}

/// A reference that is certainly dangling where it is seen.
struct Found {
    block: BlockIdx,
    /// Whether it is returned; otherwise it is used.
    returned: bool,
    span: Span,
    region: Region,
    path: Vec<Step>,
    info: Info,
}

struct Pass<'a, 'r, 'e> {
    facts: &'a Facts<'a>,
    resolve: &'r mut Resolver<'e>,
    /// The borrow each of these statements makes.
    borrows: HashMap<(BlockIdx, usize), u32>,
    /// A call was met whose summary could matter and is not known.
    pending: bool,
    /// Takes a function nothing is known about to give back and to drop all it could, to see
    /// whether anything could be reported once it is known.
    hopeful: bool,
    /// Collects what is certainly dangling, in the last round over the blocks.
    found: Option<Vec<Found>>,
    block: BlockIdx,
}

impl Pass<'_, '_, '_> {
    fn report(&mut self, returned: bool, span: Span, path: &[Step], region: &Region, info: Info) {
        if let Some(found) = &mut self.found {
            let block = self.block;
            found.push(Found {
                block,
                returned,
                span,
                region: region.clone(),
                path: path.to_vec(),
                info,
            });
        }
    }

    /// What the value of `place` holds.
    fn read(&mut self, state: &State, place: &Place, span: Span) -> Held {
        let mut held: Held = get_range(state, place.local)
            .iter()
            .map(|(k, i)| (k.path.clone(), k.region.clone(), *i))
            .collect();
        for (at, proj) in place.proj.iter().enumerate() {
            if held.is_empty() {
                break;
            }
            let step = match proj {
                Proj::Field(i) => Step::Field(*i),
                Proj::VariantField(v, i) => Step::Variant(*v, *i),
                Proj::Index(_) if matches!(self.facts.prefix_ty(place, at), Ty::Array(..)) => {
                    Step::Elem
                }
                Proj::Index(_) | Proj::Deref => Step::Deref,
            };
            if step == Step::Deref {
                if matches!(self.facts.prefix_ty(place, at), Ty::Ptr(_)) {
                    return Vec::new();
                }
                for (path, region, info) in &held {
                    if path.is_empty() && info.gone.is_some() {
                        self.report(false, span, path, region, *info);
                    }
                }
            }
            held = step_into(held, step, self.hopeful);
        }
        held
    }

    fn operand(&mut self, state: &State, op: &Operand, span: Span) -> Held {
        match op {
            Operand::Copy(p) | Operand::Move(p) => self.read(state, p, span),
            Operand::Const(_) => Vec::new(),
        }
    }

    /// The whole of `local` moves: into `to`, which owns what it owned from now on, or out of
    /// sight.
    fn moved(&mut self, state: &mut State, local: LocalIdx, to: Option<LocalIdx>, span: Span) {
        let named = self.facts.body.locals[local as usize].name.is_some();
        let mut next = Vec::with_capacity(state.held.len());
        for (mut key, mut info) in std::mem::take(&mut state.held) {
            if key.local == local {
                continue;
            }
            match key.region {
                // a temporary that moves on is the same value to the program
                Region::Slot(o) if o == local && named => {
                    info.gone = info.gone.or(Some((Gone::Moved, span)));
                }
                Region::Slot(o) if o == local => continue,
                Region::Heap(o) if o == local && info.gone.is_none() => match to {
                    Some(to) => {
                        key.region = Region::Heap(to);
                        info.owner = self.facts.owner_after_move(info.owner, local, to);
                    }
                    None => continue,
                },
                _ => {}
            }
            insert(&mut next, key, info);
        }
        state.held = next;
    }

    /// Writes what `held` holds into `dest`.
    fn write(&mut self, state: &mut State, dest: &Place, held: Held, span: Span) {
        if self.facts.derefs(dest) {
            // what a `Box` holds may be replaced: nothing is certain about it any more
            if self.facts.through_raw(dest) {
                state.held.retain(|(k, _)| k.local != dest.local);
            }
            return;
        }
        let local = dest.local;
        let prefix: Vec<Step> = dest
            .proj
            .iter()
            .map(|p| match p {
                Proj::Field(i) => Step::Field(*i),
                Proj::VariantField(v, i) => Step::Variant(*v, *i),
                Proj::Index(_) | Proj::Deref => Step::Elem,
            })
            .collect();
        state.held.retain(|(k, _)| k.local != local || !k.path.starts_with(&prefix));
        if prefix.is_empty() {
            // the variable has a value again, so a reference to the variable is good again
            for (key, info) in state.held.iter_mut() {
                if key.region == Region::Slot(local) {
                    info.gone = None;
                }
            }
        }
        if !self.facts.holds(local) {
            return;
        }
        let named = self.facts.body.locals[local as usize].name.is_some();
        for (path, region, mut info) in held {
            info.via = if named { Some(local) } else { info.via };
            info.at = span;
            let mut whole = prefix.clone();
            whole.extend(path);
            // a reference holds the borrow itself, not somewhere inside
            if whole == [Step::Any]
                && dest.proj.is_empty()
                && matches!(
                    self.facts.body.locals[local as usize].ty,
                    Ty::Ref(..) | Ty::Slice(..) | Ty::Str
                )
            {
                whole.clear();
            }
            insert(&mut state.held, Key { local, path: whole, region, borrow: info.borrow }, info);
        }
    }

    fn assign(
        &mut self,
        state: &mut State,
        dest: &Place,
        rv: &Rvalue,
        span: Span,
        borrow: Option<u32>,
    ) {
        let mut held: Held = Vec::new();
        let mut moves: Vec<LocalIdx> = Vec::new();
        let note_move = |op: &Operand, moves: &mut Vec<LocalIdx>| {
            if let Operand::Move(p) = op {
                moves.push(p.local);
            }
        };
        match rv {
            Rvalue::Use(op) => {
                held = self.operand(state, op, span);
                note_move(op, &mut moves);
            }
            Rvalue::DataPtr(op) => held = self.operand(state, op, span),
            // a `Box` that becomes a `Box<dyn ..>` moves through here with what it owns
            Rvalue::Unsize(op, ..) => {
                held = self.operand(state, op, span);
                note_move(op, &mut moves);
            }
            Rvalue::MakeSlice { ptr, len } => {
                note_move(ptr, &mut moves);
                held = self.operand(state, ptr, span);
                self.operand(state, len, span);
            }
            Rvalue::PtrOffset { ptr, offset, .. } => {
                held = self.operand(state, ptr, span);
                self.operand(state, offset, span);
            }
            Rvalue::Cast(op, from, to) => {
                let view = matches!(from, Ty::Ref(inner, _) if matches!(**inner, Ty::Array(..)));
                let found = self.operand(state, op, span);
                if view || !matches!(to, Ty::Ptr(_)) {
                    held = found;
                }
            }
            Rvalue::Ref(place) => {
                // a `&mut` to what a `Box` holds can be used to replace it
                if matches!(self.facts.body.locals[dest.local as usize].ty, Ty::Ref(_, true))
                    && self.facts.through_raw(place)
                {
                    state.held.retain(|(k, _)| k.local != place.local);
                }
                let through = (0..place.proj.len()).rev().find(|&i| match place.proj[i] {
                    Proj::Deref => true,
                    Proj::Index(_) => !matches!(self.facts.prefix_ty(place, i), Ty::Array(..)),
                    _ => false,
                });
                match through {
                    // `&(*r).field` points where `r` points
                    Some(at) => {
                        if !matches!(self.facts.prefix_ty(place, at), Ty::Ptr(_)) {
                            let base =
                                Place { local: place.local, proj: place.proj[..at].to_vec() };
                            let found = self.read(state, &base, span);
                            let same = at + 1 == place.proj.len();
                            held = found
                                .into_iter()
                                .filter(|(path, ..)| same || path.is_empty())
                                .collect();
                        }
                    }
                    None => {
                        for (mut path, region, info) in self.read(state, place, span) {
                            path.insert(0, Step::Deref);
                            held.push((path, region, info));
                        }
                        if let Some(borrow) = borrow {
                            state.make(borrow);
                            let info =
                                Info { gone: None, via: None, owner: None, at: span, borrow };
                            held.push((Vec::new(), Region::Slot(place.local), info));
                        }
                    }
                }
            }
            Rvalue::Aggregate { ty, variant, fields } => {
                let closure = self.facts.env.closure_kind(ty).is_some();
                for (i, field) in fields.iter().enumerate() {
                    let step = match variant {
                        Some(v) => Step::Variant(*v, i as u32),
                        None => Step::Field(i as u32),
                    };
                    let found = self.operand(state, field, span);
                    note_move(field, &mut moves);
                    // a raw pointer is moved only by a `Box` that becomes a `Box<dyn ..>`,
                    // and then what it points at is what the new box holds
                    if !closure
                        && !matches!(field, Operand::Move(_))
                        && matches!(
                            operand_ty(&self.facts.body.locals, field, self.facts.env),
                            Ty::Ptr(_)
                        )
                    {
                        continue;
                    }
                    for (mut path, region, info) in found {
                        path.insert(0, step);
                        held.push((path, region, info));
                    }
                }
            }
            Rvalue::Array(elems) => {
                for elem in elems {
                    let found = self.operand(state, elem, span);
                    note_move(elem, &mut moves);
                    // one element of many is not all of them
                    if elems.len() == 1 {
                        held.extend(found.into_iter().map(|(mut path, region, info)| {
                            path.insert(0, Step::Elem);
                            (path, region, info)
                        }));
                    }
                }
            }
            Rvalue::Repeat(op, n) => {
                let found = self.operand(state, op, span);
                if *n > 0 {
                    held.extend(found.into_iter().map(|(mut path, region, info)| {
                        path.insert(0, Step::Elem);
                        (path, region, info)
                    }));
                }
            }
            Rvalue::Discriminant(place) | Rvalue::Len(place) => {
                self.read(state, place, span);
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
        // what a moved value owns is owned by where it goes
        let to = (!self.facts.derefs(dest)).then_some(dest.local);
        for local in moves {
            if local != dest.local {
                self.moved(state, local, to, span);
                let named = self.facts.body.locals[local as usize].name.is_some();
                held.retain_mut(|(_, region, info)| match region {
                    Region::Slot(o) if *o == local => {
                        info.gone = info.gone.or(Some((Gone::Moved, span)));
                        named
                    }
                    Region::Heap(o) if *o == local && info.gone.is_none() => match to {
                        Some(to) => {
                            info.owner = self.facts.owner_after_move(info.owner, local, to);
                            *o = to;
                            true
                        }
                        None => false,
                    },
                    _ => true,
                });
            }
        }
        // the element the pointer goes through `dest` to is written, so a use of it
        if self.facts.derefs(dest) {
            let base = Place { local: dest.local, proj: dest.proj.clone() };
            self.read(state, &base, span);
        }
        if let Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) = rv {
            self.expire(state, p.local);
        }
        self.write(state, dest, held, span);
    }

    fn expire(&self, state: &mut State, local: LocalIdx) {
        if self.facts.once[local as usize] {
            state.held.retain(|(k, _)| k.local != local);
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
        for found in &held {
            for (path, region, info) in found {
                // the closure's code reads what it captured
                let inside = |s: &Step| *s == Step::Deref || (self.hopeful && *s == Step::Any);
                let read = matches!(callee, Callee::Ptr(_)) || path.iter().all(inside);
                if info.gone.is_some() && read {
                    self.report(false, span, path, region, *info);
                }
            }
        }
        let closure_env =
            matches!(callee, Callee::Fn(id, _) if Some(*id) == self.facts.closure_env);
        let dest_can_hold = self.facts.can_hold(dest.local);
        // whether what the function does can matter here at all
        let borrowed = dest_can_hold && held.iter().any(|h| !h.is_empty());
        let owner = args.iter().any(|a| match a {
            Operand::Move(p) => state.held.iter().any(|(k, _)| k.region == Region::Heap(p.local)),
            _ => false,
        });
        let mut guessed = false;
        let summary = match callee {
            Callee::Fn(id, _) if !closure_env && (borrowed || owner) => {
                let found = (self.resolve)(*id);
                let unknown =
                    found.is_none() && self.facts.env.fn_sig(*id).is_none_or(|s| s.has_body);
                self.pending |= unknown;
                guessed = unknown && self.hopeful;
                found
            }
            _ => None,
        };
        // a `&mut` of a value lets the callee move its memory out
        for (arg, found) in args.iter().zip(&held) {
            let (Operand::Copy(p) | Operand::Move(p)) = arg else { continue };
            if !matches!(operand_ty(&self.facts.body.locals, arg, self.facts.env), Ty::Ref(_, true))
            {
                continue;
            }
            let direct =
                p.proj.is_empty().then(|| self.facts.exclusive.get(&p.local).copied()).flatten();
            let pointed = found
                .iter()
                .filter(|(path, ..)| path.is_empty())
                .filter_map(|(_, region, _)| region.of());
            for o in direct.into_iter().chain(pointed) {
                state.held.retain(|(k, _)| k.region != Region::Heap(o));
            }
        }
        let mut result: Held = Vec::new();
        if closure_env {
            for (_, region, info) in held.iter().flatten() {
                result.push((vec![Step::Any], region.clone(), *info));
            }
        } else if guessed {
            for (_, region, info) in held.iter().flatten() {
                result.push((vec![Step::Any], region.clone(), *info));
                result.push((vec![Step::Any], region.clone().owned(), *info));
            }
        } else if let Some(summary) = &summary {
            for source in &summary.returns {
                let Some(found) = held.get(source.param as usize) else { continue };
                let found = source
                    .from
                    .iter()
                    .fold(found.clone(), |held, step| step_into(held, *step, false));
                for (rest, region, info) in found {
                    let mut to = source.to.clone();
                    if !source.owned {
                        to.extend(rest);
                        result.push((to, region, info));
                    } else if rest.is_empty() {
                        result.push((to, region.owned(), info));
                    }
                }
            }
        }
        for (i, arg) in args.iter().enumerate() {
            let Operand::Move(p) = arg else { continue };
            if closure_env {
                self.moved(state, p.local, Some(dest.local), span);
                for (_, region, _) in &mut result {
                    if *region == Region::Heap(p.local) {
                        *region = Region::Heap(dest.local);
                    }
                }
                continue;
            }
            if guessed || summary.as_ref().is_some_and(|s| s.drops.contains(&(i as u32))) {
                for (key, info) in state.held.iter_mut() {
                    if key.region == Region::Heap(p.local) && info.gone.is_none() {
                        info.gone = Some((Gone::Moved, span));
                    }
                }
            }
            self.moved(state, p.local, None, span);
            // what the result borrows of a value the call took is out of sight
            if guessed {
                continue;
            }
            result.retain(|(_, region, _)| region.of() != Some(p.local));
        }
        for arg in args {
            if let Operand::Copy(p) | Operand::Move(p) = arg {
                self.expire(state, p.local);
            }
        }
        self.write(state, dest, result, span);
    }

    fn transfer(&mut self, block: BlockIdx, state: &mut State) {
        self.block = block;
        let body = self.facts.body;
        let data = &body.blocks[block as usize];
        for at in 0..data.stmts.len() {
            let span = data.spans[at];
            match &data.stmts[at] {
                Stmt::Assign(dest, rv) => {
                    let borrow = self.borrows.get(&(block, at)).copied();
                    self.assign(state, dest, rv, span, borrow);
                }
                Stmt::Forget(local) => {
                    let l = *local;
                    state.held.retain(|(k, _)| k.local != l && k.region.of() != Some(l));
                }
                // the drop or the return is what ends the value here
                Stmt::StorageDead(_) => {}
            }
        }
        let span = data.term_span;
        match &data.term {
            Term::Call { callee, args, dest, .. } => self.call(state, callee, args, dest, span),
            Term::Drop { place, .. } if place.proj.is_empty() => {
                let l = place.local;
                // an assignment drops the old value first
                let replaced = matches!(&data.term, Term::Drop { target, .. }
                    if matches!(body.blocks[*target as usize].stmts.first(), Some(Stmt::Assign(d, _)) if d.local == l));
                state.held.retain(|(k, _)| k.local != l);
                for (key, info) in state.held.iter_mut() {
                    if key.region.of() == Some(l) && info.gone.is_none() {
                        let how = if replaced { Gone::Replaced } else { Gone::Dropped };
                        info.gone = Some((how, span));
                    }
                }
            }
            Term::Switch { value, .. } => {
                self.operand(state, value, span);
            }
            Term::Return => {
                for (key, info) in get_range(state, RETURN).to_vec() {
                    let leaves = match key.region {
                        Region::Slot(o) => o != RETURN,
                        Region::Heap(o) => o != RETURN && info.gone.is_some(),
                        Region::Param { .. } => false,
                    };
                    if leaves {
                        self.report(true, info.at, &key.path, &key.region, info);
                    }
                }
            }
            Term::Drop { .. } | Term::Goto(_) | Term::Unreachable => {}
        }
    }

    /// The state at the start of every block that can be reached.
    fn solve(&mut self, initial: State) -> Vec<Option<State>> {
        let body = self.facts.body;
        let mut entry: Vec<Option<State>> = vec![None; body.blocks.len()];
        entry[0] = Some(initial);
        // in the order of the blocks, which is close to the order they run in
        let mut work = BTreeSet::from([0 as BlockIdx]);
        while let Some(block) = work.pop_first() {
            let mut state = entry[block as usize].clone().expect("a queued block has a state");
            self.transfer(block, &mut state);
            body.blocks[block as usize].term.for_each_successor(|to| {
                let changed = match &mut entry[to as usize] {
                    Some(there) => join(there, &state),
                    slot => {
                        *slot = Some(state.clone());
                        true
                    }
                };
                if changed {
                    work.insert(to);
                }
            });
        }
        entry
    }
}

fn step_into(held: Held, step: Step, hopeful: bool) -> Held {
    held.into_iter()
        .filter_map(|(mut path, mut region, info)| match path.first() {
            Some(head) if *head == step => {
                path.remove(0);
                Some((path, region, info))
            }
            Some(Step::Any) if hopeful || step != Step::Deref => Some((path, region, info)),
            // a part of what a parameter holds
            None if step != Step::Deref => match &mut region {
                Region::Param { path: from, owned: false, .. } if from.len() < 4 => {
                    from.push(step);
                    Some((path, region, info))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Dominators and loops, made only when something was found.
struct Graph {
    /// The immediate dominator of each block that can be reached.
    idom: Vec<Option<BlockIdx>>,
    /// Whether a return can be reached from each block: a block that only panics decides
    /// nothing.
    returns: Vec<bool>,
    loops: Vec<Loop>,
}

struct Loop {
    blocks: BTreeSet<BlockIdx>,
    /// The edge that leaves the loop because its condition does not hold.
    exit: Option<(BlockIdx, BlockIdx)>,
}

impl Graph {
    fn new(body: &Body) -> Graph {
        let n = body.blocks.len();
        let mut preds: Vec<Vec<BlockIdx>> = vec![Vec::new(); n];
        for (b, block) in body.blocks.iter().enumerate() {
            block.term.for_each_successor(|to| preds[to as usize].push(b as BlockIdx));
        }
        let mut returns = vec![false; n];
        let mut work: Vec<BlockIdx> =
            (0..n as u32).filter(|&b| body.blocks[b as usize].term == Term::Return).collect();
        for &b in &work {
            returns[b as usize] = true;
        }
        while let Some(b) = work.pop() {
            for &p in &preds[b as usize] {
                if !returns[p as usize] {
                    returns[p as usize] = true;
                    work.push(p);
                }
            }
        }

        // reverse postorder
        let mut order = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        let mut stack: Vec<(BlockIdx, Vec<BlockIdx>)> = vec![(0, body.blocks[0].term.successors())];
        seen[0] = true;
        while let Some((b, rest)) = stack.last_mut() {
            match rest.pop() {
                Some(next) if !seen[next as usize] => {
                    seen[next as usize] = true;
                    stack.push((next, body.blocks[next as usize].term.successors()));
                }
                Some(_) => {}
                None => {
                    order.push(*b);
                    stack.pop();
                }
            }
        }
        order.reverse();
        let mut number = vec![usize::MAX; n];
        for (i, &b) in order.iter().enumerate() {
            number[b as usize] = i;
        }
        let mut idom: Vec<Option<BlockIdx>> = vec![None; n];
        idom[0] = Some(0);
        let mut changed = true;
        while changed {
            changed = false;
            for &b in order.iter().skip(1) {
                let mut new: Option<BlockIdx> = None;
                for &p in &preds[b as usize] {
                    if idom[p as usize].is_none() {
                        continue;
                    }
                    new = Some(match new {
                        None => p,
                        Some(mut a) => {
                            let mut c = p;
                            while a != c {
                                while number[a as usize] > number[c as usize] {
                                    a = idom[a as usize].expect("a processed block");
                                }
                                while number[c as usize] > number[a as usize] {
                                    c = idom[c as usize].expect("a processed block");
                                }
                            }
                            a
                        }
                    });
                }
                if new.is_some() && idom[b as usize] != new {
                    idom[b as usize] = new;
                    changed = true;
                }
            }
        }
        let mut graph = Graph { idom, returns, loops: Vec::new() };
        let mut headers: HashMap<BlockIdx, BTreeSet<BlockIdx>> = HashMap::new();
        for (b, block) in body.blocks.iter().enumerate() {
            let b = b as BlockIdx;
            if graph.idom[b as usize].is_none() {
                continue;
            }
            for head in block.term.successors() {
                if graph.dominates(head, b) {
                    let blocks = headers.entry(head).or_default();
                    blocks.insert(head);
                    let mut work = vec![b];
                    while let Some(x) = work.pop() {
                        if blocks.insert(x) {
                            work.extend(preds[x as usize].iter().copied());
                        }
                    }
                }
            }
        }
        for (head, blocks) in headers {
            // the condition is what the loop does before it first chooses
            let mut at = head;
            let mut exit = None;
            for _ in 0..blocks.len() {
                let next: Vec<BlockIdx> = body.blocks[at as usize]
                    .term
                    .successors()
                    .into_iter()
                    .filter(|&s| graph.returns[s as usize])
                    .collect();
                match next.as_slice() {
                    [one] if blocks.contains(one) => at = *one,
                    _ => {
                        if matches!(body.blocks[at as usize].term, Term::Switch { .. }) {
                            exit = next.iter().find(|s| !blocks.contains(s)).map(|&s| (at, s));
                        }
                        break;
                    }
                }
            }
            graph.loops.push(Loop { blocks, exit });
        }
        graph
    }

    fn dominates(&self, a: BlockIdx, b: BlockIdx) -> bool {
        let mut at = b;
        loop {
            if at == a {
                return true;
            }
            match self.idom[at as usize] {
                Some(up) if up != at => at = up,
                _ => return false,
            }
        }
    }

    /// Whether every run that passes `from` and does not panic gets to `to`. A loop that
    /// holds both is taken to go round once more.
    fn inevitable(&self, body: &Body, from: BlockIdx, to: BlockIdx) -> bool {
        if from == to {
            return true;
        }
        let skip: Vec<(BlockIdx, BlockIdx)> = self
            .loops
            .iter()
            .filter(|l| l.blocks.contains(&from) && l.blocks.contains(&to))
            .filter_map(|l| l.exit)
            .collect();
        let mut seen = vec![false; body.blocks.len()];
        let mut work = vec![from];
        while let Some(b) = work.pop() {
            if body.blocks[b as usize].term == Term::Return {
                return false;
            }
            for next in body.blocks[b as usize].term.successors() {
                // a whole round of the loop that does not get there
                if next == from && !skip.is_empty() {
                    return false;
                }
                if next != to
                    && self.returns[next as usize]
                    && !seen[next as usize]
                    && !skip.contains(&(b, next))
                {
                    seen[next as usize] = true;
                    work.push(next);
                }
            }
        }
        true
    }
}

/// The locals whose value may end up in a variable or in the result.
fn reaches_a_variable(facts: &Facts) -> Vec<bool> {
    let body = facts.body;
    let mut from: Vec<Vec<LocalIdx>> = vec![Vec::new(); body.locals.len()];
    let mut edge = |op: &Operand, to: LocalIdx| {
        if let Operand::Copy(p) | Operand::Move(p) = op {
            from[to as usize].push(p.local);
        }
    };
    for block in &body.blocks {
        for stmt in &block.stmts {
            let Stmt::Assign(dest, rv) = stmt else { continue };
            let to = dest.local;
            match rv {
                Rvalue::Use(op)
                | Rvalue::Cast(op, _, _)
                | Rvalue::DataPtr(op)
                | Rvalue::Unsize(op, ..)
                | Rvalue::Repeat(op, _) => edge(op, to),
                Rvalue::MakeSlice { ptr, .. } | Rvalue::PtrOffset { ptr, .. } => edge(ptr, to),
                Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => {
                    fields.iter().for_each(|f| edge(f, to))
                }
                Rvalue::Ref(place) => edge(&Operand::Copy(place.clone()), to),
                _ => {}
            }
        }
        if let Term::Call { args, dest, .. } = &block.term
            && facts.can_hold(dest.local)
        {
            args.iter().for_each(|a| edge(a, dest.local));
        }
    }
    let mut reaches: Vec<bool> = body.locals.iter().map(|l| l.name.is_some()).collect();
    reaches[RETURN as usize] = true;
    let mut work: Vec<usize> = (0..body.locals.len()).filter(|&l| reaches[l]).collect();
    while let Some(to) = work.pop() {
        for &l in &from[to] {
            if !reaches[l as usize] {
                reaches[l as usize] = true;
                work.push(l as usize);
            }
        }
    }
    reaches
}

/// Whether a value of this type takes no memory, as far as is easy to tell.
fn zero_sized(env: &Env, ty: &Ty, depth: u32) -> bool {
    match ty {
        Ty::Unit => true,
        Ty::Array(elem, n) => *n == 0 || (depth < 4 && zero_sized(env, elem, depth + 1)),
        Ty::Adt(id, args) if depth < 4 && env.closure_kind(ty).is_none() => {
            env.adt(*id).is_some_and(|def| {
                matches!(&def.kind, ebe_sema::scope::AdtKind::Struct(fields)
                if fields.iter().all(|f| zero_sized(env, &f.ty.subst(args), depth + 1)))
            })
        }
        _ => false,
    }
}

/// Reports what certainly dangles in a body. Also says whether a call of a function that
/// `resolve` knows nothing about could matter.
pub fn check(
    body: &Body,
    env: &Env,
    closure_env: Option<DefId>,
    resolve: &mut Resolver,
) -> (Vec<Diagnostic>, bool) {
    // the borrows: every `&local`
    let mut origins: Vec<(BlockIdx, usize, LocalIdx, LocalIdx)> = Vec::new();
    for (b, block) in body.blocks.iter().enumerate() {
        for (at, stmt) in block.stmts.iter().enumerate() {
            if let Stmt::Assign(dest, Rvalue::Ref(place)) = stmt
                && !place.proj.iter().any(|p| matches!(p, Proj::Deref))
            {
                origins.push((b as BlockIdx, at, dest.local, place.local));
            }
        }
    }
    if origins.is_empty() {
        return (Vec::new(), false);
    }
    // a value that stays until the function returns matters only to the result
    let mut ends = vec![false; body.locals.len()];
    for block in &body.blocks {
        for stmt in &block.stmts {
            if let Stmt::Assign(_, rv) = stmt {
                let ops: &[Operand] = match rv {
                    Rvalue::Use(op) => std::slice::from_ref(op),
                    Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => fields,
                    _ => &[],
                };
                for op in ops {
                    if let Operand::Move(p) = op {
                        ends[p.local as usize] = true;
                    }
                }
            }
        }
        match &block.term {
            Term::Drop { place, .. } if place.proj.is_empty() => ends[place.local as usize] = true,
            Term::Call { args, .. } => {
                for a in args {
                    if let Operand::Move(p) = a {
                        ends[p.local as usize] = true;
                    }
                }
            }
            _ => {}
        }
    }
    let can_return = may_borrow(env, &body.locals[RETURN as usize].ty);
    origins.retain(|&(.., source)| ends[source as usize] || can_return);
    if origins.is_empty() {
        return (Vec::new(), false);
    }
    let facts = Facts::new(body, env, closure_env);
    let reaches = reaches_a_variable(&facts);
    origins.retain(|&(block, at, dest, _)| {
        let Stmt::Assign(_, Rvalue::Ref(place)) = &body.blocks[block as usize].stmts[at] else {
            return false;
        };
        // nothing is ever read through a reference to a value of no size, such as `[]`
        !facts.derefs(place)
            && reaches[dest as usize]
            && facts.holds(dest)
            && !zero_sized(env, &place_ty(&body.locals, place, env), 0)
    });
    if origins.is_empty() {
        return (Vec::new(), false);
    }
    let (found, pending) = certain(&facts, &origins, resolve, false);
    // worth another look with the summaries of the callees only if one could add a report
    let pending = pending && certain(&facts, &origins, resolve, true).0.len() > found.len();

    let mut diags: Vec<Diagnostic> = Vec::new();
    for same in found.chunk_by(|a, b| a.info.borrow == b.info.borrow) {
        let (block, at, ..) = origins[same[0].info.borrow as usize];
        let made_at = body.blocks[block as usize].spans[at];
        // a borrow that gets out is reported there, and not at its uses as well
        for f in same.iter().filter(|f| f.returned == same[0].returned) {
            let diag = if f.returned {
                returned_diag(body, env, f, made_at)
            } else {
                use_diag(body, f, made_at)
            };
            if !diags.iter().any(|d| d.span == diag.span && d.message == diag.message) {
                diags.push(diag);
            }
        }
    }
    (diags, pending)
}

/// What is certainly dangling, sorted by borrow, and whether an unknown function was met.
fn certain(
    facts: &Facts,
    origins: &[(BlockIdx, usize, LocalIdx, LocalIdx)],
    resolve: &mut Resolver,
    hopeful: bool,
) -> (Vec<Found>, bool) {
    let body = facts.body;
    let borrows =
        origins.iter().enumerate().map(|(i, &(block, at, ..))| ((block, at), i as u32)).collect();
    let mut pass = Pass { facts, resolve, borrows, pending: false, hopeful, found: None, block: 0 };
    let entry = pass.solve(State::default());
    // once more, now that every state is settled, to see what dangles
    pass.found = Some(Vec::new());
    for (b, state) in entry.into_iter().enumerate() {
        if let Some(mut state) = state {
            pass.transfer(b as BlockIdx, &mut state);
        }
    }
    let pending = pass.pending;
    let mut found = pass.found.unwrap_or_default();
    if !found.is_empty() {
        let graph = Graph::new(body);
        found.retain(|f| {
            let block = origins[f.info.borrow as usize].0;
            !matches!(f.region, Region::Heap(o) if facts.lent[o as usize])
                && (graph.dominates(block, f.block) || graph.inevitable(body, block, f.block))
        });
        found.sort_by_key(|f| (f.info.borrow, !f.returned, f.span, f.path.len()));
    }
    (found, pending)
}

fn owner(body: &Body, found: &Found) -> (Option<String>, bool) {
    let named = found.region.of().filter(|&l| body.locals[l as usize].name.is_some());
    match named.or(found.info.owner) {
        Some(l) => (body.locals[l as usize].name.clone(), l >= 1 && l <= body.arg_count),
        None => (None, false),
    }
}

fn returned_diag(body: &Body, env: &Env, f: &Found, made_at: Span) -> Diagnostic {
    let (name, param) = owner(body, f);
    let who = if ebe_sema::hir::closure_owner(body.def).is_some() {
        "the closure"
    } else {
        "the function"
    };
    let into = match &f.region {
        Region::Heap(_) => "into",
        _ => "to",
    };
    let closure = env.closure_kind(&body.locals[RETURN as usize].ty).is_some();
    let what = match (f.path.is_empty(), closure) {
        (true, _) => "a reference",
        (false, true) => "a closure that holds a reference",
        (false, false) => "a value that holds a reference",
    };
    let (subject, advice) = match &name {
        Some(n) if param => (
            format!("the parameter `{n}`, which {who} owns and drops when it returns"),
            format!("take `{n}` by reference, or return the value itself or a copy of it"),
        ),
        Some(n) => (
            format!("`{n}`, which is dropped when {who} returns"),
            format!(
                "return `{n}` itself or a copy of it (`.clone()`, `.to_string()`), \
                 or let the caller own it and pass it in by reference"
            ),
        ),
        None => (
            format!("a temporary value, which is dropped when {who} returns"),
            "return the value itself or a copy of it (`.clone()`, `.to_string()`)".to_string(),
        ),
    };
    let diag = Diagnostic::error(f.span, format!("returns {what} {into} {subject}; {advice}"));
    let note = match &name {
        Some(n) => format!("`{n}` is borrowed here"),
        None => "the temporary value is borrowed here".to_string(),
    };
    diag.with_note(made_at, note)
}

/// The name of a local, unless the compiler made it up.
pub(crate) fn written_name(decl: &LocalDecl) -> Option<&String> {
    let made_up = decl.span == (0, 0)
        && decl.name.as_deref().is_some_and(|n| matches!(n, "_iter" | "_env" | "_arg"));
    decl.name.as_ref().filter(|_| !made_up)
}

/// Whether a use is a loop taking its next item, after a change that its own body made: the
/// loop is then what is spoken of, as the program has no name for what it goes over with.
pub(crate) fn is_loop_step(decl: &LocalDecl, used: Span, changed: Span) -> bool {
    let inside = used != changed && used.0 <= changed.0 && changed.1 <= used.1;
    inside && written_name(decl).is_none() && (decl.name.is_some() || decl.span == used)
}

fn use_diag(body: &Body, f: &Found, made_at: Span) -> Diagnostic {
    let (name, _) = owner(body, f);
    let (how, at) = f.info.gone.expect("a use is reported when the value is gone");
    let subject = match &name {
        Some(n) => format!("`{n}`"),
        None => "a temporary value".to_string(),
    };
    let holder = match f.info.via.and_then(|l| written_name(&body.locals[l as usize])) {
        Some(r) if Some(r) != name.as_ref() => format!("`{r}`"),
        _ => "a reference".to_string(),
    };
    let into = match &f.region {
        Region::Heap(_) => "into",
        _ => "to",
    };
    let went = match how {
        Gone::Moved => "was moved",
        Gone::Dropped => "was dropped",
        Gone::Replaced => "got a new value",
    };
    let advice = match (&name, how) {
        (Some(n), Gone::Moved) => {
            format!("use it before `{n}` moves, or copy what you need with `.clone()`")
        }
        (Some(n), _) => {
            format!("copy what you need with `.clone()`, or keep `{n}` alive until then")
        }
        (None, _) => {
            "keep the value in a variable for as long as the reference is used".to_string()
        }
    };
    let note = match how {
        Gone::Moved => format!("{subject} is moved here"),
        Gone::Dropped => format!("{subject} is dropped here"),
        Gone::Replaced => format!("{subject} gets a new value here, which drops the old one"),
    };
    let message =
        format!("use of {holder} that points {into} {subject} after {subject} {went}; {advice}");
    Diagnostic::warning(Code::DanglingReference, f.span, message)
        .with_note(at, note)
        .with_note(made_at, "the reference is made here")
}

/// What calls of the function do with what its arguments point into.
pub fn summarize(
    body: &Body,
    env: &Env,
    closure_env: Option<DefId>,
    resolve: &mut Resolver,
) -> Summary {
    let facts = Facts::new(body, env, closure_env);
    let mut initial = State::default();
    for l in 1..=body.arg_count {
        if facts.holds(l) {
            let region = Region::Param { index: l - 1, path: Vec::new(), owned: false };
            let span = body.locals[l as usize].span;
            let borrow = l - 1;
            initial.make(borrow);
            let key = Key { local: l, path: Vec::new(), region, borrow };
            insert(
                &mut initial.held,
                key,
                Info { gone: None, via: None, owner: None, at: span, borrow },
            );
        }
    }
    let mut summary = Summary { returns: Vec::new(), drops: dropped_params(&facts, resolve) };
    if initial.held.is_empty() || !facts.can_hold(RETURN) {
        return summary;
    }
    let borrows = HashMap::new();
    let mut pass = Pass {
        facts: &facts,
        resolve,
        borrows,
        pending: false,
        hopeful: false,
        found: None,
        block: 0,
    };
    let entry = pass.solve(initial);
    let mut all: Option<Vec<Source>> = None;
    for (b, state) in entry.into_iter().enumerate() {
        let block = &body.blocks[b];
        let Some(mut state) = state else { continue };
        if block.term != Term::Return {
            continue;
        }
        pass.transfer(b as BlockIdx, &mut state);
        let here: Vec<Source> = get_range(&state, RETURN)
            .iter()
            .filter_map(|(key, _)| match &key.region {
                Region::Param { index, path, owned } => Some(Source {
                    param: *index,
                    from: path.clone(),
                    owned: *owned,
                    to: key.path.clone(),
                }),
                _ => None,
            })
            .collect();
        match &mut all {
            Some(all) => all.retain(|s| here.contains(s)),
            None => all = Some(here),
        }
    }
    summary.returns = all.unwrap_or_default();
    summary
}

/// The parameters that are dropped on every path to a return, here or by a function they are
/// given to, and never given away otherwise.
fn dropped_params(facts: &Facts, resolve: &mut Resolver) -> Vec<u32> {
    let body = facts.body;
    let mut graph = None;
    let mut out = Vec::new();
    for l in 1..=body.arg_count {
        if facts.opaque[l as usize] || facts.env.is_copy(&body.locals[l as usize].ty) {
            continue;
        }
        let mut given = false;
        // the blocks after which the value is gone
        let mut drops = vec![false; body.blocks.len()];
        let moves = |op: &Operand| matches!(op, Operand::Move(p) if p.local == l);
        for (b, block) in body.blocks.iter().enumerate() {
            for stmt in &block.stmts {
                given |= match stmt {
                    Stmt::Assign(_, Rvalue::Use(op)) => moves(op),
                    Stmt::Assign(_, Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields)) => {
                        fields.iter().any(moves)
                    }
                    Stmt::Forget(local) => *local == l,
                    _ => false,
                };
            }
            match &block.term {
                Term::Drop { place, .. } if place.proj.is_empty() && place.local == l => {
                    drops[b] = true
                }
                Term::Call { callee, args, .. } => {
                    for (i, arg) in args.iter().enumerate() {
                        if !moves(arg) {
                            continue;
                        }
                        let dropped = matches!(callee, Callee::Fn(id, _)
                            if resolve(*id).is_some_and(|s| s.drops.contains(&(i as u32))));
                        drops[b] |= dropped;
                        given |= !dropped;
                    }
                }
                _ => {}
            }
        }
        if given || !drops.contains(&true) {
            continue;
        }
        // no way from the entry to a return without a drop of it
        let graph = graph.get_or_insert_with(|| Graph::new(body));
        let mut seen = vec![false; body.blocks.len()];
        let mut work = vec![0 as BlockIdx];
        seen[0] = true;
        let kept = loop {
            let Some(b) = work.pop() else { break false };
            let block = &body.blocks[b as usize];
            if block.term == Term::Return {
                break true;
            }
            if drops[b as usize] {
                continue;
            }
            for next in block.term.successors() {
                if graph.returns[next as usize] && !seen[next as usize] {
                    seen[next as usize] = true;
                    work.push(next);
                }
            }
        };
        if !kept {
            out.push(l - 1);
        }
    }
    out
}
