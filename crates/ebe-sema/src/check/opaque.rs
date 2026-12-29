use super::*;

/// What the checker keeps of a function that returns `impl Trait`.
pub(super) struct Hiding {
    /// The type behind each `impl Trait` of the result, still to be inferred.
    pub(super) vars: Vec<Ty>,
    /// The first value returned, and where: what the others have to agree with.
    first: Option<(Span, Ty)>,
}

impl<'a> Checker<'a> {
    // --- `-> impl Trait` ---------------------------------------------------------------------

    /// In the body of a function that returns `impl Trait`, its own hidden types are to be
    /// inferred: the result it is checked against has a variable in place of each.
    pub(super) fn hide_result(&mut self) {
        let sig = self.sig;
        if sig.opaques.is_empty() {
            return;
        }
        let vars: Vec<Ty> = sig.opaques.iter().map(|_| self.fresh()).collect();
        self.ret_ty = own_as_vars(&sig.ret, sig.id, &vars);
        self.hiding = Some(Hiding { vars, first: None });
    }

    /// A value returned by the function or closure being checked. `at` is where to report it
    /// when that is not where the value is.
    pub(super) fn coerce_ret(&mut self, value: ExprId, at: Option<Span>) {
        let ret = self.ret_ty.clone();
        let before = self.diags.len();
        let in_closure = !self.closures.is_empty();
        let found = self.infer.resolve(&self.ty(value));
        // what a call of the function itself returns is what it returns
        if !in_closure && self.hiding.is_some() && found == self.sig.ret {
            return;
        }
        let first = self.hiding.as_ref().filter(|_| !in_closure).and_then(|h| h.first.clone());
        self.coerce(&ret, value);
        if self.diags.len() > before {
            let span = at.unwrap_or_else(|| self.diags[before].span);
            self.diags[before].span = span;
            if let Some((first_span, first_ty)) = first
                && self.diags[before].code == Some(Code::MismatchedTypes)
            {
                let written = self.env.display(&self.sig.ret, &self.sig.generics);
                let boxed = self.boxed_form().unwrap_or_default();
                let (one, two) = (self.show(&first_ty), self.show(&found));
                let diagnostic = &mut self.diags[before];
                diagnostic.message = format!(
                    "`{}` returns two different types, `{one}` and `{two}`: behind `{written}` is one type. \
                     To return either, return a `{boxed}`",
                    self.sig.name
                );
                diagnostic.notes.push((first_span, format!("`{one}` is returned here")));
            }
        } else if first.is_none() && !in_closure && found != Ty::Never {
            let span = at.unwrap_or_else(|| self.espan(value));
            if let Some(hiding) = &mut self.hiding {
                hiding.first = Some((span, found));
            }
        }
    }

    /// `Box<dyn Trait>` for the first `impl` of the result.
    fn boxed_form(&self) -> Option<String> {
        let bound = self.sig.opaques.first()?.bounds.first()?;
        let shown = self.env.display(&bound.ty, &self.sig.generics);
        let first = shown.strip_prefix("impl ")?.split(" + ").next()?;
        Some(format!("Box<dyn {first}>"))
    }

    /// Why two branches that both implement what the function returns cannot be returned.
    pub(super) fn either_needs_box(&mut self, a: &Ty, b: &Ty) -> Option<String> {
        if self.hiding.is_none() || !self.closures.is_empty() {
            return None;
        }
        let bound = self.sig.opaques.first()?.bounds.first()?.clone();
        let viewer = self.env.owner_of(self.file);
        let (a, b) = (self.infer.resolve(a), self.infer.resolve(b));
        let both = [a, b].iter().all(|t| {
            traits::implements(self.env, &self.assumed, Some(viewer), t, &bound.trait_ref)
        });
        both.then(|| {
            format!(
                "; `{}` returns one type behind `impl`: to return either, return a `{}`",
                self.sig.name,
                self.boxed_form().unwrap_or_default()
            )
        })
    }

    /// What to add to an error about a value whose type a function hides.
    pub(super) fn hides_hint(&self, a: &Ty, b: &Ty) -> String {
        let hidden_in = |ty: &Ty| {
            let mut found = None;
            self.infer.resolve(ty).walk(&mut |t| {
                if let Ty::Opaque(o) = t {
                    found.get_or_insert((o.def, o.index));
                }
            });
            found
        };
        let (a, b) = (hidden_in(a), hidden_in(b));
        let Some((def, _)) = a.or(b) else { return String::new() };
        let Some(sig) = self.env.fn_sig(def) else { return String::new() };
        // two that read alike are still two types
        if let (Some(a), Some(b)) = (a, b)
            && a != b
            && let (Some(first), Some(second)) = (self.env.fn_sig(a.0), self.env.fn_sig(b.0))
        {
            return match a.0 == b.0 {
                true => format!(
                    "; each `impl` in the result of `{}` hides a type of its own",
                    first.name
                ),
                false => format!(
                    "; `{}` and `{}` each hide a type behind `impl`, and the two are different types",
                    first.name, second.name
                ),
            };
        }
        format!(
            "; `{}` hides the type it returns behind `impl`, so only what the trait declares can be used",
            sig.name
        )
    }

    /// Once the body is checked: what it has to say about the types it hides, as far as
    /// the traits they are behind ask.
    pub(super) fn require_hidden(&mut self, at: Span) {
        let Some(hiding) = &self.hiding else { return };
        let (vars, first) = (hiding.vars.clone(), hiding.first.as_ref().map(|f| f.0));
        let sig = self.sig;
        let span = first.unwrap_or(at);
        for opaque in &sig.opaques {
            for bound in &opaque.bounds {
                let subst = |t: &Ty| own_as_vars(t, sig.id, &vars);
                let bound = Bound {
                    ty: subst(&bound.ty),
                    trait_ref: TraitRef {
                        trait_id: bound.trait_ref.trait_id,
                        args: bound.trait_ref.args.iter().map(subst).collect(),
                    },
                    assoc_eq: bound.assoc_eq.iter().map(|(i, t)| (*i, subst(t))).collect(),
                };
                // `Item = i64` says what the numbers in the body are
                for (index, wanted) in &bound.assoc_eq {
                    let proj = Proj {
                        self_ty: bound.ty.clone(),
                        trait_ref: bound.trait_ref.clone(),
                        assoc: *index,
                    };
                    let found = self.norm(&Ty::Proj(Box::new(proj)));
                    if !matches!(found, Ty::Proj(_)) {
                        let wanted = self.norm(wanted);
                        self.infer.unify(&found, &wanted);
                    }
                }
                let origin = BoundOrigin::Text(format!(
                    ", which `{}` promises with `{}`",
                    sig.name,
                    self.env.display(&sig.ret, &sig.generics)
                ));
                self.add_goal(&bound);
                self.obligations.push(Obligation::Bound { bound, span, origin });
            }
        }
        self.solve_goals();
    }

    /// The types found behind the `impl Trait`s of the result, for the function's
    /// signature: `None` for one the body does not settle. What is wrong with them is
    /// reported.
    pub(super) fn hidden_types(&mut self, at: Span) -> Vec<Option<Ty>> {
        let Some(hiding) = self.hiding.take() else { return Vec::new() };
        let found: Vec<Option<Ty>> = hiding
            .vars
            .iter()
            .map(|var| Some(self.infer.resolve(var)).filter(|t| !t.has_infer() && !t.has_error()))
            .collect();
        for (opaque, found) in self.sig.opaques.iter().zip(&found) {
            let written = opaque
                .bounds
                .first()
                .map_or_else(String::new, |b| self.env.display(&b.ty, &self.sig.generics));
            if let Hidden::Cycle(message) = &opaque.hidden {
                self.diags.push(Diagnostic::error(at, message.clone()));
                break;
            }
            if found.is_none() && !self.diags.iter().any(|d| d.severity == Severity::Error) {
                self.diags.push(Diagnostic::error(
                    at,
                    format!(
                        "cannot infer the type that `{}` returns behind `{written}`: nothing in its body \
                         returns a value of a type it could be",
                        self.sig.name
                    ),
                ));
            }
        }
        found
    }
}

/// Code is lowered for the types behind `impl Trait`, so that hiding one costs nothing. Tools
/// keep the types as the checker sees them.
pub(super) fn reveal_hidden(env: &Env, viewer: &str, body: &mut Body) {
    let mut left = false;
    body.map_types(&mut |ty| {
        if !ty.has_opaque() {
            return;
        }
        let revealed = env.reveal(ty).into_owned();
        left |= revealed.has_opaque();
        *ty = traits::normalize(env, &[], Some(viewer), &revealed);
    });
    // the function that hides one of them has an error, which is reported there
    body.has_errors |= left;
}

/// `ty` with the function's own `impl Trait`s replaced by the variables for them.
fn own_as_vars(ty: &Ty, def: DefId, vars: &[Ty]) -> Ty {
    match ty {
        Ty::Opaque(o) if o.def == def => vars.get(o.index as usize).cloned().unwrap_or(Ty::Error),
        other => other.map_parts(&mut |t| own_as_vars(t, def, vars)),
    }
}
