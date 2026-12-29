//! Bounds that take part in inference.
//!
//! `impl<I: Iterator<Item = T>, T> Iterator for Window<I, T>` says what `T` is once `I` is
//! known, and what `I` yields once `T` is. A bound on a type that is still open in its parts
//! is kept here as a goal. The one impl that is for the type brings the bounds it asks for
//! as further goals, and each `Name = Type` in a goal is unified with what the associated
//! type turns out to be. No impl is chosen that would not be chosen without this, and a
//! literal that is still open is not given its default.

use std::collections::HashSet;

use super::*;

/// A bound that asks about ever deeper types has no end. Goals are followed as deep as
/// [traits::unmet] follows impls, which reports it, and only so many are kept.
const MAX_GOALS: usize = 1024;

/// Why a bound on a type with unknown parts fails.
enum Unmet {
    /// These variables have to be known to say.
    Unknown(Vec<u32>),
    /// Whatever they are: the type and the trait asked about, and the bound that fails.
    Always(Ty, TraitRef, Bound),
}

pub(super) struct Goal {
    bound: Bound,
    depth: u32,
    /// Whether the bounds of the impl for the type are goals by now.
    expanded: bool,
    /// Nothing about it is open any more.
    done: bool,
}

impl<'a> Checker<'a> {
    fn is_open_bound(&self, bound: &Bound) -> bool {
        self.infer.is_open(&bound.ty)
            || bound.trait_ref.args.iter().any(|t| self.infer.is_open(t))
            || bound.assoc_eq.iter().any(|(_, t)| self.infer.is_open(t))
    }

    /// What using `sig` with these type arguments asks: its bounds, and, for a method as
    /// its trait declares it, that the type it is called for implements the trait.
    pub(super) fn add_call_goals(&mut self, sig: &FnSig, targs: &[Ty]) {
        for bound in &sig.bounds {
            self.add_goal(&bound.subst(targs));
        }
        let n = (sig.impl_arity as usize).min(targs.len());
        if let Some(trait_id) = sig.trait_decl
            && n > 0
        {
            let trait_ref = TraitRef { trait_id, args: targs[1..n].to_vec() };
            self.add_goal(&Bound { ty: targs[0].clone(), trait_ref, assoc_eq: Vec::new() });
        }
    }

    pub(super) fn add_goal(&mut self, bound: &Bound) {
        self.push_goal(bound.clone(), 0);
    }

    fn push_goal(&mut self, bound: Bound, depth: u32) {
        // nearly every bound is about types that are known, and says nothing new
        let full = depth > traits::MAX_IMPL_DEPTH || self.goals.len() >= MAX_GOALS;
        if full || !self.is_open_bound(&bound) || self.goals.iter().any(|g| g.bound == bound) {
            return;
        }
        self.goals.push(Goal { bound, depth, expanded: false, done: false });
    }

    /// Unify what the goals say, until they have nothing more to say for now.
    pub(super) fn solve_goals(&mut self) {
        loop {
            let before = self.infer.bindings();
            // goals added on the way are taken in the same round
            let mut at = 0;
            while at < self.goals.len() {
                self.solve_goal(at);
                at += 1;
            }
            if self.infer.bindings() == before {
                break;
            }
        }
    }

    fn solve_goal(&mut self, at: usize) {
        if self.goals[at].done {
            return;
        }
        if !self.is_open_bound(&self.goals[at].bound) {
            self.goals[at].done = true;
            return;
        }
        let env = self.env;
        let viewer = env.owner_of(self.file);
        let Goal { ref bound, depth, expanded, .. } = self.goals[at];
        let bound = bound.clone();
        let lookup = |this: &Self, ty: &Ty| {
            traits::normalize(env, &this.assumed, Some(viewer), &this.infer.resolve(ty))
        };
        let ty = lookup(self, &bound.ty);
        if matches!(ty, Ty::Infer(_) | Ty::Error) {
            return;
        }
        let trait_ref = TraitRef {
            trait_id: bound.trait_ref.trait_id,
            args: bound.trait_ref.args.iter().map(|a| lookup(self, a)).collect(),
        };
        if !expanded && let Some(def) = env.trait_def(trait_ref.trait_id) {
            // an impl is chosen by what is known of the type, so the choice stays
            if let Some((imp, args)) = traits::select_impl(env, Some(viewer), &trait_ref, &ty) {
                self.goals[at].expanded = true;
                for asked in &imp.bounds {
                    self.push_goal(asked.subst(&args), depth + 1);
                }
                let mut head = vec![ty.clone()];
                head.extend(trait_ref.args.iter().cloned());
                for sup in &def.supertraits {
                    let trait_ref = sup.subst(&head);
                    self.push_goal(
                        Bound { ty: ty.clone(), trait_ref, assoc_eq: Vec::new() },
                        depth + 1,
                    );
                }
            }
        }
        for (index, wanted) in &bound.assoc_eq {
            let proj = Proj { self_ty: ty.clone(), trait_ref: trait_ref.clone(), assoc: *index };
            let found =
                traits::normalize(env, &self.assumed, Some(viewer), &Ty::Proj(Box::new(proj)));
            // an associated type of a type that is not known yet says nothing
            let mut unknown = false;
            found.walk(&mut |t| {
                unknown = unknown || matches!(t, Ty::Proj(p) if self.infer.is_open(&p.self_ty))
            });
            if unknown || found.has_error() {
                continue;
            }
            let wanted = lookup(self, wanted);
            let snapshot = self.infer.snapshot();
            // what does not fit is reported with the bound
            match self.infer.unify(&found, &wanted) {
                true => self.infer.commit(snapshot),
                false => self.infer.restore(snapshot),
            }
        }
    }

    // --- what stayed unknown -----------------------------------------------------------------

    /// A type that nothing said becomes `()`, and much that compiles relies on that: what
    /// `None.is_none()` holds does not matter. Where `()` lacks what a bound asks, the type
    /// has to be said, and that is the error, once for each type, rather than what `()`
    /// lacks. Returns the variables reported, and the calls of trait methods that need
    /// nothing more said of them.
    pub(super) fn report_unknown(&mut self) -> (HashSet<u32>, HashSet<ExprId>) {
        let env = self.env;
        // what is behind an `impl Trait` that nothing settles is reported with the function
        let mut hidden = Vec::new();
        for var in self.hiding.iter().flat_map(|h| &h.vars) {
            self.open_vars(var, &mut hidden);
        }
        let mut reported: HashSet<u32> = hidden.into_iter().collect();
        let mut handled = HashSet::new();
        // after another error, what is unknown is likely to follow from it
        let failed_before = self.diags.iter().any(|d| d.severity == Severity::Error);
        let mut found: Vec<(Ty, TraitRef, Span, BoundOrigin)> = Vec::new();
        for ob in &self.obligations {
            if let Obligation::Bound { bound, span, origin } = ob
                && !failed_before
            {
                found.push((bound.ty.clone(), bound.trait_ref.clone(), *span, origin.clone()));
            }
        }
        let bounds = found.len();
        let mut calls = Vec::new();
        for &call in &self.trait_calls {
            let e = &self.exprs[call as usize];
            let (ExprKind::Call { callee: Callee::Fn(id, targs), .. } | ExprKind::FnRef(id, targs)) =
                &e.kind
            else {
                continue;
            };
            let Some(sig) = env.fn_sig(*id) else { continue };
            let (Some(trait_id), Some(self_ty)) = (sig.trait_decl, targs.first()) else { continue };
            // a call for a type of which nothing at all is known has its own message
            if matches!(self.infer.shallow(self_ty), Ty::Infer(_)) {
                continue;
            }
            let args: Vec<Ty> = targs[1..(sig.impl_arity as usize).min(targs.len())].to_vec();
            // so has a call for a known type where only the trait's arguments are open:
            // which of its impls is meant
            if !self.infer.is_open(self_ty) {
                for arg in &args {
                    let mut vars = Vec::new();
                    self.open_vars(arg, &mut vars);
                    reported.extend(vars);
                }
                continue;
            }
            found.push((self_ty.clone(), TraitRef { trait_id, args }, e.span, BoundOrigin::Empty));
            calls.push(call);
        }
        for (at, (ty, tr, span, origin)) in found.into_iter().enumerate() {
            if !self.infer.is_open(&ty) && !tr.args.iter().any(|t| self.infer.is_open(t)) {
                continue;
            }
            let call = at.checked_sub(bounds).map(|i| calls[i]);
            let Some(unmet) = self.unmet_of_unknown(&ty, &tr) else { continue };
            match unmet {
                Unmet::Unknown(vars) => {
                    if !vars.iter().any(|v| reported.contains(v)) {
                        let (span, message) = self.cannot_infer(vars[0], span);
                        self.error(span, message);
                    }
                    reported.extend(vars);
                }
                // no type in the place of the unknown one would do
                Unmet::Always(ty, tr, failed) => {
                    // a type with no impl at all has the message of the call
                    let viewer = env.owner_of(self.file);
                    if call.is_some() && traits::select_impl(env, Some(viewer), &tr, &ty).is_none()
                    {
                        continue;
                    }
                    let message = self.not_implemented(&ty, &tr, &failed, &origin.format(env));
                    self.error(span, message);
                }
            }
            handled.extend(call);
        }
        (reported, handled)
    }

    /// What `ty: tr` lacks, when `()` in the place of each part nothing said lacks it.
    fn unmet_of_unknown(&mut self, ty: &Ty, tr: &TraitRef) -> Option<Unmet> {
        let env = self.env;
        let viewer = env.owner_of(self.file);
        let with = |this: &Self, f: &dyn Fn(&Ty) -> Ty| {
            let lookup = |t: &Ty| traits::normalize(env, &this.assumed, Some(viewer), &f(t));
            (
                lookup(ty),
                TraitRef { trait_id: tr.trait_id, args: tr.args.iter().map(lookup).collect() },
            )
        };
        let (unit, unit_tr) = with(self, &|t| self.infer.resolve_or_unit(t));
        traits::unmet(env, &self.assumed, Some(viewer), &unit, &unit_tr)?;
        let (open, open_tr) = with(self, &|t| self.infer.resolve(t));
        let mut vars = Vec::new();
        match traits::unmet(env, &self.assumed, Some(viewer), &open, &open_tr) {
            Some(failed) => {
                self.open_vars(&failed.ty, &mut vars);
                failed.trait_ref.args.iter().for_each(|t| self.open_vars(t, &mut vars));
                if vars.is_empty() || !self.may_have_impl(&failed.ty, &failed.trait_ref) {
                    return Some(Unmet::Always(open, open_tr, failed));
                }
            }
            // it holds for some type, and `()` is not one
            None => {
                self.open_vars(&open, &mut vars);
                open_tr.args.iter().for_each(|t| self.open_vars(t, &mut vars));
            }
        }
        (!vars.is_empty()).then_some(Unmet::Unknown(vars))
    }

    /// Whether some type in the place of the open parts has an impl.
    fn may_have_impl(&mut self, ty: &Ty, tr: &TraitRef) -> bool {
        let env = self.env;
        let Some(head) = crate::scope::head_key(ty) else { return true };
        let impls = env.impls_for(tr.trait_id, &head, env.owner_of(self.file));
        impls.into_iter().any(|imp| {
            let snapshot = self.infer.snapshot();
            let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
            let fits = self.infer.unify(&imp.self_ty.subst(&vars), ty)
                && imp
                    .trait_ref
                    .args
                    .iter()
                    .zip(&tr.args)
                    .all(|(a, t)| self.infer.unify(&a.subst(&vars), t));
            self.infer.restore(snapshot);
            fits
        })
    }

    /// The variables in `ty` that are not bound.
    pub(super) fn open_vars(&self, ty: &Ty, out: &mut Vec<u32>) {
        self.infer.resolve(ty).walk(&mut |t| {
            if let Ty::Infer(v) = t {
                out.push(*v);
            }
        });
    }

    /// Where to say that the type of `var` is not known, and what to say: the field, the
    /// argument or the variable whose type would settle it, when there is one. `at` is
    /// where it was needed.
    fn cannot_infer(&self, var: u32, at: Span) -> (Span, String) {
        let env = self.env;
        let is_it = |t: &Ty| self.infer.shallow(t) == Ty::Infer(var);
        let written = |span: Span| span.1 > span.0;
        let mentions = |ty: &Ty, param: usize| {
            let mut found = false;
            ty.walk(&mut |t| found |= matches!(t, Ty::Param(p) if *p as usize == param));
            found
        };
        // a field of a literal
        for e in &self.exprs {
            let (adt, targs, variant, fields): (_, _, _, Vec<Option<ExprId>>) = match &e.kind {
                ExprKind::Adt { adt, targs, variant, fields } => {
                    (adt, targs, *variant, fields.iter().copied().map(Some).collect())
                }
                ExprKind::AdtUpdate { adt, targs, fields, .. } => {
                    (adt, targs, None, fields.clone())
                }
                _ => continue,
            };
            let Some(def) = env.adt(*adt) else { continue };
            let Some(param) = targs.iter().position(is_it) else { continue };
            for (decl, value) in def.fields(variant).iter().zip(fields) {
                // `Some(..)` has no name to give
                if let Some(value) = value
                    && mentions(&decl.ty, param)
                    && !decl.name.starts_with(|c: char| c.is_ascii_digit())
                    && written(self.exprs[value as usize].span)
                {
                    let args = (0..targs.len())
                        .map(|i| if i == param { Ty::Param(i as u32) } else { Ty::Infer(0) })
                        .collect();
                    let shown = env.display(&Ty::Adt(*adt, args), &def.generics);
                    let name = def.generics.get(param).map_or("_", String::as_str);
                    let message =
                        format!("cannot infer `{name}` of `{shown}`; give `{}` a type", decl.name);
                    return (self.exprs[value as usize].span, message);
                }
            }
        }
        // an argument of a call, or else the call itself
        let mut call = None;
        for e in &self.exprs {
            let (id, targs, args): (_, _, &[ExprId]) = match &e.kind {
                ExprKind::Call { callee: Callee::Fn(id, targs), args } => (id, targs, args),
                ExprKind::FnRef(id, targs) => (id, targs, &[]),
                _ => continue,
            };
            let Some(sig) = env.fn_sig(*id) else { continue };
            let Some(param) = targs.iter().position(is_it) else { continue };
            let Some(name) = sig.generics.get(param) else { continue };
            let asked = sig.params.iter().zip(args).find(|((name, ty), arg)| {
                name != "self"
                    && name != "_"
                    && mentions(ty, param)
                    && written(self.exprs[**arg as usize].span)
            });
            if let Some(((wanted, _), arg)) = asked {
                // a variable passed on is what needs the type, not the parameter
                let wanted = match self.exprs[*arg as usize].kind {
                    ExprKind::Local(l) if !self.locals[l as usize].name.starts_with('_') => {
                        &self.locals[l as usize].name
                    }
                    _ => wanted,
                };
                let message =
                    format!("cannot infer `{name}` of `{}`; give `{wanted}` a type", sig.name);
                return (self.exprs[*arg as usize].span, message);
            }
            // only a function's own type parameters can be written at the call
            if call.is_none() && param >= sig.impl_arity as usize {
                let message = format!(
                    "cannot infer `{name}` of `{}`; write it, as in `{}::<..>()`",
                    sig.name, sig.name
                );
                call = Some((e.span, message));
            }
        }
        // a variable
        let local = self.locals.iter().find(|local| {
            let mut vars = Vec::new();
            self.open_vars(&local.ty, &mut vars);
            written(local.span) && !local.name.starts_with('_') && vars.contains(&var)
        });
        if let Some(local) = local {
            let message =
                format!("cannot infer the type of `{}`; add a type annotation", local.name);
            return (local.span, message);
        }
        call.unwrap_or_else(|| (at, "cannot infer a type here; add a type annotation".to_string()))
    }
}
