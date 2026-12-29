//! Whether a struct is read as a whole somewhere: formatted, compared, hashed, cloned, put
//! behind a `dyn` type, passed to C or looked at as memory. Each of its fields is then read,
//! whether or not code names it.
//!
//! Generic code does most of this for types it does not name, as `Vec` does when it compares
//! itself. So the code the project calls with such a struct is followed, with the type
//! arguments it is called with, much as a build instantiates it. Only calls whose arguments
//! hold one of the structs in question are followed.
//!
//! What a body says does not depend on which structs are asked about, so it is noted once for
//! each checked file, and for each instance of a generic function, and kept until the file is
//! checked again. A request only puts the notes together.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use ebe_mir::{Body, Callee, Const, Glue, Operand, Rvalue, Stmt, Term, place_ty};
use ebe_sema::scope::Env;
use ebe_sema::ty::{DefId, Diagnostic, Ty};

use super::{Candidate, Unused};
use crate::{Checked, Session};

/// Past this many instances of generic code, which only code that grows its type arguments
/// reaches, every field counts as read.
const MOST: usize = 20_000;

/// The core types with a destructor that only frees memory: a field of one of them does
/// nothing but hold a value, which something has to read.
const PLAIN_OWNERS: [&str; 8] =
    ["Vec", "Box", "String", "Map", "Set", "Deque", "SortedMap", "SortedSet"];

struct Types<'a> {
    env: &'a Env,
    /// The structs with a field that may be unread, and are not yet seen to be read whole.
    wanted: HashSet<DefId>,
    observed: HashSet<Ty>,
    /// Whether the declaration of a type can lead to one of the structs, as first asked.
    reaches: HashMap<DefId, bool>,
}

impl Types<'_> {
    /// Whether a value of the type can hold one of the structs in question.
    /// The structs asked about only get fewer, so an old answer follows too much and never
    /// too little.
    fn holds_wanted(&mut self, ty: &Ty) -> bool {
        match ty {
            Ty::Adt(id, targs) => targs.iter().any(|t| self.holds_wanted(t)) || self.reaches(*id),
            other => {
                let mut found = false;
                each_part(other, &mut |part| found = found || self.holds_wanted(part));
                found
            }
        }
    }

    /// What the fields lead to, whatever the type arguments are: those are looked at where
    /// they are written.
    fn reaches(&mut self, id: DefId) -> bool {
        if let Some(known) = self.reaches.get(&id) {
            return *known;
        }
        let mut seen = HashSet::new();
        let mut todo = vec![Ty::Adt(id, Vec::new())];
        let mut found = false;
        while !found && let Some(ty) = todo.pop() {
            match &ty {
                Ty::Adt(id, targs) => {
                    todo.extend(targs.iter().cloned());
                    if self.wanted.contains(id) {
                        found = true;
                    } else if seen.insert(*id)
                        && let Some(adt) = self.env.adt(*id)
                    {
                        let variants = adt.variants().iter().flat_map(|v| v.fields.iter());
                        todo.extend(
                            adt.struct_fields().iter().chain(variants).map(|f| f.ty.clone()),
                        );
                    }
                }
                // what an associated type stands for is not looked up here
                Ty::Proj(_) => found = true,
                other => each_part(other, &mut |part| todo.push(part.clone())),
            }
        }
        self.reaches.insert(id, found);
        found
    }

    fn fields(&self, id: DefId, targs: &[Ty]) -> Vec<Ty> {
        let Some(adt) = self.env.adt(id) else { return Vec::new() };
        let variants = adt.variants().iter().flat_map(|v| v.fields.iter());
        adt.struct_fields().iter().chain(variants).map(|f| f.ty.subst(targs)).collect()
    }

    /// A value of the type is read as a whole, and with it everything it holds.
    fn observe(&mut self, ty: &Ty) {
        // a type that grows as it is taken apart is not followed to the end
        if depth(ty) > 12 || !self.holds_wanted(ty) || !self.observed.insert(ty.clone()) {
            return;
        }
        if let Ty::Adt(id, targs) = ty {
            self.wanted.remove(id);
            targs.iter().for_each(|t| self.observe(t));
            for field in self.fields(*id, targs) {
                self.observe(&field);
            }
        } else {
            let mut parts = Vec::new();
            each_part(ty, &mut |part| parts.push(part.clone()));
            parts.iter().for_each(|p| self.observe(p));
        }
    }

    /// Whether dropping a value of the type may do more than free memory, so that keeping
    /// one is a use of it.
    fn keeps_something(&self, ty: &Ty, seen: &mut HashSet<DefId>) -> bool {
        match ty {
            Ty::Adt(id, targs) => {
                let Some(adt) = self.env.adt(*id) else { return true };
                if adt.drop_fn.is_some()
                    && !(adt.in_core() && PLAIN_OWNERS.contains(&adt.name.as_str()))
                {
                    return true;
                }
                if targs.iter().any(|t| self.keeps_something(t, seen)) {
                    return true;
                }
                // what a container of the core library owns is in its arguments
                !adt.in_core()
                    && seen.insert(*id)
                    && self.fields(*id, targs).iter().any(|f| self.keeps_something(f, seen))
            }
            // nothing is known of these
            Ty::Param(_) | Ty::Proj(_) | Ty::Dyn(_) => true,
            Ty::Ref(..) | Ty::Ptr(_) | Ty::FnPtr(..) => false,
            other => {
                let mut parts = Vec::new();
                each_part(other, &mut |part| parts.push(part.clone()));
                parts.iter().any(|p| self.keeps_something(p, seen))
            }
        }
    }
}

/// Calls `f` with each type that `ty` is made of.
fn each_part(ty: &Ty, f: &mut impl FnMut(&Ty)) {
    match ty {
        Ty::Ref(inner, _) | Ty::Ptr(inner) | Ty::Array(inner, _) | Ty::Slice(inner, _) => f(inner),
        Ty::FnPtr(params, ret) => {
            params.iter().for_each(&mut *f);
            f(ret);
        }
        _ => {}
    }
}

fn depth(ty: &Ty) -> usize {
    let mut deepest = 0;
    match ty {
        Ty::Adt(_, targs) => targs.iter().for_each(|t| deepest = deepest.max(depth(t))),
        other => each_part(other, &mut |t| deepest = deepest.max(depth(t))),
    }
    deepest + 1
}

/// What bodies read as a whole, construct and call, whatever is asked about them.
#[derive(Default)]
pub(crate) struct Notes {
    /// The types of values that are read as a whole.
    read: HashSet<Ty>,
    /// The variants constructed.
    made: HashSet<(DefId, u32)>,
    /// The functions called with type arguments.
    calls: HashSet<(DefId, Vec<Ty>)>,
}

/// The notes of one checked file.
pub(crate) struct Noted {
    /// Which check of the file they are of. A weak pointer also keeps its address from
    /// being used again.
    of: Weak<Checked>,
    /// The bodies as they are written.
    written: Option<Arc<Notes>>,
    /// The structs and enums the file declares.
    types: Vec<(String, DefId)>,
    instances: HashMap<(DefId, Vec<Ty>), Arc<Notes>>,
}

pub(crate) type NotedFiles = HashMap<String, Noted>;

fn noted<'n>(files: &'n mut NotedFiles, path: &str, checked: &Arc<Checked>) -> &'n mut Noted {
    let fresh = || {
        let (written, types, instances) = (None, Vec::new(), HashMap::new());
        Noted { of: Arc::downgrade(checked), written, types, instances }
    };
    let entry = files.entry(path.to_string()).or_insert_with(fresh);
    if !std::ptr::eq(entry.of.as_ptr(), Arc::as_ptr(checked)) {
        *entry = fresh();
    }
    entry
}

impl Notes {
    fn call(&mut self, def: DefId, targs: Vec<Ty>) {
        if !targs.is_empty() {
            self.calls.insert((def, targs));
        }
    }

    /// `targs` are the arguments of this instance, or `None` for the body as it is written.
    /// `memory` says to count casts to raw pointers and sizes, which the core library's
    /// containers do with everything they hold.
    fn body(&mut self, env: &Env, body: &Body, targs: Option<&[Ty]>, memory: bool) {
        let subst = |ty: &Ty| match targs {
            Some(targs) => ty.subst(targs),
            None => ty.clone(),
        };
        let subst_all = |tys: &[Ty]| tys.iter().map(subst).collect::<Vec<_>>();
        for block in &body.blocks {
            for stmt in &block.stmts {
                let Stmt::Assign(_, rvalue) = stmt else { continue };
                if let Rvalue::Aggregate { ty: Ty::Adt(id, _), variant: Some(variant), .. } = rvalue
                {
                    self.made.insert((*id, *variant));
                }
                if let Rvalue::Cast(_, from, to) = rvalue
                    && memory
                    && matches!(to, Ty::Ptr(_))
                {
                    self.read.insert(subst(from));
                }
                // the conversion reads the type to make its table
                if let Rvalue::Unsize(_, from, _) = rvalue {
                    self.read.insert(subst(from));
                }
                operands(rvalue, &mut |op| self.constant(op, &subst, memory));
            }
            let Term::Call { callee, args, .. } = &block.term else {
                if let Term::Switch { value, .. } = &block.term {
                    self.constant(value, &subst, memory);
                }
                continue;
            };
            args.iter().for_each(|a| self.constant(a, &subst, memory));
            let passed = match callee {
                Callee::Order(_, ty) => {
                    self.read.insert(subst(ty));
                    false
                }
                Callee::Glue(glue, ty) => {
                    if *glue != Glue::Drop {
                        self.read.insert(subst(ty));
                    }
                    false
                }
                Callee::Fn(def, targs) => {
                    let targs = subst_all(targs);
                    self.call(*def, targs);
                    env.fn_sig(*def).is_some_and(|sig| sig.is_extern || sig.export.is_some())
                }
                // which impl runs is not known here
                Callee::TraitFn(_, targs) => {
                    self.read.extend(subst_all(targs));
                    false
                }
                // C may be what is on the other side of a function pointer
                Callee::Value(operand) => {
                    self.constant(operand, &subst, memory);
                    true
                }
                Callee::Ptr(operand) => {
                    self.constant(operand, &subst, memory);
                    false
                }
                Callee::ConstAssert(_) => false,
            };
            if passed {
                for arg in args {
                    if let Operand::Copy(place) | Operand::Move(place) = arg {
                        self.read.insert(subst(&place_ty(&body.locals, place, env)));
                    }
                }
            }
        }
    }

    fn constant(&mut self, operand: &Operand, subst: &impl Fn(&Ty) -> Ty, memory: bool) {
        let Operand::Const(constant) = operand else { return };
        match constant {
            Const::VariantCtor(def, _, Some(variant)) => _ = self.made.insert((*def, *variant)),
            Const::Fn(def, targs) | Const::ConstBlock(def, targs) => {
                self.call(*def, targs.iter().map(subst).collect());
            }
            Const::Closure { def, targs, .. } => self.call(*def, targs.iter().map(subst).collect()),
            Const::Vtable(ty, _) | Const::TypeInfo(ty) | Const::SchemaInfo(ty) => {
                _ = self.read.insert(subst(ty))
            }
            Const::SizeOf(ty) if memory => _ = self.read.insert(subst(ty)),
            _ => {}
        }
    }
}

/// The notes of a request, put together.
struct Visit<'a> {
    types: Types<'a>,
    /// The variants some code constructs.
    made: HashSet<(DefId, u32)>,
    todo: Vec<(DefId, Vec<Ty>)>,
    seen: HashSet<(DefId, Vec<Ty>)>,
}

impl Visit<'_> {
    /// Whether code seen so far constructs the variant called `name`.
    fn made(&self, adt: DefId, name: &str) -> bool {
        let variants = self.types.env.adt(adt).map(|a| a.variants());
        variants
            .and_then(|v| v.iter().position(|v| v.name == name))
            .is_none_or(|i| self.made.contains(&(adt, i as u32)))
    }

    fn add(&mut self, notes: &Notes) {
        for ty in &notes.read {
            self.types.observe(ty);
        }
        self.made.extend(notes.made.iter().copied());
        for (def, targs) in &notes.calls {
            let follow = targs.iter().any(|t| self.types.holds_wanted(t));
            if follow && self.seen.insert((*def, targs.clone())) {
                self.todo.push((*def, targs.clone()));
            }
        }
    }
}

fn operands(rvalue: &Rvalue, f: &mut impl FnMut(&Operand)) {
    match rvalue {
        Rvalue::Use(a)
        | Rvalue::UnOp(_, a)
        | Rvalue::Cast(a, ..)
        | Rvalue::Unsize(a, ..)
        | Rvalue::Repeat(a, _) => f(a),
        Rvalue::BinOp(_, a, b) => {
            f(a);
            f(b);
        }
        Rvalue::Aggregate { fields, .. } | Rvalue::Array(fields) => fields.iter().for_each(f),
        _ => {}
    }
}

impl Session<'_> {
    fn declared_types(&mut self, path: &str) -> Vec<(String, DefId)> {
        let (Some(file), Some(items)) = (self.file_id(path), self.items(path)) else {
            return Vec::new();
        };
        let env = self.packages().env.clone();
        let defs = items.tree.defs.iter().enumerate();
        defs.map(|(position, def)| {
            (def.name.clone(), DefId { file, index: items.tree.def_index(position) })
        })
        .filter(|(_, id)| env.adt(*id).is_some())
        .collect()
    }

    /// The warnings of the candidates that no code reads as a whole, or constructs. `files`
    /// are the project's, all of which check: a function that does not check is not here to
    /// be looked at.
    pub(super) fn unread(
        &mut self,
        files: Vec<(String, Arc<Checked>)>,
        candidates: Vec<Candidate>,
        exposed: &HashSet<String>,
    ) -> Vec<(String, Diagnostic)> {
        if candidates.is_empty() {
            return Vec::new();
        }
        let env = self.packages().env.clone();
        let types = Types {
            env: &env,
            wanted: HashSet::new(),
            observed: HashSet::new(),
            reaches: HashMap::new(),
        };
        // first what the declaration alone settles, so that nothing is walked for it
        let candidates: Vec<Candidate> = candidates
            .into_iter()
            .filter(|candidate| {
                let Some(adt) = env.adt(candidate.adt) else { return false };
                match &candidate.member {
                    Unused::Field(name) => adt.struct_fields().iter().any(|f| {
                        f.name == *name && !types.keeps_something(&f.ty, &mut HashSet::new())
                    }),
                    Unused::Variant(_) => true,
                }
            })
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        let fields = candidates.iter().filter(|c| matches!(c.member, Unused::Field(_)));
        let types = Types { wanted: fields.map(|c| c.adt).collect(), ..types };
        let mut visit =
            Visit { types, made: HashSet::new(), todo: Vec::new(), seen: HashSet::new() };
        // no use is missed by stopping once every candidate is found to be used
        let settled = |visit: &Visit| {
            candidates.iter().all(|candidate| match &candidate.member {
                Unused::Field(_) => !visit.types.wanted.contains(&candidate.adt),
                Unused::Variant(name) => visit.made(candidate.adt, name),
            })
        };
        // of a buffer that is only asked about, nothing is kept
        let keep = self.speculative.is_none();
        let mut kept =
            if keep { std::mem::take(&mut self.st.dead_notes) } else { NotedFiles::new() };
        let fresh: Vec<&(String, Arc<Checked>)> = files
            .iter()
            .filter(|(path, checked)| noted(&mut kept, path, checked).written.is_none())
            .collect();
        let made = crate::par::map(&fresh, |(_, checked)| {
            let mut notes = Notes::default();
            checked.mir.iter().for_each(|body| notes.body(&env, body, None, true));
            Arc::new(notes)
        });
        for ((path, checked), notes) in fresh.into_iter().zip(made) {
            let types = self.declared_types(path);
            let entry = noted(&mut kept, path, checked);
            entry.written = Some(notes);
            entry.types = types;
        }
        for (path, checked) in &files {
            let entry = noted(&mut kept, path, checked);
            // what a library shows, its users may format or compare
            for (name, id) in &entry.types {
                if exposed.contains(name) {
                    visit.types.observe(&Ty::Adt(*id, Vec::new()));
                }
            }
            if let Some(notes) = &entry.written {
                visit.add(notes);
            }
        }
        let mut loaded: HashMap<String, Arc<Checked>> = files.into_iter().collect();
        let mut too_many = false;
        while !settled(&visit)
            && let Some((def, targs)) = visit.todo.pop()
        {
            too_many = visit.seen.len() > MOST;
            if too_many {
                break;
            }
            let Some(path) = self.logical_of(def.file) else { continue };
            let checked = match loaded.get(&path) {
                Some(checked) => checked.clone(),
                None => {
                    let Some((checked, _)) = self.checked(&path) else { continue };
                    loaded.insert(path.clone(), checked.clone());
                    checked
                }
            };
            let entry = noted(&mut kept, &path, &checked);
            let notes = entry.instances.entry((def, targs)).or_insert_with_key(|(def, targs)| {
                let mut notes = Notes::default();
                if let Some(body) = checked.mir.iter().find(|b| b.def == *def) {
                    notes.body(&env, body, Some(targs), !path.starts_with("core/"));
                }
                Arc::new(notes)
            });
            let notes = notes.clone();
            visit.add(&notes);
        }
        if keep {
            self.st.dead_notes = kept;
        }
        if too_many || settled(&visit) {
            return Vec::new();
        }
        candidates
            .into_iter()
            .filter(|candidate| match &candidate.member {
                Unused::Field(_) => visit.types.wanted.contains(&candidate.adt),
                Unused::Variant(name) => !visit.made(candidate.adt, name),
            })
            .map(|candidate| candidate.diagnostic)
            .collect()
    }
}
