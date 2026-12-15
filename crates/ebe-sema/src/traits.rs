//! Which impl answers for a type, and whether one does.

use crate::infer::{InferTable, VarKind};
use std::collections::BTreeSet;

use crate::scope::{
    Bound, Env, FnSig, ImplDef, ImplId, LangTrait, Marker, TraitDef, head_key, match_ty,
};
use crate::item_tree::SelfKind;
use crate::ty::{ClosureKind, DefId, DynTy, Proj, TraitRef, Ty};

/// What generic code may take for granted about its type parameters: the bounds it
/// declares, and the supertraits those bring with them.
pub fn elaborate(env: &Env, bounds: &[Bound]) -> Vec<Bound> {
    elaborate_with(|id| env.trait_def(id), bounds)
}

/// `elaborate`, for code that knows traits the environment does not have yet.
pub fn elaborate_with<'t>(lookup: impl Fn(DefId) -> Option<&'t TraitDef>, bounds: &[Bound]) -> Vec<Bound> {
    let mut out: Vec<Bound> = Vec::new();
    let mut todo: Vec<Bound> = bounds.iter().rev().cloned().collect();
    while let Some(bound) = todo.pop() {
        if out.contains(&bound) {
            continue;
        }
        if let Some(tr) = lookup(bound.trait_ref.trait_id) {
            let mut args = vec![bound.ty.clone()];
            args.extend(bound.trait_ref.args.iter().cloned());
            for sup in tr.supertraits.iter().rev() {
                todo.push(Bound {
                    ty: bound.ty.clone(),
                    trait_ref: sup.subst(&args),
                    assoc_eq: Vec::new(),
                });
            }
        }
        out.push(bound);
    }
    out
}

/// The impl of a trait that is for `self_ty`, with the type arguments it is used at.
/// `viewer` is the owner of the code that asks, which sees its own impls and those of
/// what it depends on; `None` asks for the program as a whole.
pub fn select_impl<'e>(
    env: &'e Env,
    viewer: Option<&str>,
    tr: &TraitRef,
    self_ty: &Ty,
) -> Option<(&'e ImplDef, Vec<Ty>)> {
    let head = head_key(self_ty)?;
    let impls = match viewer {
        Some(viewer) => env.impls_for(tr.trait_id, &head, viewer),
        None => env.all_impls_for(tr.trait_id, &head),
    };
    for imp in impls {
        let mut bound = vec![None; imp.generics.len()];
        if match_ty(&imp.self_ty, self_ty, &mut bound)
            && imp.trait_ref.args.len() == tr.args.len()
            && imp.trait_ref.args.iter().zip(&tr.args).all(|(p, a)| match_ty(p, a, &mut bound))
        {
            return Some((imp, bound.into_iter().map(|t| t.unwrap_or(Ty::Error)).collect()));
        }
    }
    None
}

/// How many impls deep a bound is followed: `W<W<W<i32>>>: Depth` takes three and one for
/// `i32`. Well above what a chain of iterator adapters or generated code comes to.
pub const MAX_IMPL_DEPTH: u32 = 256;

thread_local! {
    /// Whether the last [unmet] on this thread gave up at [MAX_IMPL_DEPTH].
    static TOO_DEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the bound the last [unmet] returned is where it gave up, and not one it found
/// to fail: the type may well implement the trait.
pub fn gave_up() -> bool {
    TOO_DEEP.with(|deep| deep.get())
}

/// What to say when [gave_up] is true.
pub fn gave_up_message(ty: &str, tr: &str) -> String {
    format!(
        "cannot tell whether `{ty}` implements `{tr}`: the impls that say so are nested more than \
         {MAX_IMPL_DEPTH} levels deep"
    )
}

/// Why a type does not implement a trait: the bound that fails, which is the one asked
/// about or one that the impl for the type asks in turn. `None` when the type implements
/// the trait: a bound in `assumed` says so, or an impl is for the type and what that impl
/// asks of its own type parameters holds as well.
pub fn unmet(env: &Env, assumed: &[Bound], viewer: Option<&str>, ty: &Ty, tr: &TraitRef) -> Option<Bound> {
    TOO_DEEP.with(|deep| deep.set(false));
    fn go(
        env: &Env,
        assumed: &[Bound],
        viewer: Option<&str>,
        ty: &Ty,
        tr: &TraitRef,
        depth: u32,
    ) -> Option<Bound> {
        if ty.has_error() || tr.args.iter().any(Ty::has_error) {
            return None; // reported where the type went wrong
        }
        if assumed.iter().any(|b| b.is(ty, tr)) {
            return None;
        }
        // a `dyn Shape` is a `Shape`, and whatever a `Shape` has to be as well
        if let Ty::Dyn(d) = ty
            && dyn_traits(env, d).contains(tr)
        {
            return None;
        }
        // `Send` and `Sync` are a matter of what the type is made of
        if let Some(marker) = env.marker(tr.trait_id) {
            return blocked(env, assumed, marker, ty).map(|b| Bound {
                trait_ref: env.marker_ref(b.marker).unwrap_or_else(|| tr.clone()),
                ty: b.ty,
                assoc_eq: Vec::new(),
            });
        }
        let failed = || Some(Bound { ty: ty.clone(), trait_ref: tr.clone(), assoc_eq: Vec::new() });
        // `impl<T: Shape> Shape for Vec<T>` asked about ever deeper types has no end
        if depth > MAX_IMPL_DEPTH {
            TOO_DEEP.with(|deep| deep.set(true));
            return failed();
        }
        let Some((imp, args)) = select_impl(env, viewer, tr, ty) else {
            // no impl: what the compiler derives for every type that can have it
            return match env.lang_trait(tr.trait_id) {
                Some(lang) if derives(env, lang, ty) => None,
                _ => failed(),
            };
        };
        imp.bounds.iter().find_map(|b| {
            let b = b.subst(&args);
            let b = Bound {
                ty: normalize(env, assumed, viewer, &b.ty),
                trait_ref: TraitRef {
                    trait_id: b.trait_ref.trait_id,
                    args: b.trait_ref.args.iter().map(|a| normalize(env, assumed, viewer, a)).collect(),
                },
                assoc_eq: b.assoc_eq,
            };
            go(env, assumed, viewer, &b.ty, &b.trait_ref, depth + 1).or_else(|| {
                // the impl asks for more than the trait: what an associated type is
                assoc_mismatch(env, assumed, viewer, &b).map(|_| b.clone())
            })
        })
    }
    go(env, assumed, viewer, ty, tr, 0)
}

/// Why a value of some type cannot cross between threads: the part of it that is not
/// `Send` or `Sync`, and how to get to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    /// What the part would have to be.
    pub marker: Marker,
    /// The type of the part.
    pub ty: Ty,
    /// The fields that lead to it, from the outside in. Empty when it is the type itself.
    pub path: Vec<String>,
    /// A type met on the way that is not a field of the one before it, as the element of
    /// a `Vec` is not: the type, and how much of `path` leads up to it.
    pub inside: Option<(usize, Ty)>,
    pub why: BlockedBy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockedBy {
    /// A `*T`: nothing says who owns what it points at.
    RawPointer,
    /// A `&mut T` or `[mut T]`: it is copied, not moved, so both threads would write.
    MutableReference,
    /// A type parameter or an associated type that no bound says anything about.
    Unknown,
    /// A `dyn Trait` whose trait does not ask for it.
    Dyn,
    /// `impl !Sync for ..`
    Declared,
    /// A closure that is not written as a `send` or `sync` closure: its type says nothing
    /// of what it captured.
    PlainClosure,
    /// What the `unchecked impl` of the type asks of a type parameter does not hold.
    Unmet(Bound),
}

/// The part of `ty` that keeps it from being `Send` or `Sync`, or `None` when nothing does.
///
/// A struct or an enum is what its fields are, unless it has an impl that says otherwise.
/// A type that contains itself, as a list does through a `Box`, is taken to be fine while
/// its other parts are looked at.
/// Whether a value of type `ty` may point into another value: hold a reference, a view
/// (`str`, `[T]`), a raw pointer of its own, a `dyn` reference, or a closure (whose type does not
/// say what it captured). What a type that cleans up after itself (`Vec`, `String`, `Box`,
/// `Map`, a lock's guard) holds through a raw pointer is its own, and is looked into instead.
/// A type parameter may become any of these, so it may borrow.
///
/// This decides how long the temporaries of a `let` live: a value that cannot point into one
/// lets them go at the end of the `let`, as nothing can be left pointing at them.
pub fn may_borrow(env: &Env, ty: &Ty) -> bool {
    fn go(env: &Env, ty: &Ty, owned: bool, seen: &mut BTreeSet<Ty>) -> bool {
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Unit | Ty::Never | Ty::FnPtr(..) => false,
            Ty::Ref(..) | Ty::Slice(..) | Ty::Str | Ty::Dyn(_) => true,
            Ty::Param(_) | Ty::Proj(_) | Ty::Infer(_) | Ty::Error => true,
            // the memory of a type that frees it in its `drop` is its own
            Ty::Ptr(inner) => !owned || go(env, inner, false, seen),
            Ty::Array(inner, _) => go(env, inner, owned, seen),
            Ty::Adt(..) if env.closure_kind(ty).is_some() => true,
            Ty::Adt(id, args) => {
                if !seen.insert(ty.clone()) {
                    return false;
                }
                let Some(def) = env.adt(*id) else { return true };
                let owns = def.drop_fn.is_some();
                let fields: Vec<Ty> = match &def.kind {
                    crate::scope::AdtKind::Struct(fields) => fields.iter().map(|f| f.ty.subst(args)).collect(),
                    crate::scope::AdtKind::Enum(variants) => {
                        variants.iter().flat_map(|v| v.fields.iter().map(|f| f.ty.subst(args))).collect()
                    }
                };
                fields.iter().any(|field| go(env, field, owns, seen))
            }
        }
    }
    go(env, ty, false, &mut BTreeSet::new())
}

pub fn blocked(env: &Env, assumed: &[Bound], marker: Marker, ty: &Ty) -> Option<Blocked> {
    struct Walk<'a> {
        env: &'a Env,
        assumed: &'a [Bound],
        seen: BTreeSet<(Marker, Ty)>,
        path: Vec<String>,
        inside: Option<(usize, Ty)>,
    }
    impl Walk<'_> {
        fn fail(&self, marker: Marker, ty: &Ty, why: BlockedBy) -> Option<Blocked> {
            Some(Blocked {
                marker,
                ty: ty.clone(),
                path: self.path.clone(),
                inside: self.inside.clone(),
                why,
            })
        }

        fn go(&mut self, marker: Marker, ty: &Ty, depth: u32) -> Option<Blocked> {
            let env = self.env;
            let tr = env.marker_ref(marker)?;
            if self.assumed.iter().any(|b| b.is(ty, &tr)) {
                return None;
            }
            match ty {
                Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit | Ty::Never => None,
                Ty::FnPtr(..) | Ty::Infer(_) | Ty::Error => None,
                Ty::Ptr(_) => self.fail(marker, ty, BlockedBy::RawPointer),
                Ty::Ref(_, true) | Ty::Slice(_, true) => self.fail(marker, ty, BlockedBy::MutableReference),
                // a shared view is used by whoever holds a copy of it, at once
                Ty::Ref(inner, false) | Ty::Slice(inner, false) => self.go(Marker::Sync, inner, depth),
                Ty::Array(inner, _) => self.go(marker, inner, depth),
                Ty::Param(_) | Ty::Proj(_) => self.fail(marker, ty, BlockedBy::Unknown),
                Ty::Dyn(d) => match dyn_traits(env, d).contains(&tr) {
                    true => None,
                    false => self.fail(marker, ty, BlockedBy::Dyn),
                },
                Ty::Adt(..) if env.closure_kind(ty) == Some(ClosureKind::Plain) => {
                    self.fail(marker, ty, BlockedBy::PlainClosure)
                }
                Ty::Adt(id, args) => {
                    if let Some((imp, impl_args)) = select_impl(env, None, &tr, ty) {
                        if imp.negative {
                            return self.fail(marker, ty, BlockedBy::Declared);
                        }
                        // what the promise is made under
                        return imp.bounds.iter().find_map(|b| {
                            let b = b.subst(&impl_args);
                            match env.marker(b.trait_ref.trait_id) {
                                Some(inner) => {
                                    let outer = self.inside.replace((self.path.len(), b.ty.clone()));
                                    let found = self.go(inner, &b.ty, depth + 1);
                                    self.inside = outer;
                                    found
                                }
                                None => unmet(env, self.assumed, None, &b.ty, &b.trait_ref)
                                    .and_then(|failed| self.fail(marker, ty, BlockedBy::Unmet(failed))),
                            }
                        });
                    }
                    // a type that grows as it is looked into has no end; one that comes
                    // back to itself is as good as the rest of it
                    if depth > 64 || !self.seen.insert((marker, ty.clone())) {
                        return None;
                    }
                    let adt = env.adt(*id)?;
                    for field in adt.all_fields() {
                        self.path.push(field.name.clone());
                        let found = self.go(marker, &field.ty.subst(args), depth + 1);
                        self.path.pop();
                        if found.is_some() {
                            return found;
                        }
                    }
                    None
                }
            }
        }
    }
    Walk { env, assumed, seen: BTreeSet::new(), path: Vec::new(), inside: None }.go(marker, ty, 0)
}

/// Why a type is not `Send` or `Sync`, in words: who asks (`origin`), the part of the type
/// that is in the way, where that part is, and what can be done about it. `generics` are
/// the names of the type parameters in scope.
pub fn explain_blocked(
    env: &Env,
    generics: &[String],
    ty: &Ty,
    marker: Marker,
    found: &Blocked,
    origin: &str,
) -> String {
    let show = |ty: &Ty| env.display(ty, generics);
    let mut out = format!("`{}` is not `{}`{origin}", show(ty), marker.name());
    let part = show(&found.ty);
    let inner = found.marker.name();
    let field = |path: &[String]| format!("field `{}`", path.join("."));
    match &found.inside {
        Some((at, held)) => {
            let (outer, rest) = found.path.split_at((*at).min(found.path.len()));
            let held_name = show(held);
            let lead = match outer.is_empty() {
                true => format!("it holds a `{held_name}`"),
                false => format!("its {} holds a `{held_name}`", field(outer)),
            };
            if !rest.is_empty() {
                out.push_str(&format!(": {lead}, whose {} holds a `{part}`", field(rest)));
            } else if *held != found.ty {
                out.push_str(&format!(": {lead}, which holds a `{part}`"));
            } else {
                out.push_str(&format!(": {lead}"));
            }
            out.push_str(&format!(", which is not `{inner}`"));
        }
        None if !found.path.is_empty() => out.push_str(&format!(
            ": its {} holds a `{part}`, which is not `{inner}`",
            field(&found.path)
        )),
        None if found.ty != *ty => {
            out.push_str(&format!(": it holds a `{part}`, which is not `{inner}`"));
        }
        None => {}
    }
    let why = match &found.why {
        BlockedBy::RawPointer => format!(
            "a raw pointer says nothing of who owns what it points at; a type that owns it says \
             so with `unchecked impl {inner} for ..`"
        ),
        BlockedBy::MutableReference => {
            "a `&mut` is copied, not moved, so both threads could write through it".to_string()
        }
        BlockedBy::Unknown => format!("add the bound `{part}: {inner}`"),
        BlockedBy::Dyn => {
            let name = match &found.ty {
                Ty::Dyn(d) => env.trait_def(d.trait_ref.trait_id).map_or("Trait", |t| t.name.as_str()),
                _ => "Trait",
            };
            format!("the trait does not ask for it; write `trait {name}: {inner}`")
        }
        BlockedBy::Declared => format!("it is declared `!{inner}`"),
        BlockedBy::PlainClosure => {
            let kind = if found.marker == Marker::Sync { "sync" } else { "send" };
            format!(
                "its type says nothing of what it captured; a closure is `{inner}` where it is \
                 written for a `{kind} {part}`"
            )
        }
        BlockedBy::Unmet(bound) => format!(
            "`{}` does not implement `{}`",
            show(&bound.ty),
            env.display_trait(&bound.trait_ref, generics)
        ),
    };
    format!("{out}: {why}")
}

/// Whether the compiler derives an operation for a type that has no impl of its trait.
/// A type parameter is given the benefit of the doubt: it is judged once it is known.
fn derives(env: &Env, lang: LangTrait, ty: &Ty) -> bool {
    match lang {
        // a `dyn` value prints as what it is, through the table of its type
        LangTrait::Fmt => true,
        // nothing else can be derived for a value whose type is only known at run time
        _ if lang.derived() && env.dyn_inside(ty, lang == LangTrait::Clone).is_some() => false,
        LangTrait::Eq => true,
        LangTrait::Hash => env.hash_blocker(ty).is_none(),
        // an address has no order worth relying on
        LangTrait::Ord => env.ord_blocker(ty).is_none(),
        LangTrait::Clone => env.clone_blocker(ty).is_none(),
        LangTrait::Drop | LangTrait::AsStr | LangTrait::AsSlice | LangTrait::AsMutSlice => false,
    }
}

/// The associated type of a bound that is not what the bound says it has to be: its index,
/// what it is and what was asked for. The bound itself is taken to hold.
pub fn assoc_mismatch(
    env: &Env,
    assumed: &[Bound],
    viewer: Option<&str>,
    bound: &Bound,
) -> Option<(u32, Ty, Ty)> {
    bound.assoc_eq.iter().find_map(|(index, wanted)| {
        let proj = Ty::Proj(Box::new(Proj {
            self_ty: bound.ty.clone(),
            trait_ref: bound.trait_ref.clone(),
            assoc: *index,
        }));
        let found = normalize(env, assumed, viewer, &proj);
        let wanted = normalize(env, assumed, viewer, wanted);
        let open = found.has_error() || wanted.has_error() || found.has_infer() || wanted.has_infer();
        (found != wanted && !open).then_some((*index, found, wanted))
    })
}

/// A type with every associated type that can be looked up replaced by what it is: what
/// the impl for the type in question says, or what a bound in `assumed` says. One whose
/// type is a type parameter without such a bound stays as it is.
pub fn normalize(env: &Env, assumed: &[Bound], viewer: Option<&str>, ty: &Ty) -> Ty {
    fn go(env: &Env, assumed: &[Bound], viewer: Option<&str>, ty: &Ty, depth: u32) -> Ty {
        let ty = ty.map_parts(&mut |t| go(env, assumed, viewer, t, depth));
        let Ty::Proj(p) = &ty else { return ty };
        if depth > 32 {
            return ty;
        }
        // `dyn Iterator<Item = i32>` says what its associated types are
        if let Ty::Dyn(d) = &p.self_ty
            && d.trait_ref == p.trait_ref
            && let Some(said) = d.assoc.get(p.assoc as usize)
        {
            return said.clone();
        }
        let said = assumed
            .iter()
            .filter(|b| b.is(&p.self_ty, &p.trait_ref))
            .find_map(|b| b.assoc_eq.iter().find(|(i, _)| *i == p.assoc));
        if let Some((_, said)) = said {
            return go(env, assumed, viewer, said, depth + 1);
        }
        if let Some((imp, args)) = select_impl(env, viewer, &p.trait_ref, &p.self_ty)
            && let Some(given) = imp.assoc_types.get(p.assoc as usize)
        {
            return go(env, assumed, viewer, &given.subst(&args), depth + 1);
        }
        ty
    }
    if !ty.has_proj() {
        return ty.clone();
    }
    go(env, assumed, viewer, ty, 0)
}

pub fn implements(env: &Env, assumed: &[Bound], viewer: Option<&str>, ty: &Ty, tr: &TraitRef) -> bool {
    unmet(env, assumed, viewer, ty, tr).is_none()
}

/// What a call of a trait's method runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Method {
    /// This function, with these type arguments: the method of the type's impl, or the
    /// trait's own body when the impl leaves the method out.
    Found(DefId, Vec<Ty>),
    /// The type is a type parameter that is known to implement the trait: which method it
    /// is shows when the function around the call is used with a type.
    Later,
    /// No impl says what the method does: it is what the compiler derives for the type,
    /// as it does for `==`, ordering, hashing, printing and cloning.
    Derived(LangTrait),
    /// The type is a `dyn` type: the method is looked up in the table the value carries
    /// when the program runs.
    Dynamic,
    Missing,
}

/// Decide a call of the method a trait declares with signature `decl`. `targs` are the
/// type the method is called for, the trait's arguments and the method's own.
pub fn select_method(
    env: &Env,
    assumed: &[Bound],
    viewer: Option<&str>,
    decl: &FnSig,
    targs: &[Ty],
) -> Method {
    let (Some(trait_id), Some(self_ty)) = (decl.trait_decl, targs.first()) else {
        return Method::Missing;
    };
    let n = (decl.impl_arity as usize).min(targs.len());
    let tr = TraitRef { trait_id, args: targs[1..n].to_vec() };
    if let Ty::Dyn(d) = self_ty
        && dyn_traits(env, d).contains(&tr)
    {
        return Method::Dynamic;
    }
    if let Some((imp, impl_args)) = select_impl(env, viewer, &tr, self_ty) {
        return match imp.methods.get(&decl.name) {
            Some(method) => {
                let mut out = impl_args;
                out.extend(targs[n..].iter().cloned());
                Method::Found(*method, out)
            }
            None if decl.has_body => Method::Found(decl.id, targs.to_vec()),
            None => Method::Missing,
        };
    }
    if assumed.iter().any(|b| b.is(self_ty, &tr)) {
        return Method::Later;
    }
    match env.lang_trait(trait_id) {
        Some(lang) if lang.derived() => Method::Derived(lang),
        _ => Method::Missing,
    }
}

/// Two impls of one trait that some type would both apply to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    /// The impl the problem is reported at.
    pub at: ImplId,
    pub other: ImplId,
    pub trait_id: DefId,
}

/// Conservative unification for impl coherence: an associated-type projection may normalize
/// to any concrete type at instantiation time, so `(Ty::Proj, _)` is treated as overlapping.
fn unify_overlap(table: &mut InferTable, a: &Ty, b: &Ty) -> bool {
    let a = table.shallow(a);
    let b = table.shallow(b);
    match (&a, &b) {
        (Ty::Proj(_), _) | (_, Ty::Proj(_)) => true,
        (Ty::Adt(i, xs), Ty::Adt(j, ys)) => {
            i == j && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| unify_overlap(table, x, y))
        }
        (Ty::Ref(x, m), Ty::Ref(y, n)) => m == n && unify_overlap(table, x, y),
        (Ty::Ptr(x), Ty::Ptr(y)) => unify_overlap(table, x, y),
        (Ty::Slice(x, m), Ty::Slice(y, n)) => m == n && unify_overlap(table, x, y),
        (Ty::Array(x, n), Ty::Array(y, m)) => n == m && unify_overlap(table, x, y),
        (Ty::FnPtr(xs, xr), Ty::FnPtr(ys, yr)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| unify_overlap(table, x, y))
                && unify_overlap(table, xr, yr)
        }
        (Ty::Dyn(x), Ty::Dyn(y)) => {
            x.trait_ref.trait_id == y.trait_ref.trait_id
                && x.trait_ref.args.len() == y.trait_ref.args.len()
                && x.assoc.len() == y.assoc.len()
                && x.trait_ref.args.iter().zip(&y.trait_ref.args).all(|(x, y)| unify_overlap(table, x, y))
                && x.assoc.iter().zip(&y.assoc).all(|(x, y)| unify_overlap(table, x, y))
        }
        _ => table.unify(&a, &b),
    }
}

/// Whether there is a type both impls are for. What they ask of their type parameters is
/// not taken into account: no impl may count on another one's bounds not being met.
fn overlap(a: &ImplDef, b: &ImplDef) -> bool {
    let mut table = InferTable::default();
    let mut fresh = |imp: &ImplDef| -> Vec<Ty> {
        imp.generics.iter().map(|_| table.fresh(VarKind::General)).collect()
    };
    let (xs, ys) = (fresh(a), fresh(b));
    unify_overlap(&mut table, &a.self_ty.subst(&xs), &b.self_ty.subst(&ys))
        && a.trait_ref.args.len() == b.trait_ref.args.len()
        && a.trait_ref
            .args
            .iter()
            .zip(&b.trait_ref.args)
            .all(|(x, y)| unify_overlap(&mut table, &x.subst(&xs), &y.subst(&ys)))
}

/// Every impl that conflicts with an earlier one. Any package may implement any trait for
/// any type, so this can only be decided once the whole program is known. Impls of
/// dependencies come first: the conflict is reported in the code that can do something
/// about it.
pub fn overlapping_impls(env: &Env) -> Vec<Overlap> {
    let mut out = Vec::new();
    for mut group in env.impl_groups() {
        if group.len() < 2 {
            continue;
        }
        group.sort_by_key(|imp| (imp.owner.is_empty(), imp.package.clone(), imp.id));
        for (j, later) in group.iter().enumerate() {
            if let Some(earlier) = group[..j].iter().find(|earlier| overlap(earlier, later)) {
                out.push(Overlap { at: later.id, other: earlier.id, trait_id: later.trait_ref.trait_id });
            }
        }
    }
    out
}

/// The traits a `dyn` type is: the one it names and every supertrait of it, with their
/// arguments.
pub fn dyn_traits(env: &Env, d: &DynTy) -> Vec<TraitRef> {
    let this = Ty::Dyn(Box::new(d.clone()));
    let bound = Bound { ty: this, trait_ref: d.trait_ref.clone(), assoc_eq: Vec::new() };
    elaborate(env, &[bound]).into_iter().map(|b| b.trait_ref).collect()
}

/// Why a method cannot be called on a `dyn` value, or `None` when it can: the call goes
/// through a table with one entry per method, made for a type that is not known where the
/// call is written.
pub fn not_dispatchable(decl: &FnSig) -> Option<&'static str> {
    // `Self` anywhere but as the type an associated type is of
    fn names_self(ty: &Ty) -> bool {
        match ty {
            Ty::Param(0) => true,
            Ty::Proj(p) => p.trait_ref.args.iter().any(names_self),
            other => {
                let mut found = false;
                other.map_parts(&mut |t| {
                    found |= names_self(t);
                    Ty::Unit
                });
                found
            }
        }
    }
    match decl.self_kind {
        None => return Some("it takes no `self`"),
        Some(SelfKind::Value) => return Some("it takes `self` by value, and the value has no known size"),
        Some(SelfKind::Ref | SelfKind::RefMut) => {}
    }
    if decl.generics.len() > decl.impl_arity as usize {
        return Some("it has type parameters of its own");
    }
    if decl.params.iter().skip(1).map(|p| &p.1).chain([&decl.ret]).any(names_self) {
        return Some("it speaks of `Self`, the type that is not known");
    }
    None
}

/// The methods a `dyn` value of a trait has, in the order of the table it carries: those
/// of the supertraits first. Each comes with the trait it is declared in, as the `dyn`
/// type has it.
pub fn object_methods(env: &Env, d: &DynTy) -> Vec<(DefId, TraitRef)> {
    let mut traits = dyn_traits(env, d);
    // supertraits first: a table then starts like the table of each supertrait in a chain
    traits.reverse();
    let mut out = Vec::new();
    for tr in traits {
        let Some(def) = env.trait_def(tr.trait_id) else { continue };
        for method in &def.method_order {
            if env.fn_sig(*method).is_some_and(|sig| not_dispatchable(sig).is_none()) {
                out.push((*method, tr.clone()));
            }
        }
    }
    out
}

/// Why a trait cannot be used as a `dyn` type, or `None` when it can: every method an
/// impl has to give must be one that can be called through the table.
pub fn dyn_violation(env: &Env, d: &DynTy) -> Option<String> {
    for tr in dyn_traits(env, d) {
        let def = env.trait_def(tr.trait_id)?;
        if tr != d.trait_ref && !def.assoc_types.is_empty() {
            return Some(format!(
                "its supertrait `{}` has associated types, which a `dyn` type cannot say yet",
                def.name
            ));
        }
        for method in &def.method_order {
            let Some(sig) = env.fn_sig(*method) else { continue };
            if sig.has_body {
                continue; // not in the table when it cannot be: it is then not callable
            }
            if let Some(why) = not_dispatchable(sig) {
                return Some(format!("method `{}` of `{}` cannot be called on it: {why}", sig.name, def.name));
            }
        }
    }
    None
}
