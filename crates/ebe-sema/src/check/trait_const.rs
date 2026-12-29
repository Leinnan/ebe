//! The constants of traits where a body names them: `Square::SIDES`, `T::SIDES`,
//! `Shape::SIDES::<T>`.

use super::*;

/// A constant of a trait that a path names.
pub(super) struct TraitConstUse {
    /// The constant of the impl, or the trait's when the impl is not known or has none.
    id: DefId,
    /// The type arguments of the constant.
    head: Vec<Ty>,
    /// What the name refers to for an editor: the impl's where it writes one.
    shown: DefId,
}

impl Checker<'_> {
    /// Whether a name is spelt as constants are, which decides what an error calls it.
    pub(super) fn constant_like(name: &str) -> bool {
        name.chars().any(|c| c.is_uppercase()) && !name.chars().any(char::is_lowercase)
    }

    /// The constants the bounds of `ty` give it, for "did you mean".
    pub(super) fn bound_const_names(&self, ty: &Ty) -> Vec<&str> {
        let bounds = self.assumed.iter().filter(|b| b.ty == *ty);
        let traits = bounds.filter_map(|b| self.env.trait_def(b.trait_ref.trait_id));
        traits.flat_map(|t| t.consts.iter().map(|c| c.name.as_str())).collect()
    }

    /// The traits in scope that declare a constant called `name`.
    pub(super) fn const_traits(&self, name: &str) -> Vec<DefId> {
        self.env.const_traits(self.file, name)
    }

    /// What to add to "no field" when the name is that of a constant, which is read
    /// through a type and not through a value.
    pub(super) fn constant_not_field(&mut self, ty: &Ty, name: &str) -> Option<String> {
        if let Ty::Dyn(d) = ty {
            let traits = traits::dyn_traits(self.env, d);
            let declares = |tr: &crate::ty::TraitRef| {
                self.env
                    .trait_def(tr.trait_id)
                    .is_some_and(|t| t.consts.iter().any(|c| c.name == name))
            };
            return traits.iter().any(declares).then(|| {
                format!(
                    "; a `{}` value has no constants, since the type behind it is not known while \
                     compiling; add a method that returns the value",
                    self.show(ty)
                )
            });
        }
        let inherent = matches!(ty, Ty::Adt(adt, _)
            if self.env.method(*adt, name).is_some_and(|m| self.env.const_sig(m).is_some()));
        if !inherent && self.const_traits(name).is_empty() {
            return None;
        }
        let shown = match ty {
            Ty::Adt(adt, _) => self.env.adt(*adt)?.name.clone(),
            other => self.show(other),
        };
        Some(format!("; `{name}` is a constant, so write `{shown}::{name}`"))
    }

    pub(super) fn use_trait_const(&mut self, found: TraitConstUse, span: Span) -> PathRes {
        self.add_ref(span, Symbol::Def(found.shown));
        PathRes::Const(found.id, found.head)
    }

    /// The constant `name` that the bounds of `ty`, a type parameter, give it: of `only`
    /// when a path names the trait. `None` when no bound has one.
    pub(super) fn bound_const(
        &mut self,
        ty: &Ty,
        name: &str,
        only: Option<DefId>,
        span: Span,
    ) -> Option<Option<TraitConstUse>> {
        let env = self.env;
        let mut found: Vec<TraitConstUse> = Vec::new();
        for bound in self.assumed.iter().filter(|b| b.ty == *ty) {
            let trait_id = bound.trait_ref.trait_id;
            if only.is_some_and(|only| only != trait_id) {
                continue;
            }
            let Some(tr) = env.trait_def(trait_id) else { continue };
            let Some(c) = tr.consts.iter().find(|c| c.name == name) else { continue };
            let mut head = vec![ty.clone()];
            head.extend(bound.trait_ref.args.iter().cloned());
            if !found.iter().any(|f| f.id == c.id && f.head == head) {
                found.push(TraitConstUse { id: c.id, head, shown: c.id });
            }
        }
        if found.is_empty() {
            return None;
        }
        // the body of a trait's own method is only used for types that implement the trait
        let unsized_param = matches!(ty, Ty::Param(i)
            if self.sig.maybe_unsized.contains(i) && !(*i == 0 && self.sig.trait_decl.is_some()));
        if unsized_param {
            let shown = self.show(ty);
            self.error(
                span,
                format!(
                    "`{shown}` may be a `dyn` type, which has no constant `{name}`; remove `?Sized` \
                     from `{shown}`"
                ),
            );
            return Some(None);
        }
        if found.len() > 1 {
            let traits: Vec<DefId> =
                found.iter().filter_map(|f| env.const_sig(f.id)?.of_trait).collect();
            let shown = self.show(ty);
            self.ambiguous_const(&traits, name, &shown, span);
        }
        Some(found.into_iter().next())
    }

    fn ambiguous_const(&mut self, traits: &[DefId], name: &str, ty: &str, span: Span) {
        let trait_name =
            |i: usize| traits.get(i).and_then(|t| self.env.trait_def(*t)).map_or("?", |t| &t.name);
        let (a, b) = (trait_name(0), trait_name(1));
        let message = if a == b {
            format!("`{ty}` implements `{a}` more than once, so `{name}` could be either constant")
        } else {
            format!(
                "`{name}` is a constant of both `{a}` and `{b}` here; say which one, as in `{a}::{name}::<{ty}>`"
            )
        };
        self.error(span, message);
    }

    /// The constant `name` that a trait gives values of the known type `ty`: of `only` when
    /// a path names the trait. `None` when no impl for the type has one.
    pub(super) fn type_const(
        &mut self,
        ty: &Ty,
        name: &str,
        only: Option<DefId>,
        span: Span,
    ) -> Option<TraitConstUse> {
        let env = self.env;
        let head = crate::scope::head_key(ty)?;
        let viewer = env.owner_of(self.file);
        let traits = match only {
            Some(only) => vec![only],
            None => self.const_traits(name),
        };
        let mut found: Vec<(DefId, &crate::scope::ImplDef)> = Vec::new();
        for trait_id in traits {
            for imp in env.impls_for(trait_id, &head, viewer) {
                if imp.negative {
                    continue;
                }
                // only a try: whatever it binds is undone
                let snapshot = self.infer.snapshot();
                let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
                if self.infer.unify(&imp.self_ty.subst(&vars), ty) {
                    found.push((trait_id, imp));
                }
                self.infer.restore(snapshot);
            }
        }
        let &(trait_id, imp) = found.first()?;
        if found.len() > 1 {
            let traits: Vec<DefId> = found.iter().map(|f| f.0).collect();
            let shown = self.show(ty);
            self.ambiguous_const(&traits, name, &shown, span);
        }
        let declared = env.trait_def(trait_id)?.consts.iter().find(|c| c.name == name)?;
        let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
        self.infer.unify(&imp.self_ty.subst(&vars), ty);
        let mut targs = vec![ty.clone()];
        targs.extend(imp.trait_ref.args.iter().map(|a| a.subst(&vars)));
        // an impl is for the type; what it asks of its own type parameters has to hold too
        let tr = crate::ty::TraitRef { trait_id, args: targs[1..].to_vec() };
        let ty = self.infer.resolve(ty);
        if !ty.has_infer()
            && let Some(failed) = traits::unmet(env, &self.assumed, Some(viewer), &ty, &tr)
        {
            let message = format!(
                "`{}` does not implement `{}`: `{}` does not implement `{}`",
                self.show(&ty),
                env.display_trait(&tr, &self.sig.generics),
                self.show(&failed.ty),
                env.display_trait(&failed.trait_ref, &self.sig.generics),
            );
            self.error(span, message);
        }
        match imp.consts.get(name) {
            // taken from the default: the name means the trait's
            Some(id) if env.scope_of(id.file).is_some_and(|s| !s.def_info.contains_key(id)) => {
                Some(TraitConstUse { id: *id, head: vars, shown: declared.id })
            }
            Some(id) => Some(TraitConstUse { id: *id, head: vars, shown: *id }),
            // the default, for each use; or nothing, which is reported at the impl
            None => Some(TraitConstUse { id: declared.id, head: targs, shown: declared.id }),
        }
    }

    /// `Shape::SIDES::<Square>`: the constant of a named trait, for the type given.
    pub(super) fn named_trait_const(&mut self, tr: DefId, member: &Seg) -> PathRes {
        let Some(def) = self.env.trait_def(tr) else { return PathRes::Err };
        let (trait_name, name) = (def.name.clone(), member.name.clone());
        let tys: Vec<ast::Type> = member.args.iter().flat_map(|a| a.types()).collect();
        let [ty] = tys.as_slice() else {
            let inside = if self.sig.trait_decl == Some(tr) {
                format!("`Self::{name}`, or `{trait_name}::{name}::<Type>`")
            } else {
                format!("`{trait_name}::{name}::<Type>`, or `Type::{name}`")
            };
            self.error(member.span, format!("say which type's `{name}` this is: write {inside}"));
            return PathRes::Err;
        };
        let ty = self.ast_ty(Some(ty.clone()));
        let ty = self.shallow(&ty);
        if ty == Ty::Error {
            return PathRes::Err;
        }
        let found = match &ty {
            Ty::Param(_) => match self.bound_const(&ty, &name, Some(tr), member.span) {
                Some(Some(found)) => Some(found),
                Some(None) => return PathRes::Err,
                None => None,
            },
            _ => self.type_const(&ty, &name, Some(tr), member.span),
        };
        match found {
            Some(found) => self.use_trait_const(found, member.span),
            None => {
                let shown = self.show(&ty);
                self.error(member.span, format!("`{shown}` does not implement `{trait_name}`"));
                PathRes::Err
            }
        }
    }
}
