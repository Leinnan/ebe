use super::*;

impl<'a> Checker<'a> {
    // --- calls ------------------------------------------------------------------------------

    pub(super) fn call_fn(
        &mut self,
        id: DefId,
        head: Vec<Ty>,
        own: Option<ast::GenericArgs>,
        recv: Option<ExprId>,
        args: Vec<ast::Expr>,
        span: Span,
    ) -> ExprId {
        let env = self.env;
        let Some(sig) = env.fn_sig(id) else {
            for a in &args {
                self.expr(a);
            }
            return self.err(span);
        };
        if sig.unchecked || sig.is_extern {
            let what = format!("calling unchecked function `{}`", sig.name);
            self.require_unchecked(span, &what);
        }
        if self.in_const > 0 && !sig.is_const && sig.builtin.is_none() {
            self.error(
                span,
                format!("cannot call non-const function `{}` in a constant context", sig.name),
            );
        }
        self.reject_destructor(id, span);
        if sig.trait_decl.is_some_and(|t| env.lang_trait(t) == Some(LangTrait::Drop)) {
            self.error(
                span,
                "a destructor cannot be called explicitly; it runs when the value goes out of scope",
            );
        }
        let targs = self.instantiate(sig, &head, &own, span);
        // The type of each parameter is worked out when its argument is reached: it may be
        // an associated type of what an earlier argument settled.
        let mut arg_ids = Vec::with_capacity(sig.params.len());
        let mut next = 0;
        if let Some(r) = recv {
            if let Some(p) = sig.params.first() {
                let p = self.sig_ty(sig, &p.1, &targs);
                self.coerce(&p, r);
            }
            arg_ids.push(r);
            next = 1;
        }
        // the bounds say what some of the type arguments are before the arguments do: a
        // closure among them then knows the types of its parameters
        self.add_call_goals(sig, &targs);
        self.solve_goals();
        let expected = sig.params.len().saturating_sub(next);
        let arity_ok = if sig.variadic { args.len() >= expected } else { args.len() == expected };
        if !arity_ok {
            self.error(
                span,
                format!(
                    "`{}` takes {}{expected} argument{} but {} {} supplied",
                    sig.name,
                    if sig.variadic { "at least " } else { "" },
                    if expected == 1 { "" } else { "s" },
                    args.len(),
                    if args.len() == 1 { "was" } else { "were" }
                ),
            );
        }
        for (i, a) in args.iter().enumerate() {
            let p = sig.params.get(next + i).map(|p| self.sig_ty(sig, &p.1, &targs));
            let id = self.expr_expecting(a, p.as_ref());
            if let Some(p) = &p {
                let asked = sig
                    .params
                    .get(next + i)
                    .and_then(|(name, _)| self.asks_more(p, &sig.name, name));
                let outer = std::mem::replace(&mut self.argument_of, asked);
                self.coerce(p, id);
                if let Some(asked) = std::mem::replace(&mut self.argument_of, outer) {
                    self.note_asked(id, asked);
                }
            } else if sig.variadic {
                let ty = self.ty(id);
                self.obligations.push(Obligation::Variadic(ty, self.espan(id)));
            }
            arg_ids.push(id);
            if sig.trait_decl.is_some() {
                self.settle_trait_call(sig, &targs);
            }
            self.solve_goals();
        }
        if !arity_ok {
            return self.alloc(ExprKind::Error, sig.ret.subst(&targs), span);
        }
        if sig.trait_decl.is_some() {
            self.settle_trait_call(sig, &targs);
        }
        if !sig.bounds.is_empty() {
            self.settle_bounds(sig, &targs);
        }
        if sig.has_proj {
            self.settle_assoc(sig, &targs);
        }
        self.require_bounds(sig, &targs, span);
        self.solve_goals();
        let ret = self.sig_ty(sig, &sig.ret, &targs);
        let call =
            self.alloc(ExprKind::Call { callee: Callee::Fn(id, targs), args: arg_ids }, ret, span);
        if sig.trait_decl.is_some() {
            self.trait_calls.push(call);
        }
        call
    }

    /// A call of a method of a trait that takes type arguments, such as `Add<Rhs>`: once
    /// the type it is called for is known, the arguments so far may leave only one impl,
    /// or one bound, that it can be. That one then says what the rest is.
    pub(super) fn settle_trait_call(&mut self, sig: &FnSig, targs: &[Ty]) {
        let Some(trait_id) = sig.trait_decl else { return };
        let n = (sig.impl_arity as usize).min(targs.len());
        if n > 1 {
            self.settle_bound(&targs[0], &TraitRef { trait_id, args: targs[1..n].to_vec() });
        }
    }

    /// The same for the bounds of a function that is called: in
    /// `fn scaled<T: Mul<S>, S>(value: T, by: S)`, a `T` with one impl of `Mul` settles `S`,
    /// and in `v.drain(1..3)` the one impl of `IndexRange` for a `Range` makes the numbers
    /// `usize`.
    pub(super) fn settle_bounds(&mut self, sig: &FnSig, targs: &[Ty]) {
        for bound in &sig.bounds {
            let bound = bound.subst(targs);
            self.settle_bound(&bound.ty, &bound.trait_ref);
        }
    }

    /// `ty: Trait<args>` with arguments, or parts of the type, that are still open: when
    /// exactly one impl for the type, or one bound in scope, fits what is known, the open
    /// parts are those of that one. `collect::<Vec<_>>()` learns its `_` from
    /// `impl<T> FromIterator<T> for Vec<T>`.
    pub(super) fn settle_bound(&mut self, ty: &Ty, tr: &TraitRef) {
        let self_ty = self.infer.resolve(ty);
        if !self_ty.has_infer() && !tr.args.iter().any(|t| self.infer.resolve(t).has_infer()) {
            return; // nothing left to choose
        }
        let env = self.env;
        // each candidate, as the type and the arguments of the trait it is for
        let mut candidates: Vec<(Vec<String>, Ty, Vec<Ty>)> = Vec::new();
        match crate::scope::head_key(&self_ty) {
            Some(head) => {
                for imp in env.impls_for(tr.trait_id, &head, env.owner_of(self.file)) {
                    candidates.push((
                        imp.generics.clone(),
                        imp.self_ty.clone(),
                        imp.trait_ref.args.clone(),
                    ));
                }
            }
            None => {
                for b in traits::bounds_on(env, &self.assumed, &self_ty)
                    .iter()
                    .filter(|b| b.trait_ref.trait_id == tr.trait_id)
                {
                    candidates.push((Vec::new(), b.ty.clone(), b.trait_ref.args.clone()));
                }
            }
        }
        let fits = |this: &mut Self, (generics, cty, args): &(Vec<String>, Ty, Vec<Ty>)| -> bool {
            let vars: Vec<Ty> = generics.iter().map(|_| this.fresh()).collect();
            this.infer.unify(&cty.subst(&vars), ty)
                && args.len() == tr.args.len()
                && args.iter().zip(&tr.args).all(|(a, t)| this.infer.unify(&a.subst(&vars), t))
        };
        let mut matching = Vec::new();
        for candidate in &candidates {
            // only a try: whatever it binds is undone
            let snapshot = self.infer.snapshot();
            if fits(self, candidate) {
                matching.push(candidate);
            }
            self.infer.restore(snapshot);
        }
        if let [only] = matching.as_slice() {
            fits(self, only);
        }
    }

    /// Bounds such as `I: Iterator<Item = T>` tie type arguments together: once `I` is
    /// known, so is `T`.
    pub(super) fn settle_assoc(&mut self, sig: &FnSig, targs: &[Ty]) {
        for bound in sig.bounds.iter().filter(|b| !b.assoc_eq.is_empty()) {
            let bound = bound.subst(targs);
            for (index, wanted) in &bound.assoc_eq {
                let proj = Proj {
                    self_ty: bound.ty.clone(),
                    trait_ref: bound.trait_ref.clone(),
                    assoc: *index,
                };
                // not `norm`, which settles an open literal on its default to reduce a
                // projection: what is expected of the call may still give it another type
                let found = self.infer.resolve(&Ty::Proj(Box::new(proj)));
                let viewer = self.env.owner_of(self.file);
                let found = traits::normalize(self.env, &self.assumed, Some(viewer), &found);
                // still waiting for the type: checked again once everything is known
                if !matches!(found, Ty::Proj(_)) {
                    let wanted = self.norm(wanted);
                    self.infer.unify(&found, &wanted);
                }
            }
        }
    }

    /// Using a function with type arguments: they have to meet its bounds.
    pub(super) fn require_bounds(&mut self, sig: &FnSig, targs: &[Ty], span: Span) {
        self.add_call_goals(sig, targs);
        for (idx, bound) in sig.bounds.iter().enumerate() {
            self.obligations.push(Obligation::Bound {
                bound: bound.subst(targs),
                span,
                origin: BoundOrigin::Fn { id: sig.id, bound_index: idx as u32 },
            });
        }
    }

    /// "`Vec<i32>` does not implement `Shape`", with the bound that is behind it when that
    /// is another one.
    pub(super) fn not_implemented(
        &self,
        ty: &Ty,
        tr: &TraitRef,
        failed: &Bound,
        origin: &str,
    ) -> String {
        let name = |tr: &TraitRef| self.env.display_trait(tr, &self.sig.generics);
        if let Some(marker) = self.env.marker(tr.trait_id)
            && let Some(found) = traits::blocked(self.env, &self.assumed, marker, ty)
        {
            return traits::explain_blocked(
                self.env,
                &self.sig.generics,
                ty,
                marker,
                &found,
                origin,
            );
        }
        if traits::gave_up() {
            return traits::gave_up_message(&self.show(ty), &name(tr));
        }
        let mut out = format!("`{}` does not implement `{}`", self.show(ty), name(tr));
        if failed.ty != *ty || failed.trait_ref != *tr {
            out.push_str(&format!(
                ": `{}` does not implement `{}`",
                self.show(&failed.ty),
                name(&failed.trait_ref)
            ));
        }
        out.push_str(origin);
        out
    }

    /// The methods named `name` that the bounds on a type parameter give it, each with the
    /// type arguments of its trait: the type itself first.
    pub(super) fn bound_methods(&self, ty: &Ty, name: &str) -> Vec<(DefId, Vec<Ty>)> {
        let mut out: Vec<(DefId, Vec<Ty>)> = Vec::new();
        for bound in traits::bounds_on(self.env, &self.assumed, ty).iter() {
            let Some(tr) = self.env.trait_def(bound.trait_ref.trait_id) else { continue };
            let Some(method) = tr.methods.get(name) else { continue };
            let mut head = vec![ty.clone()];
            head.extend(bound.trait_ref.args.iter().cloned());
            if !out.iter().any(|(m, h)| m == method && *h == head) {
                out.push((*method, head));
            }
        }
        out
    }

    /// The one method the bounds on a type parameter give it under this name. More than one
    /// is reported; none is for the caller to report.
    pub(super) fn bound_method(
        &mut self,
        ty: &Ty,
        name: &str,
        span: Span,
    ) -> Option<(DefId, Vec<Ty>)> {
        let found = self.bound_methods(ty, name);
        if let [(first, head), rest @ ..] = found.as_slice()
            && !rest.is_empty()
            && rest.iter().all(|(m, _)| m == first)
        {
            // bound by one trait more than once, with different arguments: the arguments
            // of the call say which bound it is
            let mut open = vec![ty.clone()];
            open.extend((1..head.len()).map(|_| self.fresh()));
            return Some((*first, open));
        }
        if let [(a, _), (b, _), ..] = found.as_slice() {
            let env = self.env;
            let trait_of = |m: &DefId| {
                env.fn_sig(*m)
                    .and_then(|s| s.trait_decl)
                    .and_then(|t| env.trait_def(t))
                    .map_or("?", |t| t.name.as_str())
            };
            let msg = format!(
                "`{name}` is a method of both `{}` and `{}` here; say which one, as in `{}::{name}(..)`",
                trait_of(a),
                trait_of(b),
                trait_of(a),
            );
            self.error(span, msg);
        }
        found.into_iter().next()
    }

    /// `E::from_number(n)` for an enum whose variants hold nothing and that does not define
    /// `from_number` itself: the variant whose number is `n`, or `None`.
    pub(super) fn enum_from_number(
        &mut self,
        path: &ast::Path,
        args: &[ast::Expr],
        span: Span,
    ) -> Option<ExprId> {
        let segments: Vec<String> = path.segments().map(|s| s.text()).collect::<Option<_>>()?;
        let (last, head) = segments.split_last()?;
        if last != "from_number" || head.is_empty() {
            return None;
        }
        let env = self.env;
        let adt = self.resolver.resolve_adt_path(head)?;
        let def = env.adt(adt)?;
        let AdtKind::Enum(variants) = &def.kind else { return None };
        if variants.is_empty()
            || !def.generics.is_empty()
            || variants.iter().any(|v| !v.fields.is_empty())
        {
            return None;
        }
        if env.method(adt, "from_number").is_some() {
            return None;
        }
        if args.len() != 1 {
            self.error(
                span,
                format!("`from_number` takes one number but {} were supplied", args.len()),
            );
            return Some(self.err(span));
        }
        let number = self.infer.fresh(VarKind::Int);
        let arg = self.expr(&args[0]);
        self.coerce(&number, arg);
        let enum_ty = Ty::Adt(adt, Vec::new());
        let ty = match env.core_type("Option") {
            Some(option) => Ty::Adt(option, vec![enum_ty.clone()]),
            None => Ty::Error,
        };
        Some(self.alloc(
            ExprKind::Call {
                callee: Callee::Builtin(Builtin::EnumFromNumber, vec![enum_ty]),
                args: vec![arg],
            },
            ty,
            span,
        ))
    }

    /// `Email::parse(raw)` and `Email::from_str("...")` for `schema Name = Base where { .. };`.
    pub(super) fn schema_newtype_call(
        &mut self,
        path: &ast::Path,
        args: &[ast::Expr],
        span: Span,
    ) -> Option<ExprId> {
        let segments: Vec<String> = path.segments().map(|s| s.text()).collect::<Option<_>>()?;
        let (last, head) = segments.split_last()?;
        if (last != "parse" && last != "from_str") || head.is_empty() {
            return None;
        }
        let env = self.env;
        let adt = self.resolver.resolve_adt_path(head)?;
        let def = env.adt(adt)?;
        let base_ty = def.schema_newtype_inner()?.clone();
        if env.method(adt, last).is_some() {
            return None;
        }
        let is_from_str = last == "from_str";
        if is_from_str && env.core_type("String").is_none_or(|s| base_ty != Ty::Adt(s, Vec::new()))
        {
            return None;
        }
        if args.len() != 1 {
            self.error(span, format!("`{last}` takes 1 argument but {} were supplied", args.len()));
            return Some(self.err(span));
        }
        let expected_arg = if is_from_str { Ty::Str } else { base_ty.clone() };
        let arg = self.expr_expecting(&args[0], Some(&expected_arg));
        self.coerce(&expected_arg, arg);
        let newtype_ty = Ty::Adt(adt, Vec::new());
        let err_ty = match env.schema_type("ValidationError") {
            Some(e) => Ty::Adt(e, Vec::new()),
            None => {
                self.error(span, "the core library is missing `schema::ValidationError`");
                Ty::Error
            }
        };
        let ret_ty = match env.core_type("Result") {
            Some(res) => Ty::Adt(res, vec![newtype_ty.clone(), err_ty]),
            None => Ty::Error,
        };
        let builtin = if is_from_str { Builtin::SchemaFromStr } else { Builtin::SchemaParse };
        Some(self.alloc(
            ExprKind::Call { callee: Callee::Builtin(builtin, vec![newtype_ty]), args: vec![arg] },
            ret_ty,
            span,
        ))
    }

    /// Settle the type arguments of a constructor that are still open by the type that is
    /// expected of what it makes: `Some(..)` where an `Option<Box<dyn Shape>>` is expected
    /// is one, so its argument is expected to be a `Box<dyn Shape>`. An argument that was
    /// written, or settled otherwise, stays; the two are compared where the value is used.
    pub(super) fn meet_hint(&mut self, adt: DefId, targs: &[Ty], hint: Option<&Ty>) {
        let Some(Ty::Adt(wanted, wanted_args)) = hint.map(|h| self.shallow(h)) else { return };
        if wanted != adt || wanted_args.len() != targs.len() {
            return;
        }
        for (targ, wanted) in targs.iter().zip(&wanted_args) {
            let snapshot = self.infer.snapshot();
            let fits = self.infer.unify(targ, wanted);
            self.infer.restore(snapshot);
            if fits {
                self.infer.unify(targ, wanted);
            }
        }
    }

    pub(super) fn call_expr(&mut self, c: &ast::CallExpr, span: Span, hint: Option<Ty>) -> ExprId {
        let args: Vec<ast::Expr> = c.args().collect();
        let env = self.env;
        let Some(callee) = c.callee() else { return self.err(span) };
        if let ast::Expr::Path(p) = &callee {
            let Some(path) = p.path() else { return self.err(span) };
            if let Some(found) = self.enum_from_number(&path, &args, span) {
                return found;
            }
            if let Some(found) = self.schema_newtype_call(&path, &args, span) {
                return found;
            }
            match self.resolve_path(&path) {
                PathRes::Fn(id, head, own) => return self.call_fn(id, head, own, None, args, span),
                PathRes::Builtin(name, ga) => return self.builtin_call(&name, ga, args, span),
                PathRes::Variant(adt, idx, head) => {
                    let Some(def) = env.adt(adt) else { return self.err(span) };
                    let variant = &def.variants()[idx as usize];
                    if variant.kind != VariantKind::Tuple {
                        self.error(
                            sp(callee.syntax()),
                            format!(
                                "variant `{}` does not take arguments in parentheses",
                                variant.name
                            ),
                        );
                        for a in &args {
                            self.expr(a);
                        }
                        return self.err(span);
                    }
                    let targs = self.adt_targs(adt, head);
                    self.meet_hint(adt, &targs, hint.as_ref());
                    if args.len() != variant.fields.len() {
                        self.error(
                            span,
                            format!(
                                "variant `{}` takes {} value(s) but {} were supplied",
                                variant.name,
                                variant.fields.len(),
                                args.len()
                            ),
                        );
                    }
                    let mut fields = Vec::new();
                    for (i, a) in args.iter().enumerate() {
                        let id = match variant.fields.get(i) {
                            Some(f) => {
                                let expected = f.ty.subst(&targs);
                                let id = self.expr_expecting(a, Some(&expected));
                                self.coerce(&expected, id);
                                id
                            }
                            None => self.expr(a),
                        };
                        fields.push(id);
                    }
                    let ty = Ty::Adt(adt, targs.clone());
                    if fields.len() != variant.fields.len() {
                        return self.alloc(ExprKind::Error, ty, span);
                    }
                    return self.alloc(
                        ExprKind::Adt { adt, targs, variant: Some(idx), fields },
                        ty,
                        span,
                    );
                }
                PathRes::Local(l) => {
                    let ty = self.locals[l as usize].ty.clone();
                    let f = self.alloc(ExprKind::Local(l), ty, sp(callee.syntax()));
                    return self.call_ptr(f, args, span);
                }
                PathRes::Static(id) => {
                    // a static that holds a closure or a function pointer
                    let f = self.static_place(id, sp(callee.syntax()));
                    return self.call_ptr(f, args, span);
                }
                PathRes::Adt(id, head) if env.adt(id).is_some_and(|a| a.tuple) => {
                    return self.tuple_struct_call(id, head, args, sp(callee.syntax()), span, hint);
                }
                PathRes::Adt(id, _) => {
                    let name = self
                        .env
                        .adt(id)
                        .map_or(String::new(), |a| format!(", found the type `{}`", a.name));
                    self.error(sp(callee.syntax()), format!("expected a function{name}"));
                    for a in &args {
                        self.expr(a);
                    }
                    return self.err(span);
                }
                PathRes::Const(..) | PathRes::Lit(..) => {
                    self.error(sp(callee.syntax()), "expected a function");
                    for a in &args {
                        self.expr(a);
                    }
                    return self.err(span);
                }
                PathRes::Err => {
                    for a in &args {
                        self.expr(a);
                    }
                    return self.err(span);
                }
            }
        }
        let f = self.expr(&callee);
        self.call_ptr(f, args, span)
    }

    /// `Id(5)`, for `struct Id(u32);`.
    fn tuple_struct_call(
        &mut self,
        adt: DefId,
        head: Vec<Ty>,
        args: Vec<ast::Expr>,
        callee: Span,
        span: Span,
        hint: Option<Ty>,
    ) -> ExprId {
        let env = self.env;
        let Some(def) = env.adt(adt) else { return self.err(span) };
        self.require_constructor(def, callee);
        let decl = def.struct_fields();
        let targs = self.adt_targs(adt, head);
        self.meet_hint(adt, &targs, hint.as_ref());
        if args.len() != decl.len() {
            let message = format!(
                "`{}` takes {} value(s) but {} were supplied",
                def.name,
                decl.len(),
                args.len()
            );
            self.error(span, message);
        }
        let mut fields = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let id = match decl.get(i) {
                Some(f) => {
                    let expected = f.ty.subst(&targs);
                    let id = self.expr_expecting(a, Some(&expected));
                    self.coerce(&expected, id);
                    id
                }
                None => self.expr(a),
            };
            fields.push(id);
        }
        let ty = Ty::Adt(adt, targs.clone());
        if fields.len() != decl.len() {
            return self.alloc(ExprKind::Error, ty, span);
        }
        self.alloc(ExprKind::Adt { adt, targs, variant: None, fields }, ty, span)
    }

    /// An expression whose type is expected to be `expected`. The expectation is what
    /// gives the parameters of a closure their types before its body is checked.
    pub(super) fn expr_expecting(&mut self, e: &ast::Expr, expected: Option<&Ty>) -> ExprId {
        // what is expected reaches the parts of a constructor or a literal when one of
        // them is to become a pointer to a `dyn` value
        // or a closure, which a named function becomes: `[inc, |x| x * x]`
        self.hint = expected.map(|t| self.infer.resolve(t)).filter(|t| {
            t.has_dyn()
                || match t {
                    Ty::Array(elem, _) => self.env.closure_sig(elem).is_some(),
                    // a tuple, an `Option` or another type made of closures
                    Ty::Adt(_, args) => args.iter().any(|a| self.env.closure_sig(a).is_some()),
                    _ => false,
                }
        });
        match e {
            ast::Expr::Closure(c) => {
                self.hint = None;
                self.closure_expr(c, sp(c.syntax()), expected)
            }
            // an `if` or a `match` whose branches are to meet in a pointer to a `dyn` value
            ast::Expr::If(_) | ast::Expr::Match(_) | ast::Expr::Block(_) | ast::Expr::Paren(_) => {
                let target = expected.map(|t| self.shallow(t)).filter(|t| {
                    t.is_fat_pointer()
                        || matches!(t, Ty::Adt(_, args) if matches!(args.as_slice(), [Ty::Dyn(_)]))
                });
                let outer = std::mem::replace(&mut self.branch_target, target);
                let id = self.expr(e);
                self.branch_target = outer;
                id
            }
            other => {
                let outer = self.branch_target.take();
                let id = self.expr(other);
                self.branch_target = outer;
                id
            }
        }
    }

    /// What to say of the argument `param` of `function`, if it is a closure that may be
    /// called more than once.
    fn asks_more(&mut self, expected: &Ty, function: &str, param: &str) -> Option<String> {
        let kind = self.env.closure_kind(expected)?;
        (!kind.is_once())
            .then(|| format!("parameter `{param}` of `{function}` is `{}`", self.show(expected)))
    }

    /// Remember that the closure written at `id` is an argument that may be called more
    /// than once, so that a capture it gives away is reported with the parameter.
    fn note_asked(&mut self, id: ExprId, asked: String) {
        if let ExprKind::Closure { index, .. } = self.exprs[id as usize].kind
            && let Some(lifted) = self.lifted.get_mut(index as usize)
        {
            lifted.asked = Some(asked);
        }
    }

    /// Call of a value: a function pointer or a closure.
    pub(super) fn call_ptr(&mut self, f: ExprId, args: Vec<ast::Expr>, span: Span) -> ExprId {
        let f = self.strip_refs(f);
        let fty = self.shallow(&self.ty(f));
        let closure = self.env.closure_sig(&fty).map(|(p, r)| (p.to_vec(), r.clone()));
        let (params, ret, is_closure) = match (closure, fty) {
            (Some((params, ret)), _) => (params, ret, true),
            (None, Ty::FnPtr(params, ret)) => (params, *ret, false),
            (None, fty) => {
                if !fty.is_error() {
                    let msg = format!("expected a function, found `{}`", self.show(&fty));
                    self.error(self.espan(f), msg);
                }
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            }
        };
        if args.len() != params.len() {
            self.error(
                span,
                format!(
                    "this function takes {} argument(s) but {} were supplied",
                    params.len(),
                    args.len()
                ),
            );
        }
        let mut ids = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let id = self.expr_expecting(a, params.get(i));
            if let Some(p) = params.get(i) {
                self.coerce(p, id);
            }
            ids.push(id);
        }
        if ids.len() != params.len() {
            return self.alloc(ExprKind::Error, ret, span);
        }
        if is_closure {
            return self.alloc(ExprKind::CallClosure { f, args: ids }, ret, span);
        }
        self.alloc(ExprKind::Call { callee: Callee::Ptr(f), args: ids }, ret, span)
    }

    pub(super) fn parse_format(
        &mut self,
        text: &str,
        span: Span,
    ) -> (Vec<String>, Vec<FormatSpec>) {
        let mut pieces = vec![String::new()];
        let mut specs = Vec::new();
        let mut chars = text.chars().peekable();
        let invalid = |this: &mut Self, what: String| {
            this.error(span, format!("invalid format string: {what}"));
            (Vec::new(), Vec::new())
        };
        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    pieces.last_mut().unwrap().push('{');
                }
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    pieces.last_mut().unwrap().push('}');
                }
                '{' => {
                    let mut inside = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some(c) => inside.push(c),
                            None => {
                                return invalid(
                                    self,
                                    "a `{` without its `}` (write `{{` for a literal brace)".into(),
                                );
                            }
                        }
                    }
                    let spec = match inside.strip_prefix(':') {
                        _ if inside.is_empty() => Some(FormatSpec::default()),
                        Some(spec) => FormatSpec::parse(spec),
                        None => None,
                    };
                    let Some(spec) = spec else {
                        return invalid(
                            self,
                            format!(
                                "`{{{inside}}}` is not a placeholder; use `{{}}` or a specifier such as \
                                 `{{:>8}}`, `{{:05}}`, `{{:.2}}` or `{{:x}}`"
                            ),
                        );
                    };
                    specs.push(spec);
                    pieces.push(String::new());
                }
                '}' => {
                    return invalid(
                        self,
                        "a `}` without its `{` (write `}}` for a literal brace)".into(),
                    );
                }
                other => pieces.last_mut().unwrap().push(other),
            }
        }
        (pieces, specs)
    }

    pub(super) fn builtin_call(
        &mut self,
        name: &str,
        ga: Option<ast::GenericArgs>,
        args: Vec<ast::Expr>,
        span: Span,
    ) -> ExprId {
        let targs: Vec<Ty> =
            ga.map(|g| g.types().map(|t| self.ast_ty(Some(t))).collect()).unwrap_or_default();
        if name == "include_str" || name == "include_bytes" {
            return self.include_call(name, &args, span);
        }
        if name == "assert_eq" || name == "assert_ne" {
            if args.len() < 2 {
                for a in &args {
                    self.expr(a);
                }
                self.error(
                    span,
                    format!(
                        "`{name}` needs two values to compare, and can take a message after them"
                    ),
                );
                return self.err(span);
            }
            let mut ids: Vec<ExprId> = args[..2].iter().map(|a| self.expr(a)).collect();
            // a type that views itself as a `str`, such as `String`, compared with a `str`
            // is compared as text: `assert_eq(format(..), "text")`
            let (l, r) = (self.shallow(&self.ty(ids[0])), self.shallow(&self.ty(ids[1])));
            let text = |this: &mut Self, id: ExprId, ty: &Ty| -> Option<ExprId> {
                let Ty::Adt(adt, targs) = ty else { return None };
                let as_str = this.env.as_str_method(*adt)?;
                let r = this.autoref(id, false);
                let span = this.espan(id);
                Some(this.alloc(
                    ExprKind::Call { callee: Callee::Fn(as_str, targs.clone()), args: vec![r] },
                    Ty::Str,
                    span,
                ))
            };
            if r == Ty::Str
                && let Some(view) = text(self, ids[0], &l)
            {
                ids[0] = view;
            } else if l == Ty::Str
                && let Some(view) = text(self, ids[1], &r)
            {
                ids[1] = view;
            }
            let left = self.ty(ids[0]);
            self.coerce(&left, ids[1]);
            // a message after the values is formatted, as `format` would, when the values
            // turn out not to match
            if args.len() > 2 {
                let at = (sp(args[2].syntax()).0, sp(args[args.len() - 1].syntax()).1);
                ids.push(self.builtin_call("format", None, args[2..].to_vec(), at));
            }
            let kind =
                if name == "assert_eq" { FormatKind::AssertEq } else { FormatKind::AssertNe };
            let format =
                ExprKind::Format { kind, pieces: Vec::new(), args: ids, specs: Vec::new() };
            return self.alloc(format, Ty::Unit, span);
        }
        let format_kind = match name {
            "println" => Some(FormatKind::Println),
            "print" => Some(FormatKind::Print),
            "eprintln" => Some(FormatKind::Eprintln),
            "eprint" => Some(FormatKind::Eprint),
            "format" => Some(FormatKind::Format),
            "panic" | "unreachable" | "todo" => Some(FormatKind::Panic),
            "assert" => Some(FormatKind::Assert),
            "format_into" => Some(FormatKind::FormatInto),
            _ => None,
        };
        if let Some(kind) = format_kind {
            let mut rest = args.as_slice();
            let mut ids = Vec::new();
            if kind == FormatKind::FormatInto {
                match rest.first() {
                    Some(out) => {
                        let out = self.expr(out);
                        let string = match self.env.core_type("String") {
                            Some(id) => Ty::Adt(id, Vec::new()),
                            None => Ty::Error,
                        };
                        self.coerce(&Ty::reference(string, true), out);
                        ids.push(out);
                        rest = &rest[1..];
                    }
                    None => {
                        self.error(span, "`format_into` needs the `&mut String` to append to");
                        return self.err(span);
                    }
                }
            }
            if kind == FormatKind::Assert {
                match rest.first() {
                    Some(c) => {
                        let cond = self.expr(c);
                        self.coerce(&Ty::Bool, cond);
                        ids.push(cond);
                        rest = &rest[1..];
                    }
                    None => {
                        self.error(span, "`assert` needs a condition");
                        return self.err(span);
                    }
                }
            }
            let (pieces, specs) = match rest.first() {
                Some(ast::Expr::Literal(l))
                    if l.token().is_some_and(|t| t.kind() == SyntaxKind::STRING) =>
                {
                    let text = match l.kind() {
                        Ok(ast::LiteralKind::String(s)) => s,
                        _ => String::new(),
                    };
                    rest = &rest[1..];
                    let (mut pieces, specs) = self.parse_format(&text, sp(l.syntax()));
                    let prefix = match name {
                        "unreachable" => "entered unreachable code: ",
                        "todo" => "not yet implemented: ",
                        _ => "",
                    };
                    if let Some(first) = pieces.first_mut() {
                        first.insert_str(0, prefix);
                    }
                    (pieces, specs)
                }
                Some(other) => {
                    self.error(
                        sp(other.syntax()),
                        format!("the first argument of `{name}` must be a string literal"),
                    );
                    rest = &rest[1..];
                    (vec![String::new()], Vec::new())
                }
                None => {
                    let text = match kind {
                        FormatKind::Panic if name == "unreachable" => "entered unreachable code",
                        FormatKind::Panic if name == "todo" => "not yet implemented",
                        FormatKind::Panic => "explicit panic",
                        FormatKind::Assert => "assertion failed",
                        _ => "",
                    };
                    (vec![text.to_string()], Vec::new())
                }
            };
            if pieces.is_empty() {
                // already reported; the arguments are still checked
                for a in rest {
                    self.expr(a);
                }
                return self.err(span);
            }
            if rest.len() != pieces.len() - 1 {
                self.error(
                    span,
                    format!(
                        "format string has {} placeholder(s) but {} argument(s) were supplied",
                        pieces.len() - 1,
                        rest.len()
                    ),
                );
                for a in rest {
                    self.expr(a);
                }
                return self.err(span);
            }
            for (a, spec) in rest.iter().zip(&specs) {
                let id = self.expr(a);
                let (ty, at) = (self.ty(id), self.espan(id));
                if spec.radix.is_some() {
                    self.obligations.push(Obligation::Integer(ty.clone(), at));
                }
                if spec.precision.is_some() || spec.exp.is_some() {
                    self.obligations.push(Obligation::Precision(ty, at, spec.exp.is_some()));
                }
                ids.push(id);
            }
            let ty = match kind {
                FormatKind::Panic => Ty::Never,
                FormatKind::Format => match self.env.core_type("String") {
                    Some(id) => Ty::Adt(id, Vec::new()),
                    None => Ty::Error,
                },
                _ => Ty::Unit,
            };
            return self.alloc(ExprKind::Format { kind, pieces, args: ids, specs }, ty, span);
        }

        let arg_ids: Vec<ExprId> = args.iter().map(|a| self.expr(a)).collect();
        let arity = |this: &mut Self, n: usize| -> bool {
            if arg_ids.len() != n {
                this.error(
                    span,
                    format!("`{name}` takes {n} argument(s) but {} were supplied", arg_ids.len()),
                );
                return false;
            }
            true
        };
        let one_targ = |this: &mut Self, targs: &[Ty]| -> Ty {
            match targs {
                [t] => t.clone(),
                [] => this.fresh(),
                _ => {
                    this.error(span, format!("`{name}` takes one generic argument"));
                    Ty::Error
                }
            }
        };
        if let Some(op) = SimdOp::ALL.into_iter().find(|op| op.name() == name) {
            return self.simd_call(op, &targs, arg_ids, span);
        }
        let (builtin, targ, ret) = match name {
            "const_assert" => {
                if arg_ids.is_empty() || arg_ids.len() > 2 {
                    self.error(span, "`const_assert` takes 1 or 2 arguments: a `bool` condition and an optional `str` message");
                    return self.err(span);
                }
                self.coerce(&Ty::Bool, arg_ids[0]);
                if let Some(&msg) = arg_ids.get(1) {
                    self.coerce(&Ty::Str, msg);
                }
                (Builtin::ConstAssert, Ty::Unit, Ty::Unit)
            }
            "size_of" | "align_of" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(
                        span,
                        format!("`{name}` needs a type argument, as in `{name}::<T>()`"),
                    );
                    return self.err(span);
                }
                let b = if name == "size_of" { Builtin::SizeOf } else { Builtin::AlignOf };
                (b, targs[0].clone(), Ty::USIZE)
            }
            "debug_assertions" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                (Builtin::DebugAssertions, Ty::Error, Ty::Bool)
            }
            "development_build" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                (Builtin::DevelopmentBuild, Ty::Error, Ty::Bool)
            }
            "needs_drop" | "is_copy" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(
                        span,
                        format!("`{name}` needs a type argument, as in `{name}::<T>()`"),
                    );
                    return self.err(span);
                }
                let b = if name == "needs_drop" { Builtin::NeedsDrop } else { Builtin::IsCopy };
                (b, targs[0].clone(), Ty::Bool)
            }
            "type_id" | "type_name" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(
                        span,
                        format!("`{name}` needs a type argument, as in `{name}::<T>()`"),
                    );
                    return self.err(span);
                }
                if name == "type_id" {
                    (Builtin::TypeId, targs[0].clone(), Ty::U64)
                } else {
                    (Builtin::TypeName, targs[0].clone(), Ty::Str)
                }
            }
            "type_info" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(span, "`type_info` needs a type argument, as in `type_info::<T>()`");
                    return self.err(span);
                }
                let Some(info) = self.env.reflect_type("TypeInfo") else {
                    self.error(span, "the core library is missing `reflect::TypeInfo`");
                    return self.err(span);
                };
                self.obligations.push(Obligation::Reflect(targs[0].clone(), span));
                let info = Ty::reference(Ty::Adt(info, Vec::new()), false);
                (Builtin::TypeInfo, targs[0].clone(), info)
            }
            "schema_info" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(
                        span,
                        "`schema_info` needs a type argument, as in `schema_info::<T>()`",
                    );
                    return self.err(span);
                }
                let Some(info) = self.env.schema_type("SchemaInfo") else {
                    self.error(span, "the core library is missing `schema::SchemaInfo`");
                    return self.err(span);
                };
                self.obligations.push(Obligation::Schema(targs[0].clone(), span));
                let info = Ty::reference(Ty::Adt(info, Vec::new()), false);
                (Builtin::SchemaInfo, targs[0].clone(), info)
            }
            "openapi_json" | "api_info" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                if targs.len() != 1 {
                    self.error(
                        span,
                        format!("`{name}` needs an `api` argument, as in `{name}::<MyApi>()`"),
                    );
                    return self.err(span);
                }
                let ok_api = matches!(&targs[0], Ty::Adt(id, a) if a.is_empty() && self.env.api(*id).is_some());
                if !ok_api && !targs[0].is_error() {
                    self.error(
                        span,
                        format!(
                            "`{name}` requires an `api` contract type, found `{}`",
                            self.show(&targs[0])
                        ),
                    );
                    return self.err(span);
                }
                if name == "openapi_json" {
                    (Builtin::OpenApiJson, targs[0].clone(), Ty::Str)
                } else {
                    let Some(info) = self.env.schema_type("ApiInfo") else {
                        self.error(span, "the core library is missing `schema::ApiInfo`");
                        return self.err(span);
                    };
                    (
                        Builtin::ApiInfo,
                        targs[0].clone(),
                        Ty::reference(Ty::Adt(info, Vec::new()), false),
                    )
                }
            }
            "null" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                let t = one_targ(self, &targs);
                (Builtin::Null, t.clone(), Ty::ptr(t))
            }
            "slice_from_raw" | "slice_from_raw_mut" => {
                if !arity(self, 2) {
                    return self.err(span);
                }
                self.require_unchecked(span, &format!("`{name}`"));
                let t = one_targ(self, &targs);
                self.coerce(&Ty::ptr(t.clone()), arg_ids[0]);
                self.coerce(&Ty::USIZE, arg_ids[1]);
                (
                    Builtin::SliceFromRaw,
                    t.clone(),
                    Ty::Slice(Box::new(t), name == "slice_from_raw_mut"),
                )
            }
            "str_from_raw" => {
                if !arity(self, 2) {
                    return self.err(span);
                }
                self.require_unchecked(span, "`str_from_raw`");
                self.coerce(&Ty::ptr(Ty::U8), arg_ids[0]);
                self.coerce(&Ty::USIZE, arg_ids[1]);
                (Builtin::StrFromRaw, Ty::U8, Ty::Str)
            }
            "hash_of" => {
                if !arity(self, 2) {
                    return self.err(span);
                }
                let t = one_targ(self, &targs);
                self.coerce(&Ty::reference(t.clone(), false), arg_ids[0]);
                self.coerce(&Ty::U64, arg_ids[1]);
                self.obligations.push(Obligation::Hash(t.clone(), span));
                (Builtin::HashOf, t, Ty::U64)
            }
            "fmt_into" | "debug_into" => {
                if !arity(self, 2) {
                    return self.err(span);
                }
                let t = one_targ(self, &targs);
                self.coerce(&Ty::reference(t.clone(), false), arg_ids[0]);
                let string = match self.env.core_type("String") {
                    Some(id) => Ty::Adt(id, Vec::new()),
                    None => Ty::Error,
                };
                self.coerce(&Ty::reference(string, true), arg_ids[1]);
                let b = if name == "fmt_into" { Builtin::FmtInto } else { Builtin::DebugInto };
                (b, t, Ty::Unit)
            }
            "caller_location" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                (Builtin::CallerLocation, Ty::Unit, Ty::Str)
            }
            "frame_address" => {
                if !arity(self, 0) {
                    return self.err(span);
                }
                (Builtin::FrameAddress, Ty::Unit, Ty::ptr(Ty::Int(IntTy::U8)))
            }
            _ if AppField::ALL.iter().any(|(_, n)| *n == name) => {
                let (field, _) =
                    AppField::ALL.into_iter().find(|(_, n)| *n == name).expect("listed");
                if !arity(self, 0) {
                    return self.err(span);
                }
                if !crate::scope::is_core_package(&self.scope.path) {
                    let wanted = name.strip_prefix("app_").unwrap_or(name);
                    self.error(
                        span,
                        format!("`{name}` is for the core library; call `core::app::{wanted}()`"),
                    );
                    return self.err(span);
                }
                (Builtin::AppInfo(field), Ty::Unit, field.ty())
            }
            "forget" => {
                if !arity(self, 1) {
                    return self.err(span);
                }
                let t = one_targ(self, &targs);
                self.coerce(&t, arg_ids[0]);
                (Builtin::Forget, t, Ty::Unit)
            }
            "drop_in_place" => {
                if !arity(self, 1) {
                    return self.err(span);
                }
                self.require_unchecked(span, "`drop_in_place`");
                let t = one_targ(self, &targs);
                self.coerce(&Ty::ptr(t.clone()), arg_ids[0]);
                (Builtin::DropInPlace, t, Ty::Unit)
            }
            _ if IntOp::ALL.iter().any(|op| op.name() == name) => {
                let op = IntOp::ALL.into_iter().find(|op| op.name() == name).expect("listed");
                if !arity(self, op.operands()) {
                    return self.err(span);
                }
                let t = one_targ(self, &targs);
                self.coerce(&t, arg_ids[0]);
                if op.operands() == 2 {
                    let second = if matches!(op, IntOp::RotateLeft | IntOp::RotateRight) {
                        Ty::Int(IntTy::U32)
                    } else {
                        t.clone()
                    };
                    self.coerce(&second, arg_ids[1]);
                }
                self.obligations.push(Obligation::Int(op, t.clone(), span));
                let ret = op.result(&t);
                (Builtin::Int(op), t, ret)
            }
            _ => {
                let Some(op) = AtomicOp::ALL.into_iter().find(|op| op.name() == name) else {
                    return self.err(span);
                };
                if !arity(self, 1 + op.operands()) {
                    return self.err(span);
                }
                self.require_unchecked(span, &format!("`{name}`"));
                let t = one_targ(self, &targs);
                self.coerce(&Ty::ptr(t.clone()), arg_ids[0]);
                for value in &arg_ids[1..] {
                    self.coerce(&t, *value);
                }
                self.obligations.push(Obligation::Atomic(op, t.clone(), span));
                let ret = if op == AtomicOp::Store { Ty::Unit } else { t.clone() };
                (Builtin::Atomic(op), t, ret)
            }
        };
        self.alloc(
            ExprKind::Call { callee: Callee::Builtin(builtin, vec![targ]), args: arg_ids },
            ret,
            span,
        )
    }

    /// `simd_add::<V>(a, b)` and the other SIMD operations: they take the type they work on,
    /// and the type they give where it is another one (`simd_lt::<V, M>`).
    fn simd_call(&mut self, op: SimdOp, targs: &[Ty], arg_ids: Vec<ExprId>, span: Span) -> ExprId {
        let name = op.name();
        if !crate::scope::is_core_package(&self.scope.path) {
            self.error(
                span,
                format!("`{name}` is for the core library; `core::simd` has its types"),
            );
            return self.err(span);
        }
        if arg_ids.len() != op.operands() {
            self.error(
                span,
                format!(
                    "`{name}` takes {} argument(s) but {} were supplied",
                    op.operands(),
                    arg_ids.len()
                ),
            );
            return self.err(span);
        }
        let wanted = if op.two_types() { 2 } else { 1 };
        let (v, r) = match targs {
            [v] if wanted == 1 => (v.clone(), v.clone()),
            [v, r] if wanted == 2 => (v.clone(), r.clone()),
            [] if wanted == 1 => {
                let v = self.fresh();
                (v.clone(), v)
            }
            [] => (self.fresh(), self.fresh()),
            _ => {
                let what =
                    if wanted == 1 { "one generic argument" } else { "two generic arguments" };
                self.error(span, format!("`{name}` takes {what}"));
                return self.err(span);
            }
        };
        match op {
            SimdOp::Splat => {
                let lane = match self.infer.resolve(&v) {
                    Ty::Adt(id, _) => self.env.adt(id).and_then(|a| a.simd_lane()).cloned(),
                    _ => None,
                };
                match lane {
                    Some(lane) => self.coerce(&lane, arg_ids[0]),
                    None => {
                        self.error(span, "`simd_splat` needs the `#[simd]` type written out: `simd_splat::<V>(x)`");
                        return self.err(span);
                    }
                }
            }
            SimdOp::Select => {
                self.coerce(&r, arg_ids[0]);
                self.coerce(&v, arg_ids[1]);
                self.coerce(&v, arg_ids[2]);
            }
            _ => {
                for a in &arg_ids {
                    self.coerce(&v, *a);
                }
            }
        }
        self.obligations.push(Obligation::Simd(op, v.clone(), r.clone(), span));
        // `simd_select` takes a mask of the second type but gives the first
        let ret = if op == SimdOp::Select { v.clone() } else { r.clone() };
        self.alloc(
            ExprKind::Call {
                callee: Callee::Builtin(Builtin::Simd(op), vec![v, r]),
                args: arg_ids,
            },
            ret,
            span,
        )
    }

    /// `include_str("path")` or `include_bytes("path")`: the contents of a file, relative to
    /// the file being checked, as a `str` or a `[u8]`.
    pub(super) fn include_call(&mut self, name: &str, args: &[ast::Expr], span: Span) -> ExprId {
        let text = name == "include_str";
        let ty = if text { Ty::Str } else { Ty::Slice(Box::new(Ty::U8), false) };
        let path = match args {
            [ast::Expr::Literal(l)]
                if l.token().is_some_and(|t| t.kind() == SyntaxKind::STRING) =>
            {
                match l.kind() {
                    Ok(ast::LiteralKind::String(s)) => Some((s, sp(l.syntax()))),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some((path, at)) = path else {
            for a in args {
                self.expr(a);
            }
            self.error(
                span,
                format!("`{name}` takes one argument: the path of a file, as a string literal"),
            );
            return self.err(span);
        };
        match (self.include)(&path) {
            Ok(file) if text && !file.utf8 => {
                // the path as written: diagnostics are cached and shared between projects
                self.error(at, format!("`{path}` is not UTF-8 text, which a `str` must be; `include_bytes` includes any file"));
                self.err(span)
            }
            Ok(file) => {
                self.add_ref(at, Symbol::File(file.path.clone()));
                let lit = Lit::Include { hash: file.hash, len: file.len, text };
                self.alloc(ExprKind::Lit(lit), ty, span)
            }
            Err(message) => {
                self.error(at, message);
                self.err(span)
            }
        }
    }

    pub(super) fn method_call(&mut self, m: &ast::MethodCallExpr, span: Span) -> ExprId {
        let args: Vec<ast::Expr> = m.args().collect();
        let recv = self.expr_opt(m.receiver(), span);
        let Some(name_ref) = m.name_ref() else { return self.err(span) };
        let name = name_ref.text();
        let name_span = sp(name_ref.syntax());
        let env = self.env;
        // what has been learnt since may settle what the receiver is
        self.solve_goals();
        let mut base = self.shallow(&self.ty(recv));
        while let Ty::Ref(inner, _) = &base {
            base = self.shallow(inner);
        }
        // a method called on a literal: the literal is of the type it would end up as
        base = self.infer.default_literal(&base);
        // A type that implements `Deref`, as a `Box` does, has the methods of what it
        // gives access to, after its own and those of the traits it implements itself.
        let mut recv = recv;
        let mut steps = 0;
        while steps < MAX_AUTO_DEREF && self.method_is_behind(&base, &name) {
            recv = self.deref_through(recv);
            base = self.shallow(&self.ty(recv));
            while let Ty::Ref(inner, _) = &base {
                base = self.shallow(inner);
            }
            steps += 1;
        }
        // a `dyn` value has the methods of its trait and of that trait's supertraits, as far
        // as they can be called without knowing the type
        if let Ty::Dyn(d) = &base {
            let found = traits::dyn_traits(env, d).into_iter().find_map(|tr| {
                let method = *env.trait_def(tr.trait_id)?.methods.get(&name)?;
                Some((method, tr))
            });
            if let Some((mid, tr)) = found {
                self.add_ref(name_span, Symbol::Def(mid));
                let sig = env.fn_sig(mid);
                if let Some(why) = sig.and_then(traits::not_dispatchable) {
                    let msg =
                        format!("`{name}` cannot be called on a `{}`: {why}", self.show(&base));
                    self.error(name_span, msg);
                    for a in &args {
                        self.expr(a);
                    }
                    return self.err(span);
                }
                let kind = sig.and_then(|s| s.self_kind).unwrap_or(SelfKind::Ref);
                let recv_arg = self.adjust_receiver(recv, kind, name_span);
                let mut head = vec![base.clone()];
                head.extend(tr.args);
                return self.call_fn(mid, head, m.generic_args(), Some(recv_arg), args, span);
            }
        }
        match &base {
            Ty::Infer(_) => {
                self.error(
                    self.espan(recv),
                    "the type of this value must be known here; add a type annotation",
                );
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            }
            Ty::Error => {
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            }
            Ty::Adt(adt, _) => {
                if let Some(mid) = env.method(*adt, &name) {
                    let Some(sig) = env.fn_sig(mid) else {
                        let adt_name = env.adt(*adt).map_or(String::new(), |a| a.name.clone());
                        self.error(name_span, format!("`{name}` is a constant, not a method; use it as `{adt_name}::{name}`"));
                        for a in &args {
                            self.expr(a);
                        }
                        return self.err(span);
                    };
                    self.check_method_visible(mid, name_span);
                    self.add_ref(name_span, Symbol::Def(mid));
                    let Some(kind) = sig.self_kind else {
                        let adt_name = env.adt(*adt).map_or(String::new(), |a| a.name.clone());
                        self.error(
                            name_span,
                            format!(
                                "`{name}` is an associated function, not a method; call it as `{adt_name}::{name}(..)`"
                            ),
                        );
                        for a in &args {
                            self.expr(a);
                        }
                        return self.err(span);
                    };
                    if env.adt(*adt).and_then(|a| env.clone_fn(a)) == Some(mid) {
                        // the type's own `clone` stands in for the derived one, which also
                        // has to clone whatever the type is generic over
                        self.obligations.push(Obligation::Clone(base.clone(), span));
                    }
                    let recv_arg = self.adjust_receiver(recv, kind, name_span);
                    return self.call_fn(
                        mid,
                        Vec::new(),
                        m.generic_args(),
                        Some(recv_arg),
                        args,
                        span,
                    );
                }
            }
            _ => {}
        }
        // a type parameter has the methods of the traits it is bound by, and so has an
        // associated type of one
        if matches!(base, Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_))
            && !Self::is_builtin_method(&base, &name)
            && let Some((mid, head)) = self.bound_method(&base, &name, name_span)
        {
            self.add_ref(name_span, Symbol::Def(mid));
            let Some(kind) = env.fn_sig(mid).and_then(|s| s.self_kind) else {
                let msg = format!(
                    "`{name}` is an associated function, not a method; call it as `{}::{name}(..)`",
                    self.show(&base)
                );
                self.error(name_span, msg);
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            };
            let (recv, head) = match self.of_values(mid, &base, recv, name_span, span) {
                Ok(Some((values, ty))) => (values, vec![ty]),
                Ok(None) => (recv, head),
                Err(error) => {
                    for a in &args {
                        self.expr(a);
                    }
                    return error;
                }
            };
            let recv_arg = self.adjust_receiver(recv, kind, name_span);
            return self.call_fn(mid, head, m.generic_args(), Some(recv_arg), args, span);
        }
        // Built-in `into_inner()` and `as_inner()` on `schema Name = Base where { .. };` newtypes.
        if let Ty::Adt(adt, targs) = &base
            && let Some(def) = env.adt(*adt)
            && let Some(inner_ty) = def.schema_newtype_inner()
            && matches!(name.as_str(), "into_inner" | "as_inner")
        {
            if !args.is_empty() {
                self.error(span, format!("`{name}` takes no arguments"));
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            }
            let inner = inner_ty.subst(targs);
            if name == "into_inner" {
                let by_val = self.adjust_receiver(recv, SelfKind::Value, name_span);
                return self.alloc(ExprKind::Field { base: by_val, index: 0 }, inner, span);
            } else {
                let stripped = self.strip_refs(recv);
                let fld =
                    self.alloc(ExprKind::Field { base: stripped, index: 0 }, inner.clone(), span);
                return self.alloc(
                    ExprKind::Ref { expr: fld, mutable: false },
                    Ty::reference(inner, false),
                    span,
                );
            }
        }
        // Methods `core` defines on built-in types. A type that can view itself as a `str`
        // borrows the methods of `str`, one that can view itself as a `[T]` (a `Vec`, an
        // array) those of `[T]`, as `as_slice` lends a type indexing; one that can also
        // view itself as a `[mut T]` borrows those of `[mut T]`.
        let (as_slice, as_mut_slice) = match &base {
            Ty::Adt(adt, _) => {
                env.adt(*adt).map_or((None, None), |a| (a.hooks.as_slice, a.hooks.as_mut_slice))
            }
            _ => (None, None),
        };
        let view_of = |this: &Self, ty: &Ty, mutable: bool| -> Option<Ty> {
            match ty {
                Ty::Array(elem, _) => Some(Ty::Slice(elem.clone(), mutable)),
                Ty::Adt(_, targs) => {
                    let hook = if mutable { as_mut_slice } else { as_slice };
                    let sig = env.fn_sig(hook?)?;
                    match sig.ret.subst(targs) {
                        view @ Ty::Slice(_, m) if m == mutable => Some(this.infer.resolve(&view)),
                        _ => None,
                    }
                }
                _ => None,
            }
        };
        let slice_of = |this: &Self, ty: &Ty| view_of(this, ty, false);
        let mut_slice_of = |this: &Self, ty: &Ty| view_of(this, ty, true);
        let lent = match &base {
            Ty::Adt(adt, targs)
                if env.as_str_method(*adt).is_some()
                    && env.prim_method(&Ty::Str, &name).is_some() =>
            {
                let (as_str, method) = (
                    env.as_str_method(*adt).expect("checked"),
                    env.prim_method(&Ty::Str, &name).expect("checked"),
                );
                let r = self.autoref(recv, false);
                let view = self.alloc(
                    ExprKind::Call { callee: Callee::Fn(as_str, targs.clone()), args: vec![r] },
                    Ty::Str,
                    self.espan(recv),
                );
                Some((view, method, Vec::new()))
            }
            Ty::Adt(..) | Ty::Array(..)
                if slice_of(self, &base)
                    .is_some_and(|view| env.prim_method(&view, &name).is_some()) =>
            {
                let targs = match &base {
                    Ty::Adt(_, targs) => targs.clone(),
                    _ => Vec::new(),
                };
                let view_ty = slice_of(self, &base).expect("checked");
                let method = env.prim_method(&view_ty, &name).expect("checked");
                let elem = match &view_ty {
                    Ty::Slice(elem, _) => (**elem).clone(),
                    _ => Ty::Error,
                };
                let r = self.autoref(recv, false);
                let view = match (&base, as_slice) {
                    (Ty::Adt(..), Some(as_slice)) => self.alloc(
                        ExprKind::Call {
                            callee: Callee::Fn(as_slice, targs.clone()),
                            args: vec![r],
                        },
                        view_ty.clone(),
                        self.espan(recv),
                    ),
                    _ => self.alloc(
                        ExprKind::Call {
                            callee: Callee::Builtin(Builtin::ArrayAsSlice, vec![elem.clone()]),
                            args: vec![r],
                        },
                        view_ty.clone(),
                        self.espan(recv),
                    ),
                };
                Some((view, method, vec![elem]))
            }
            Ty::Adt(..) | Ty::Array(..)
                if mut_slice_of(self, &base)
                    .is_some_and(|view| env.prim_method(&view, &name).is_some()) =>
            {
                let targs = match &base {
                    Ty::Adt(_, targs) => targs.clone(),
                    _ => Vec::new(),
                };
                let view_ty = mut_slice_of(self, &base).expect("checked");
                let method = env.prim_method(&view_ty, &name).expect("checked");
                let elem = match &view_ty {
                    Ty::Slice(elem, _) => (**elem).clone(),
                    _ => Ty::Error,
                };
                // the reference the receiver is reached through, if any
                let mut through = self.shallow(&self.ty(recv));
                while let Ty::Ref(inner, _) = &through
                    && matches!(self.shallow(inner), Ty::Ref(..))
                {
                    through = self.shallow(inner);
                }
                let read_only = matches!(through, Ty::Ref(_, false));
                if read_only {
                    self.error(name_span, format!("`{name}` changes the elements, which cannot be done through a `&` reference"));
                }
                let view = match (&base, as_mut_slice) {
                    (Ty::Adt(..), Some(as_mut_slice)) => {
                        let r = if read_only {
                            recv
                        } else {
                            self.adjust_receiver(recv, SelfKind::RefMut, name_span)
                        };
                        self.alloc(
                            ExprKind::Call {
                                callee: Callee::Fn(as_mut_slice, targs.clone()),
                                args: vec![r],
                            },
                            view_ty.clone(),
                            self.espan(recv),
                        )
                    }
                    _ => {
                        let array = self.strip_refs(recv);
                        if !read_only && self.exprs[array as usize].kind.is_place() {
                            self.check_mutable(array, "borrow as mutable");
                        }
                        let r = self.autoref(recv, false);
                        self.alloc(
                            ExprKind::Call {
                                callee: Callee::Builtin(Builtin::ArrayAsSlice, vec![elem.clone()]),
                                args: vec![r],
                            },
                            view_ty.clone(),
                            self.espan(recv),
                        )
                    }
                };
                Some((view, method, vec![elem]))
            }
            Ty::Slice(elem, _) => {
                env.prim_method(&base, &name).map(|method| (recv, method, vec![(**elem).clone()]))
            }
            other => env.prim_method(other, &name).map(|method| (recv, method, Vec::new())),
        };
        if let Some((recv, mid, head)) = lent
            && let Some(kind) = env.fn_sig(mid).and_then(|s| s.self_kind)
        {
            self.check_method_visible(mid, name_span);
            self.add_ref(name_span, Symbol::Def(mid));
            let recv_arg = self.adjust_receiver(recv, kind, name_span);
            return self.call_fn(mid, head, m.generic_args(), Some(recv_arg), args, span);
        }
        // a method of a trait in scope; what the type has of its own comes first
        if !Self::is_builtin_method(&base, &name)
            && let Some((mid, impl_targs)) = self.trait_method(&base, &name, name_span)
        {
            self.add_ref(name_span, Symbol::Def(mid));
            let Some(kind) = env.fn_sig(mid).and_then(|s| s.self_kind) else {
                let msg = format!(
                    "`{name}` is an associated function, not a method; call it as `{}::{name}(..)`",
                    self.show(&base)
                );
                self.error(name_span, msg);
                for a in &args {
                    self.expr(a);
                }
                return self.err(span);
            };
            let (recv, impl_targs) = match self.of_values(mid, &base, recv, name_span, span) {
                Ok(Some((values, ty))) => (values, vec![ty]),
                Ok(None) => (recv, impl_targs),
                Err(error) => {
                    for a in &args {
                        self.expr(a);
                    }
                    return error;
                }
            };
            let recv_arg = self.adjust_receiver(recv, kind, name_span);
            return self.call_fn(mid, impl_targs, m.generic_args(), Some(recv_arg), args, span);
        }
        if let Some(given) = m.generic_args()
            && Self::is_builtin_method(&base, &name)
        {
            // none of the built-in methods has type parameters
            let msg = format!(
                "`{name}` takes 0 generic argument(s) but {} were supplied",
                given.types().count()
            );
            self.error(name_span, msg);
        }
        self.builtin_method(recv, base, &name, name_span, args, span)
    }

    /// `sum` and `product` of `core::Iterator` also take items that are references to a
    /// copy type: the call is then made on an iterator over the values, as if `.cloned()`
    /// were written before it. Returns that iterator and its type, or `None` to call the
    /// method on the receiver itself. Items that cannot be taken this way are reported here,
    /// once, and the error expression stands for the call.
    fn of_values(
        &mut self,
        method: DefId,
        base: &Ty,
        recv: ExprId,
        name_span: Span,
        span: Span,
    ) -> Result<Option<(ExprId, Ty)>, ExprId> {
        let env = self.env;
        let Some(iterator) = self.resolver.core_type("Iterator") else { return Ok(None) };
        let Some(def) = env.trait_def(iterator) else { return Ok(None) };
        if def.methods.get("flatten") == Some(&method) {
            return self.flatten_items(iterator, base, name_span, span);
        }
        // the trait's own two methods: one that an impl or another trait has is left alone
        let Some(name) =
            ["sum", "product"].into_iter().find(|n| def.methods.get(*n) == Some(&method))
        else {
            return Ok(None);
        };
        let trait_ref = TraitRef { trait_id: iterator, args: Vec::new() };
        let item =
            self.norm(&Ty::Proj(Box::new(Proj { self_ty: base.clone(), trait_ref, assoc: 0 })));
        let Ty::Ref(value, mutable) = self.infer.resolve(&item) else { return Ok(None) };
        let value = *value;
        // a number that has no suffix is a number whichever type it ends up with
        let number = self.infer.is_number_var(&value);
        if value.has_error() || (value.has_infer() && !number) {
            return Ok(None);
        }
        let (Some(&cloned), Some(&map)) = (def.methods.get("cloned"), def.methods.get("map"))
        else {
            return Ok(None);
        };
        // the iterator over the values: its type is what the bounds of the method are about
        let (adapter, targs) = if mutable {
            (map, vec![base.clone(), value.clone()])
        } else {
            (cloned, vec![base.clone()])
        };
        let Some(sig) = env.fn_sig(adapter) else { return Ok(None) };
        let values = self.sig_ty(sig, &sig.ret, &targs);
        let shown = self.show(&item);
        if !number && let Some(problem) = self.missing_for_values(method, &values, &value) {
            let msg = format!("cannot `{name}` items of type `{shown}`: {problem}");
            self.error(name_span, msg);
            return Err(self.err(span));
        }
        if !number && !env.is_copy(&value) {
            let instead = if mutable { ".map(|item| item.clone())" } else { ".cloned()" };
            let msg = format!(
                "`{name}` needs values, but the items are `{shown}` and `{}` is not a copy type; \
                 write `{instead}` before `.{name}()`",
                self.show(&value)
            );
            self.error(name_span, msg);
            return Err(self.err(span));
        }
        let recv = self.adjust_receiver(recv, SelfKind::Value, name_span);
        // what is made up here has the receiver's span, not the call's: an editor asks for the
        // type of what is written at a place
        let at = self.espan(recv);
        if !mutable {
            let call = self.call_fn(cloned, targs, None, Some(recv), Vec::new(), at);
            return Ok(Some((call, values)));
        }
        // `cloned` is for `&T` only; `&mut T` goes through `map`
        let Some(read) = env.core_fn("value_of_mut") else { return Ok(None) };
        let read_ty = Ty::FnPtr(vec![Ty::reference(value.clone(), true)], Box::new(value.clone()));
        let read = self.alloc(ExprKind::FnRef(read, vec![value]), read_ty, at);
        if let Some((_, param)) = sig.params.get(1) {
            let param = self.sig_ty(sig, param, &targs);
            self.coerce(&param, read);
        }
        let call = ExprKind::Call { callee: Callee::Fn(map, targs), args: vec![recv, read] };
        let call = self.alloc(call, values.clone(), at);
        self.trait_calls.push(call);
        Ok(Some((call, values)))
    }

    /// `flatten` takes items that are iterators. Items that only turn into one, such as a
    /// `Vec`, are reported here with what to write, and not at what uses the result.
    fn flatten_items(
        &mut self,
        iterator: DefId,
        base: &Ty,
        name_span: Span,
        span: Span,
    ) -> Result<Option<(ExprId, Ty)>, ExprId> {
        let env = self.env;
        let trait_ref = TraitRef { trait_id: iterator, args: Vec::new() };
        let item = self.norm(&Ty::Proj(Box::new(Proj {
            self_ty: base.clone(),
            trait_ref: trait_ref.clone(),
            assoc: 0,
        })));
        // a number that has no suffix is no iterator whichever type it ends up with
        let item = self.infer.resolve(&item);
        let item = self.infer.for_display(&item);
        if item.has_error() || item.has_infer() || matches!(item, Ty::Proj(_) | Ty::Param(_)) {
            return Ok(None);
        }
        if traits::implements(env, &self.assumed, Some(env.owner_of(self.file)), &item, &trait_ref)
        {
            return Ok(None);
        }
        let turns_into_one = match &item {
            Ty::Ref(inner, _) => {
                matches!(**inner, Ty::Array(..) | Ty::Slice(..))
                    || matches!(&**inner, Ty::Adt(adt, _) if env.method(*adt, "into_iter").is_some())
            }
            Ty::Array(..) | Ty::Slice(..) => true,
            Ty::Adt(adt, _) => env.method(*adt, "into_iter").is_some(),
            _ => false,
        };
        let hint = match &item {
            _ if !turns_into_one => "",
            Ty::Adt(..) => "; write `.flat_map(|v| v.into_iter())`",
            _ => "; write `.flat_map(|v| v.iter())`",
        };
        let msg = format!(
            "`flatten` needs items that are iterators, and `{}` is not one{hint}",
            self.show(&item)
        );
        self.error(name_span, msg);
        Err(self.err(span))
    }

    /// Why `method` cannot be called on `values`, an iterator that yields `value`: the
    /// traits among its bounds that `value` lacks.
    fn missing_for_values(&mut self, method: DefId, values: &Ty, value: &Ty) -> Option<String> {
        let env = self.env;
        let viewer = env.owner_of(self.file);
        let sig = env.fn_sig(method)?;
        let mut missing = Vec::new();
        let mut other_output = false;
        for bound in &sig.bounds {
            let bound = bound.subst(std::slice::from_ref(values));
            let trait_ref = TraitRef {
                trait_id: bound.trait_ref.trait_id,
                args: bound.trait_ref.args.iter().map(|a| self.norm(a)).collect(),
            };
            let asked =
                Bound { ty: self.norm(&bound.ty), trait_ref, assoc_eq: bound.assoc_eq.clone() };
            if traits::unmet(env, &self.assumed, Some(viewer), &asked.ty, &asked.trait_ref)
                .is_some()
            {
                missing
                    .push(format!("`{}`", env.display_trait(&asked.trait_ref, &self.sig.generics)));
            } else if traits::assoc_mismatch(env, &self.assumed, Some(viewer), &asked).is_some() {
                other_output = true;
            }
        }
        let value = self.show(value);
        if !missing.is_empty() {
            Some(format!("`{value}` does not implement {}", missing.join(" and ")))
        } else {
            other_output.then(|| format!("the operator of `{value}` does not return a `{value}`"))
        }
    }

    pub(super) fn adjust_receiver(&mut self, recv: ExprId, kind: SelfKind, span: Span) -> ExprId {
        // Reduce `&&T` and deeper to a single reference level.
        let mut cur = recv;
        while let Ty::Ref(inner, _) = self.shallow(&self.ty(cur)) {
            if matches!(self.shallow(&inner), Ty::Ref(..)) {
                cur = self.deref(cur);
            } else {
                break;
            }
        }
        match (kind, self.shallow(&self.ty(cur))) {
            (SelfKind::Value, Ty::Ref(..)) => self.deref(cur),
            (SelfKind::Value, _) => cur,
            (SelfKind::Ref, Ty::Ref(..)) => cur,
            (SelfKind::Ref, _) => self.make_ref(cur, false),
            (SelfKind::RefMut, Ty::Ref(_, true)) => cur,
            (SelfKind::RefMut, Ty::Ref(_, false)) => {
                self.error(span, "cannot call a `&mut self` method through a `&` reference");
                cur
            }
            (SelfKind::RefMut, _) => {
                if self.exprs[cur as usize].kind.is_place() {
                    self.check_mutable(cur, "borrow as mutable");
                }
                self.make_ref(cur, true)
            }
        }
    }

    /// Whether `builtin_method` knows a method of this name for the type. Keep in step with it.
    pub(super) fn is_builtin_method(base: &Ty, name: &str) -> bool {
        matches!(
            (base, name),
            (_, "clone")
                | (Ty::Str | Ty::Slice(..) | Ty::Array(..), "len")
                | (Ty::Str | Ty::Slice(..), "ptr")
                | (Ty::Str, "bytes")
                | (Ty::Array(..), "as_slice" | "as_mut_slice")
                | (Ty::Ptr(_), "offset" | "add" | "read" | "write" | "is_null")
        )
    }

    pub(super) fn builtin_method(
        &mut self,
        recv: ExprId,
        base: Ty,
        name: &str,
        name_span: Span,
        args: Vec<ast::Expr>,
        span: Span,
    ) -> ExprId {
        let arg_ids: Vec<ExprId> = args.iter().map(|a| self.expr(a)).collect();
        if base.is_fat_pointer() && name != "clone" {
            let msg = format!(
                "`{}` is a pointer to a value of a type that is only known when the program runs: \
                 it has no `{name}`; the methods of the trait are called on it as they are",
                self.show(&base)
            );
            self.error(name_span, msg);
            return self.err(span);
        }
        let (builtin, n_args, ret): (Builtin, usize, Ty) = match (&base, name) {
            (_, "clone") => (Builtin::Clone, 0, base.clone()),
            (Ty::Str | Ty::Slice(..) | Ty::Array(..), "len") => (Builtin::Len, 0, Ty::USIZE),
            (Ty::Str, "ptr") => (Builtin::DataPtr, 0, Ty::ptr(Ty::U8)),
            (Ty::Slice(t, _), "ptr") => (Builtin::DataPtr, 0, Ty::Ptr(t.clone())),
            (Ty::Str, "bytes") => (Builtin::Bytes, 0, Ty::Slice(Box::new(Ty::U8), false)),
            (Ty::Array(t, _), "as_slice") => {
                (Builtin::ArrayAsSlice, 0, Ty::Slice(t.clone(), false))
            }
            (Ty::Array(t, _), "as_mut_slice") => {
                (Builtin::ArrayAsSlice, 0, Ty::Slice(t.clone(), true))
            }
            (Ty::Ptr(_), "offset") => (Builtin::PtrOffset, 1, base.clone()),
            (Ty::Ptr(_), "add") => (Builtin::PtrAdd, 1, base.clone()),
            (Ty::Ptr(t), "read") => (Builtin::PtrRead, 0, (**t).clone()),
            (Ty::Ptr(_), "write") => (Builtin::PtrWrite, 1, Ty::Unit),
            (Ty::Ptr(_), "is_null") => (Builtin::PtrIsNull, 0, Ty::Bool),
            _ => {
                let hint = match &base {
                    Ty::Adt(adt, _) => self.env.scope_of(adt.file).and_then(|s| s.methods.get(adt)),
                    other => crate::scope::prim_key(other).and_then(|key| {
                        self.env.core().and_then(|core| core.prim_methods.get(key))
                    }),
                }
                .map_or(String::new(), |table| {
                    crate::ty::did_you_mean(name, table.keys().map(String::as_str))
                });
                // a type parameter has no methods until a bound gives it some
                let hint = match (&base, self.env.method_traits(self.file, name).first()) {
                    (Ty::Param(_) | Ty::Proj(_), Some(tr)) => {
                        let tr = self.env.trait_def(*tr).map_or("?", |t| t.name.as_str());
                        format!("; add the bound `{}: {tr}`", self.show(&base))
                    }
                    _ => hint,
                };
                // a method of `Iterator` asked of a collection: iterate first
                let iterable = match &base {
                    Ty::Adt(adt, _) => {
                        self.env.method(*adt, "iter").is_some()
                            || self.env.adt(*adt).is_some_and(|a| a.hooks.as_slice.is_some())
                    }
                    Ty::Slice(..) | Ty::Array(..) => true,
                    _ => false,
                };
                let hint = if iterable
                    && self
                        .resolver
                        .core_type("Iterator")
                        .and_then(|t| self.env.trait_def(t))
                        .is_some_and(|t| t.methods.contains_key(name))
                {
                    format!("; it is a method of iterators: `.iter().{name}(..)`")
                } else {
                    hint
                };
                // what a `Vec` has, asked of an iterator (`text.split(',').len()`)
                let vec_like = matches!(
                    name,
                    "len"
                        | "is_empty"
                        | "as_slice"
                        | "iter"
                        | "get"
                        | "first"
                        | "last"
                        | "contains"
                );
                let iterator = vec_like
                    && matches!(base, Ty::Adt(..))
                    && self.resolver.core_type("Iterator").is_some_and(|trait_id| {
                        crate::traits::implements(
                            self.env,
                            &self.assumed,
                            Some(self.env.owner_of(self.file)),
                            &self.infer.resolve(&base),
                            &TraitRef { trait_id, args: Vec::new() },
                        )
                    });
                let hint = if iterator {
                    let instead = if name == "len" { "`.count()`, or " } else { "" };
                    format!("; it is an iterator: {instead}`.collect::<Vec<_>>()` keeps its items")
                } else {
                    hint
                };
                // a method of `[mut T]` asked of a read-only view
                let hint = match &base {
                    Ty::Slice(elem, false)
                        if self.env.prim_method(&Ty::Slice(elem.clone(), true), name).is_some() =>
                    {
                        format!("; `{name}` changes the elements, which needs a `[mut T]` view")
                    }
                    Ty::Adt(adt, _)
                        if self.env.adt(*adt).is_some_and(|a| {
                            a.hooks.as_slice.is_some() && a.hooks.as_mut_slice.is_none()
                        }) && self
                            .env
                            .prim_method(&Ty::Slice(Box::new(Ty::Error), true), name)
                            .is_some() =>
                    {
                        format!(
                            "; `{name}` changes the elements, which needs a type that implements `AsMutSlice`"
                        )
                    }
                    _ => hint,
                };
                let hides = self.hides_hint(&base, &base);
                let msg = format!(
                    "no method `{name}` found for type `{}`{hint}{hides}",
                    self.show(&base)
                );
                self.coded(name_span, msg, Code::NoMethod, name);
                return self.err(span);
            }
        };
        self.add_ref(name_span, Symbol::Builtin(name.to_string()));
        if arg_ids.len() != n_args {
            self.error(
                span,
                format!("`{name}` takes {n_args} argument(s) but {} were supplied", arg_ids.len()),
            );
            return self.alloc(ExprKind::Error, ret, span);
        }
        let mut call_args = Vec::new();
        let targ = match (&base, builtin) {
            (_, Builtin::Clone) => {
                self.obligations.push(Obligation::Clone(base.clone(), span));
                call_args.push(self.autoref(recv, false));
                base.clone()
            }
            (Ty::Array(t, _), Builtin::ArrayAsSlice) => {
                if name == "as_mut_slice" {
                    let array = self.strip_refs(recv);
                    if self.exprs[array as usize].kind.is_place() {
                        self.check_mutable(array, "borrow as mutable");
                    }
                }
                call_args.push(self.autoref(recv, false));
                (**t).clone()
            }
            (Ty::Ptr(t), _) => {
                call_args.push(self.strip_refs(recv));
                match builtin {
                    Builtin::PtrOffset => {
                        self.require_unchecked(span, "pointer arithmetic");
                        self.coerce(&Ty::Int(IntTy::Isize), arg_ids[0]);
                    }
                    Builtin::PtrAdd => {
                        self.require_unchecked(span, "pointer arithmetic");
                        self.coerce(&Ty::USIZE, arg_ids[0]);
                    }
                    Builtin::PtrRead => {
                        self.require_unchecked(span, "reading through a raw pointer")
                    }
                    Builtin::PtrWrite => {
                        self.require_unchecked(span, "writing through a raw pointer");
                        let pointee = (**t).clone();
                        self.coerce(&pointee, arg_ids[0]);
                    }
                    _ => {}
                }
                (**t).clone()
            }
            (Ty::Slice(t, _), _) => {
                call_args.push(self.strip_refs(recv));
                (**t).clone()
            }
            _ => {
                call_args.push(self.strip_refs(recv));
                base.clone()
            }
        };
        call_args.extend(arg_ids);
        self.alloc(
            ExprKind::Call { callee: Callee::Builtin(builtin, vec![targ]), args: call_args },
            ret,
            span,
        )
    }

    pub(super) fn field_expr(&mut self, f: &ast::FieldExpr, span: Span) -> ExprId {
        let recv = self.expr_opt(f.receiver(), span);
        let Some(name_ref) = f.name_ref() else { return self.err(span) };
        let name = name_ref.text();
        let name_span = sp(name_ref.syntax());
        let base = self.strip_refs(recv);
        let env = self.env;
        if let Ok(index) = name.parse::<usize>() {
            // `pair.0`
            let ty = self.infer.resolve(&self.ty(base));
            // a tuple struct, or a value that may be a way to one, has fields of those names
            let named = matches!(&ty, Ty::Adt(adt, _) if env.adt(*adt).is_some_and(|def| def.tuple))
                || self.derefs(&ty);
            if !named {
                return match env.tuple_elems(&ty).map(|elems| elems.get(index).cloned()) {
                    Some(Some(elem)) => {
                        self.alloc(ExprKind::Field { base, index: index as u32 }, elem, span)
                    }
                    Some(None) => {
                        let msg = format!("`{}` has no element {index}", self.show(&ty));
                        self.error(name_span, msg);
                        self.err(span)
                    }
                    None if ty.has_error() => self.err(span),
                    None if ty.has_infer() => {
                        self.error(
                            self.espan(recv),
                            "the type of this value must be known here; add a type annotation",
                        );
                        self.err(span)
                    }
                    None => {
                        let msg = format!(
                            "`{}` is not a tuple: it has no element {index}",
                            self.show(&ty)
                        );
                        self.error(name_span, msg);
                        self.err(span)
                    }
                };
            }
        }
        // the fields of what a type that implements `Deref` gives access to, as a `Box`
        // does, are reached through it
        let mut base = base;
        let mut steps = 0;
        while steps < MAX_AUTO_DEREF {
            let ty = self.shallow(&self.ty(base));
            // not for the type's own field, where that can be named
            let own = matches!(&ty, Ty::Adt(adt, _) if env.adt(*adt).is_some_and(|def| {
                def.struct_fields().iter().any(|f| f.name == name && (f.is_pub || def.package == self.scope.path))
            }));
            if own || !self.derefs(&ty) {
                break;
            }
            let value = self.deref_through(base);
            base = self.strip_refs(value);
            steps += 1;
        }
        // a tuple behind a `Box`
        let reached = self.shallow(&self.ty(base));
        if let Ok(index) = name.parse::<usize>()
            && let Some(elem) = env.tuple_elems(&reached).and_then(|elems| elems.get(index))
        {
            return self.alloc(ExprKind::Field { base, index: index as u32 }, elem.clone(), span);
        }
        match reached {
            Ty::Adt(adt, targs) => {
                let Some(def) = env.adt(adt) else { return self.err(span) };
                if let AdtKind::Struct(fields) = &def.kind
                    && let Some(index) = fields.iter().position(|d| d.name == name)
                {
                    if !fields[index].is_pub && def.package != self.scope.path {
                        self.coded(
                            name_span,
                            format!("field `{name}` of `{}` is private", def.name),
                            Code::Private,
                            &name,
                        );
                    }
                    let ty = fields[index].ty.subst(&targs);
                    self.refs.push(PendingRef {
                        span: name_span,
                        target: RefTarget::Field(adt, None, index as u32, ty.clone()),
                        decl: false,
                    });
                    return self.alloc(ExprKind::Field { base, index: index as u32 }, ty, span);
                }
                let hint = if let Some(hint) =
                    self.constant_not_field(&Ty::Adt(adt, targs.clone()), &name)
                {
                    hint
                } else if env.method(adt, &name).is_some() {
                    format!("; `{name}` is a method, call it with `.{name}()`")
                } else {
                    crate::ty::did_you_mean(
                        &name,
                        def.struct_fields().iter().map(|f| f.name.as_str()),
                    )
                };
                self.error(name_span, format!("no field `{name}` on type `{}`{hint}", def.name));
                self.err(span)
            }
            Ty::Error => self.err(span),
            Ty::Infer(_) => {
                self.error(
                    self.espan(recv),
                    "the type of this value must be known here; add a type annotation",
                );
                self.err(span)
            }
            other => {
                let hint = self.constant_not_field(&other, &name).unwrap_or_default();
                let hides = self.hides_hint(&other, &other);
                let msg = format!("no field `{name}` on type `{}`{hint}{hides}", self.show(&other));
                self.error(name_span, msg);
                self.err(span)
            }
        }
    }

    /// `base[start..end]`
    /// What is indexed when `id` is: the value itself, or, when its type has no elements
    /// of its own and implements `Deref`, the value it gives access to. A `Box<Vec<T>>`
    /// and the guard of a `Mutex<Vec<T>>` are indexed as the `Vec`.
    pub(super) fn indexed(&mut self, mut id: ExprId) -> ExprId {
        for _ in 0..MAX_AUTO_DEREF {
            let mut ty = self.shallow(&self.ty(id));
            while let Ty::Ref(inner, _) = &ty {
                ty = self.shallow(inner);
            }
            let own = match &ty {
                Ty::Adt(adt, _) => {
                    self.env
                        .adt(*adt)
                        .is_some_and(|d| d.hooks.as_slice.is_some() || d.hooks.as_str.is_some())
                        || self.has_trait_method(&ty, "index")
                }
                Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_) => {
                    !self.bound_methods(&ty, "index").is_empty()
                }
                _ => true,
            };
            if own || !self.derefs(&ty) {
                break;
            }
            id = self.deref_through(id);
        }
        id
    }

    pub(super) fn sub_slice(
        &mut self,
        i: &ast::IndexExpr,
        range: &ast::RangeExpr,
        span: Span,
    ) -> ExprId {
        let base = self.expr_opt(i.base(), span);
        let base = self.indexed(base);
        let bound = |this: &mut Self, e: Option<ast::Expr>| {
            e.map(|e| {
                let id = this.expr(&e);
                this.coerce(&Ty::USIZE, id);
                id
            })
        };
        let (start, end) = (bound(self, range.start()), bound(self, range.end()));
        let inclusive = range.is_inclusive();
        if inclusive && end.is_none() {
            self.error(span, "a range with `..=` needs an end");
        }
        let mut bty = self.shallow(&self.ty(base));
        while let Ty::Ref(inner, _) = &bty {
            bty = self.shallow(inner);
        }
        let (view, ty) = match bty {
            Ty::Str => (self.strip_refs(base), Ty::Str),
            Ty::Error => return self.err(span),
            other => match self.slice_view(base) {
                Some((view, _)) => (view, self.ty(view)),
                None => {
                    // a type that views itself as a `str` is sliced as one
                    let as_str = match &other {
                        Ty::Adt(adt, targs) => {
                            self.env.as_str_method(*adt).map(|m| (m, targs.clone()))
                        }
                        _ => None,
                    };
                    let Some((as_str, targs)) = as_str else {
                        let msg = format!("type `{}` cannot be sliced", self.show(&self.ty(base)));
                        self.error(self.espan(base), msg);
                        return self.err(span);
                    };
                    let r = self.autoref(base, false);
                    let view = self.alloc(
                        ExprKind::Call { callee: Callee::Fn(as_str, targs), args: vec![r] },
                        Ty::Str,
                        self.espan(base),
                    );
                    (view, Ty::Str)
                }
            },
        };
        self.alloc(ExprKind::SubSlice { base: view, start, end, inclusive }, ty, span)
    }

    pub(super) fn index_expr(&mut self, i: &ast::IndexExpr, span: Span) -> ExprId {
        if let Some(ast::Expr::Range(range)) = i.index() {
            return self.sub_slice(i, &range, span);
        }
        let base = self.expr_opt(i.base(), span);
        let base = self.indexed(base);
        let index = self.expr_opt(i.index(), span);
        let mut bty = self.shallow(&self.ty(base));
        while let Ty::Ref(inner, _) = &bty {
            bty = self.shallow(inner);
        }
        match bty {
            Ty::Array(elem, _) => {
                self.coerce(&Ty::USIZE, index);
                let place = self.strip_refs(base);
                self.alloc(ExprKind::Index { base: place, index }, *elem, span)
            }
            Ty::Error => self.err(span),
            _ => match self.slice_view(base) {
                Some((slice, elem)) => {
                    self.coerce(&Ty::USIZE, index);
                    self.alloc(ExprKind::Index { base: slice, index }, elem, span)
                }
                // a type of its own says what its elements are with `Index`
                None if matches!(bty, Ty::Adt(..) | Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_)) => {
                    let reference = self.autoref(base, false);
                    let call =
                        self.op_call(("Index", "index"), bty, vec![reference, index], true, span);
                    let element = self.deref(call);
                    self.exprs[element as usize].span = span;
                    self.index_calls
                        .insert(element, (call, reference, base, ("IndexMut", "index_mut")));
                    element
                }
                None => {
                    let msg = format!("type `{}` cannot be indexed", self.show(&self.ty(base)));
                    self.error(self.espan(base), msg);
                    self.err(span)
                }
            },
        }
    }

    pub(super) fn try_expr(&mut self, t: &ast::TryExpr, span: Span) -> ExprId {
        let inner = self.expr_opt(t.expr(), span);
        if self.in_defer > 0 {
            self.error(span, "`?` is not allowed inside `defer`");
        }
        let env = self.env;
        let result = env.core_type("Result");
        let option = env.core_type("Option");
        let ity = self.shallow(&self.ty(inner));
        let ret = self.shallow(&self.ret_ty);
        let qspan = t.question().map_or(span, |q| crate::item_tree::span(q.text_range()));
        match &ity {
            Ty::Adt(id, args) if Some(*id) == result && args.len() == 2 => {
                let (ok, err) = (args[0].clone(), args[1].clone());
                let fret = match &ret {
                    Ty::Adt(rid, rargs) if Some(*rid) == result && rargs.len() == 2 => {
                        rargs[1].clone()
                    }
                    Ty::Error => Ty::Error,
                    _ => {
                        self.error(
                            qspan,
                            "`?` on a `Result` can only be used in a function that returns `Result`",
                        );
                        return self.alloc(ExprKind::Error, ok, span);
                    }
                };
                let e = self.infer.resolve(&err);
                let f = self.infer.resolve(&fret);
                let mut wrap = None;
                let distinct =
                    !e.has_infer() && !f.has_infer() && e != f && !e.is_error() && !f.is_error();
                if distinct {
                    let mut candidates = Vec::new();
                    if let Ty::Adt(fid, fargs) = &f
                        && let Some(def) = env.adt(*fid)
                    {
                        for (i, v) in def.variants().iter().enumerate() {
                            if v.fields.len() == 1 && v.fields[0].ty.subst(fargs) == e {
                                candidates.push(i as u32);
                            }
                        }
                        if candidates.len() == 1 {
                            wrap = Some((*fid, fargs.clone(), candidates[0]));
                        }
                    }
                    if wrap.is_none() {
                        let reason = if candidates.len() > 1 {
                            "more than one variant holds that error type"
                        } else {
                            "no variant of the function's error type holds it"
                        };
                        let msg = format!(
                            "`?` cannot convert `{}` into `{}`: {reason}; use `.map_err(..)`",
                            self.show(&e),
                            self.show(&f)
                        );
                        self.error(qspan, msg);
                    }
                } else if !self.infer.unify(&err, &fret) {
                    let msg =
                        format!("`?` cannot convert `{}` into `{}`", self.show(&e), self.show(&f));
                    self.error(qspan, msg);
                }
                self.alloc(ExprKind::Try { expr: inner, is_option: false, wrap }, ok, span)
            }
            Ty::Adt(id, args) if Some(*id) == option && args.len() == 1 => {
                let some = args[0].clone();
                if !matches!(&ret, Ty::Adt(rid, _) if Some(*rid) == option) && !ret.is_error() {
                    self.error(
                        qspan,
                        "`?` on an `Option` can only be used in a function that returns `Option`",
                    );
                }
                self.alloc(ExprKind::Try { expr: inner, is_option: true, wrap: None }, some, span)
            }
            Ty::Error => self.err(span),
            other => {
                let msg = format!(
                    "`?` can only be applied to `Result` or `Option`, found `{}`",
                    self.show(other)
                );
                self.error(qspan, msg);
                self.err(span)
            }
        }
    }
}
