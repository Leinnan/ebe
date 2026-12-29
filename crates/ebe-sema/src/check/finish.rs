use super::*;

impl<'a> Checker<'a> {
    // --- function ---------------------------------------------------------------------------

    pub(super) fn check_fn(
        mut self,
        f: &ast::Fn,
        body: &ast::BlockExpr,
    ) -> (Vec<Body>, Vec<Diagnostic>, Vec<IdeRef>) {
        self.scopes.push(HashMap::new());
        let fn_span = sp(f.syntax());
        let name_span = f.name().map_or(fn_span, |n| sp(n.syntax()));
        let mut spans: Vec<Span> = Vec::new();
        if let Some(list) = f.param_list() {
            if let Some(s) = list.self_param()
                && self.sig.self_kind.is_some()
            {
                spans.push(sp(s.syntax()));
            }
            spans.extend(list.params().filter_map(|p| p.name()).map(|n| sp(n.syntax())));
        }
        let sig = self.sig;
        // `mut self`: a `self` taken by value is changed only when it says so, as any other
        // parameter
        let mut_self = f
            .param_list()
            .and_then(|list| list.self_param())
            .is_some_and(|s| !s.is_ref() && s.is_mut());
        for (i, (name, ty)) in sig.params.iter().enumerate() {
            let span = spans.get(i).copied().unwrap_or(name_span);
            let mutable = sig.param_mut.get(i).copied().unwrap_or(false)
                || (i == 0 && sig.self_kind == Some(SelfKind::Value) && mut_self);
            if name != "_" && sig.params[..i].iter().any(|(earlier, _)| earlier == name) {
                self.error(span, format!("parameter `{name}` is declared more than once"));
            }
            let id = self.declare(name, ty.clone(), mutable, span);
            self.params.push(id);
        }
        let ret_span = f.ret_type().map_or(name_span, |t| sp(t.syntax()));
        self.hide_result();
        let ret = self.ret_ty.clone();
        // the result is what the value of the body is expected to be: branches of
        // different types meet in a pointer to a `dyn` value, and a constructor makes one
        if ret.has_dyn() {
            self.tail_hint = Some(ret.clone());
            if ret.is_fat_pointer()
                || matches!(&ret, Ty::Adt(_, args) if matches!(args.as_slice(), [Ty::Dyn(_)]))
            {
                self.branch_target = Some(ret.clone());
            }
        }
        let root = self.block(body);
        self.branch_target = None;
        if self.shallow(&self.ty(root)) != Ty::Never {
            // Point a mismatch at the tail expression or the closing brace.
            let tail_span = body
                .tail_expr()
                .map(|e| sp(e.syntax()))
                .or_else(|| body.r_brace().map(|t| span(t.text_range())))
                .unwrap_or(fn_span);
            self.coerce_ret(root, Some(tail_span));
        }
        self.require_hidden(ret_span);
        self.ret_span = ret_span;
        self.finish(root, fn_span)
    }

    /// Check the value a static starts as, as the body of a function that returns it.
    pub(super) fn check_static(
        mut self,
        value: &ast::Expr,
        sig: &crate::scope::StaticSig,
        span: Span,
    ) -> (Vec<Body>, Vec<Diagnostic>, Vec<IdeRef>) {
        self.scopes.push(HashMap::new());
        let root = self.expr_expecting(value, Some(&sig.ty));
        if self.shallow(&self.ty(root)) != Ty::Never {
            self.coerce(&sig.ty, root);
        }
        // every thread uses the one value at once, unless each has its own
        if !sig.thread_local
            && let Some(trait_ref) = self.env.marker_ref(Marker::Sync)
        {
            let bound = Bound { ty: sig.ty.clone(), trait_ref, assoc_eq: Vec::new() };
            let origin = BoundOrigin::Text(format!(
                ", which a static has to be: every thread can use `{}` at once. Mark it \
                 `#[thread_local]` to give every thread a value of its own",
                sig.name
            ));
            self.obligations.push(Obligation::Bound { bound, span: sig.ty_span, origin });
        }
        self.finish(root, span)
    }

    pub(super) fn check_const(
        mut self,
        value: &ast::Expr,
        ty: &Ty,
        span: Span,
    ) -> (Vec<Body>, Vec<Diagnostic>, Vec<IdeRef>) {
        self.scopes.push(HashMap::new());
        self.in_const += 1;
        let root = self.expr_expecting(value, Some(ty));
        if self.shallow(&self.ty(root)) != Ty::Never {
            self.coerce(ty, root);
        }
        self.finish(root, span)
    }

    /// Why a SIMD operation cannot work on these types, if it cannot.
    fn simd_problem(&self, op: SimdOp, v: &Ty, r: &Ty) -> Option<String> {
        let lane = |t: &Ty| -> Result<Option<Ty>, String> {
            match t {
                Ty::Error | Ty::Never => Ok(None),
                Ty::Adt(id, _) => match self.env.adt(*id).and_then(|a| a.simd_lane()) {
                    Some(lane) => Ok(Some(lane.clone())),
                    None => Err(format!(
                        "`{}` works on `#[simd]` structs, not on a `{}`",
                        op.name(),
                        self.show(t)
                    )),
                },
                _ => Err(format!(
                    "`{}` works on `#[simd]` structs, not on a `{}`",
                    op.name(),
                    self.show(t)
                )),
            }
        };
        let is_int = |t: &Ty| matches!(t, Ty::Int(_));
        let vl = match lane(v) {
            Ok(Some(l)) => l,
            Ok(None) => return None,
            Err(e) => return Some(e),
        };
        match op.lanes() {
            SimdLanes::Float if is_int(&vl) => {
                return Some(format!(
                    "`{}` works on lanes of `f32`, not of `{}`",
                    op.name(),
                    self.show(&vl)
                ));
            }
            SimdLanes::Int if !is_int(&vl) => {
                return Some(format!(
                    "`{}` works on lanes of integers, not of `{}`",
                    op.name(),
                    self.show(&vl)
                ));
            }
            _ => {}
        }
        if !op.two_types() {
            return None;
        }
        let rl = match lane(r) {
            Ok(Some(l)) => l,
            Ok(None) => return None,
            Err(e) => return Some(e),
        };
        if (op.is_comparison() || op == SimdOp::Select) && !is_int(&rl) {
            let what = if op == SimdOp::Select { "takes" } else { "gives" };
            return Some(format!(
                "`{}` {what} a mask with lanes of integers, not of `{}`",
                op.name(),
                self.show(&rl)
            ));
        }
        None
    }

    pub(super) fn finish(
        mut self,
        root: ExprId,
        fn_span: Span,
    ) -> (Vec<Body>, Vec<Diagnostic>, Vec<IdeRef>) {
        // the defaults of literals are a last resort; with them, the bounds may say more
        self.solve_goals();
        self.infer.apply_defaults();
        self.solve_goals();
        let (reported, handled) = self.report_unknown();
        let env = self.env;

        for ob in std::mem::take(&mut self.obligations) {
            match ob {
                Obligation::Numeric(t, span) => {
                    let t = self.infer.resolve(&t);
                    if !matches!(t, Ty::Int(_) | Ty::Float(_) | Ty::Error | Ty::Never) {
                        let msg =
                            format!("arithmetic is not supported for type `{}`", self.show(&t));
                        self.error(span, msg);
                    }
                }
                Obligation::Integer(t, span) => {
                    let t = self.infer.resolve(&t);
                    if !matches!(t, Ty::Int(_) | Ty::Error | Ty::Never) {
                        let msg = format!("expected an integer, found `{}`", self.show(&t));
                        self.error(span, msg);
                    }
                }
                Obligation::Int(op, t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(wanted) = op.problem(&t) {
                        let msg = format!(
                            "`{}` works on {wanted}, not on a `{}`",
                            op.name(),
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Simd(op, v, r, span) => {
                    let v = self.infer.resolve(&v);
                    let r = self.infer.resolve(&r);
                    if let Some(msg) = self.simd_problem(op, &v, &r) {
                        self.error(span, msg);
                    }
                }
                Obligation::Atomic(op, t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(wanted) = op.problem(&t) {
                        let msg = format!(
                            "`{}` works on {wanted}, not on a `{}`",
                            op.name(),
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Ordered(t, span) => {
                    let t = self.infer.resolve(&t);
                    // values order structurally, like they compare with `==`; an address has
                    // no order worth relying on
                    if env.ord_blocker(&t).is_some() {
                        let msg = format!(
                            "ordering comparison is not supported for type `{}`",
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Compare(t, span) => {
                    let t = self.infer.resolve(&t);
                    // most comparisons are of numbers and text: nothing to look for there
                    let plain =
                        matches!(t, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str);
                    if !plain && let Some(held) = env.dyn_inside(&t, false) {
                        let msg = format!(
                            "cannot compare values of type `{}`: they hold a `{}`, a value of a \
                             type that is only known when the program runs",
                            self.show(&t),
                            self.show(&held)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::IntOrBool(t, span) => {
                    let t = self.infer.resolve(&t);
                    if !matches!(t, Ty::Int(_) | Ty::Bool | Ty::Error | Ty::Never) {
                        let msg = format!(
                            "this operator needs an integer or `bool`, found `{}`",
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Neg(t, span) => {
                    let t = self.infer.resolve(&t);
                    let ok = match &t {
                        Ty::Int(i) => i.signed(),
                        Ty::Float(_) | Ty::Error | Ty::Never => true,
                        _ => false,
                    };
                    if !ok {
                        let msg = format!("cannot negate a value of type `{}`", self.show(&t));
                        self.error(span, msg);
                    }
                }
                Obligation::Cast { from, to, span, unchecked } => {
                    let from = self.infer.resolve(&from);
                    let to = self.infer.resolve(&to);
                    let ok = match (&from, &to) {
                        (Ty::Error, _) | (_, Ty::Error) | (Ty::Never, _) => true,
                        // A pointer to a `dyn` value is two words: `as` neither makes the
                        // second one up nor turns the pair into a number.
                        _ if to.is_fat_pointer() => match (&from, &to) {
                            (Ty::Ref(a, _) | Ty::Ptr(a), Ty::Ptr(b)) => a == b,
                            _ => false,
                        },
                        _ if from.is_fat_pointer() => matches!(to, Ty::Ptr(_)),
                        (Ty::Int(_) | Ty::Float(_), Ty::Int(_) | Ty::Float(_)) => true,
                        (Ty::Bool | Ty::Char, Ty::Int(_)) => true,
                        (Ty::Int(IntTy::U8), Ty::Char) => true,
                        (Ty::Int(_), Ty::Ptr(_)) | (Ty::Ptr(_), Ty::Int(_)) => true,
                        (Ty::Ptr(_) | Ty::Ref(..), Ty::Ptr(_)) => true,
                        (Ty::FnPtr(..), Ty::Int(_) | Ty::Ptr(_)) => true,
                        // calling what comes out is only as safe as the pointer was
                        (Ty::Ptr(_), Ty::FnPtr(..)) => unchecked,
                        // a plain enum casts to the number of its variant
                        (Ty::Adt(id, _), Ty::Int(_)) => {
                            env.adt(*id).is_some_and(|a| a.is_plain_enum())
                        }
                        _ => from == to,
                    };
                    if !ok {
                        let msg =
                            format!("cannot cast `{}` to `{}`", self.show(&from), self.show(&to));
                        self.error(span, msg);
                    }
                }
                Obligation::IterCopy(t, span) => {
                    let t = self.infer.resolve(&t);
                    if !env.is_copy(&t) && !t.has_error() {
                        let msg = format!(
                            "cannot iterate by value over elements of non-copy type `{}`; \
                             iterate by reference with `for x in &...`",
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::RepeatCopy(t, span) => {
                    let t = self.infer.resolve(&t);
                    if !env.is_copy(&t) && !t.has_error() {
                        let msg = format!(
                            "cannot repeat a value of non-copy type `{}`; `[value; N]` copies \
                             the value",
                            self.show(&t)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Precision(t, span, exp) => {
                    let t = self.infer.resolve(&t);
                    if !matches!(t, Ty::Float(_) | Ty::Error | Ty::Never) {
                        let what = if exp {
                            "scientific notation, `{:e}`,"
                        } else {
                            "a precision such as `{:.2}`"
                        };
                        let msg = format!("{what} needs a float, found `{}`", self.show(&t));
                        self.error(span, msg);
                    }
                }
                Obligation::Clone(t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(held) = env.dyn_inside(&t, true) {
                        let msg = format!(
                            "cannot clone a value of type `{}`: it holds a `{}`, a value of a type \
                             that is only known when the program runs",
                            self.show(&t),
                            self.show(&held)
                        );
                        self.error(span, msg);
                    } else if let Some(blocker) = env.clone_blocker(&t) {
                        let msg = format!(
                            "cannot clone a value of type `{}`: {}",
                            self.show(&t),
                            crate::scope::clone_blocker_reason(env, blocker)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Hash(t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(held) = env.dyn_inside(&t, false) {
                        let msg = format!(
                            "cannot hash a value of type `{}`: it holds a `{}`, a value of a type \
                             that is only known when the program runs",
                            self.show(&t),
                            self.show(&held)
                        );
                        self.error(span, msg);
                    } else if let Some(blocker) = env.hash_blocker(&t) {
                        let msg = format!(
                            "cannot hash a value of type `{}`: {}",
                            self.show(&t),
                            crate::scope::hash_blocker_reason(env, blocker)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Reflect(t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(blocker) = env.reflect_blocker(&t) {
                        let msg = format!(
                            "cannot describe the type `{}`: {}",
                            self.show(&t),
                            crate::scope::reflect_blocker_reason(env, blocker)
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Schema(t, span) => {
                    let t = self.infer.resolve(&t);
                    if let Some(blocker) = env.reflect_blocker(&t) {
                        let msg = format!(
                            "cannot build an OpenAPI schema for `{}`: {}",
                            self.show(&t),
                            crate::scope::reflect_blocker_reason(env, blocker)
                        );
                        self.error(span, msg);
                    } else if let Some(reason) = crate::schema_check::schema_blocker(
                        &t,
                        env,
                        &std::collections::BTreeMap::new(),
                    ) {
                        self.error(
                            span,
                            format!(
                                "cannot build an OpenAPI schema for `{}`: {reason}",
                                self.show(&t)
                            ),
                        );
                    }
                }
                Obligation::Bound { bound, span, origin } => {
                    let ty = self.infer.resolve(&bound.ty);
                    let tr = TraitRef {
                        trait_id: bound.trait_ref.trait_id,
                        args: bound.trait_ref.args.iter().map(|a| self.infer.resolve(a)).collect(),
                    };
                    if ty.has_infer() || tr.args.iter().any(Ty::has_infer) {
                        continue; // reported above, when it matters what the missing type is
                    }
                    let viewer = env.owner_of(self.file);
                    let ty = traits::normalize(env, &self.assumed, Some(viewer), &ty);
                    let tr = TraitRef {
                        trait_id: tr.trait_id,
                        args: tr
                            .args
                            .iter()
                            .map(|a| traits::normalize(env, &self.assumed, Some(viewer), a))
                            .collect(),
                    };
                    let viewer = env.owner_of(self.file);
                    if let Some(failed) = traits::unmet(env, &self.assumed, Some(viewer), &ty, &tr)
                    {
                        let origin = origin.format(env);
                        let msg = self.not_implemented(&ty, &tr, &failed, &origin);
                        self.error(span, msg);
                        continue;
                    }
                    let asked = Bound {
                        ty,
                        trait_ref: tr,
                        assoc_eq: bound
                            .assoc_eq
                            .iter()
                            .map(|(i, t)| (*i, self.infer.resolve(t)))
                            .collect(),
                    };
                    if let Some((index, found, wanted)) =
                        traits::assoc_mismatch(env, &self.assumed, Some(viewer), &asked)
                    {
                        let origin = origin.format(env);
                        let name = env
                            .trait_def(asked.trait_ref.trait_id)
                            .and_then(|t| t.assoc_types.get(index as usize))
                            .map_or("?", String::as_str);
                        let msg = format!(
                            "`{}` implements `{}` with `{name} = {}`, not `{name} = {}`{origin}",
                            self.show(&asked.ty),
                            env.display_trait(&asked.trait_ref, &self.sig.generics),
                            self.show(&found),
                            self.show(&wanted),
                        );
                        self.error(span, msg);
                    }
                }
                Obligation::Variadic(t, span) => {
                    let t = self.infer.resolve(&t);
                    let problem = match &t {
                        Ty::Int(i) if i.bits() < 32 => Some(format!(
                            "`{}` is narrower than C's `int`: convert it with `as i32`",
                            i.name()
                        )),
                        Ty::Int(_)
                        | Ty::Float(_)
                        | Ty::Ptr(_)
                        | Ty::Ref(..)
                        | Ty::FnPtr(..)
                        | Ty::Error
                        | Ty::Never => None,
                        other => Some(format!("`{}` cannot be passed there", self.show(other))),
                    };
                    if let Some(problem) = problem {
                        self.error(
                            span,
                            format!(
                                "the extra arguments of a C function must be integers of 32 bits or \
                                 more, floats, or pointers: {problem}"
                            ),
                        );
                    }
                }
                Obligation::FloatRange(t, span) => {
                    if let Ty::Float(FloatTy::F32) = self.infer.resolve(&t) {
                        self.error(span, "literal out of range for `f32`");
                    }
                }
                Obligation::LitRange(value, t, span) => {
                    if let Ty::Int(int) = self.infer.resolve(&t) {
                        let (min, max) = int.range();
                        if value < min || value > max {
                            self.error(span, format!("literal out of range for `{}`", int.name()));
                        }
                    }
                }
            }
        }

        let hidden = self.hidden_types(self.ret_span);

        // Resolve every type; inference variables that were never constrained become `()`.
        let infer = std::mem::take(&mut self.infer);
        let viewer = env.owner_of(self.file);
        let assumed = std::mem::take(&mut self.assumed);
        let saw_proj = self.saw_proj;
        let zonk = |ty: &Ty| -> Ty {
            let ty = infer.resolve_or_unit(ty);
            // an associated type of a type that only became known later
            if saw_proj && ty.has_proj() {
                traits::normalize(env, &assumed, Some(viewer), &ty)
            } else {
                ty
            }
        };
        // The type parameters that may stand for a `dyn` type here. In the body a trait gives
        // a method, `Self` is not one of them: the body is only ever used for types that
        // implement the trait, never for the trait's own `dyn` type.
        let unsized_here: Vec<u32> = self
            .sig
            .maybe_unsized
            .iter()
            .copied()
            .filter(|i| !(*i == 0 && self.sig.trait_decl.is_some()))
            .collect();
        let unsized_here = &unsized_here;
        // `P::Target` where the trait says `type Target: ?Sized;`
        let open_ended = |t: &Ty| matches!(t, Ty::Proj(p) if env.trait_def(p.trait_ref.trait_id).is_some_and(|tr| tr.assoc_unsized.contains(&p.assoc)));
        let params = &self.params;
        for (index, local) in self.locals.iter_mut().enumerate() {
            let resolved = infer.resolve(&local.ty);
            if resolved.has_infer() {
                let mut vars = Vec::new();
                resolved.walk(&mut |t| {
                    if let Ty::Infer(v) = t {
                        vars.push(*v);
                    }
                });
                if !vars.iter().all(|v| reported.contains(v)) {
                    self.diags.push(Diagnostic::error(
                        local.span,
                        format!("cannot infer the type of `{}`; add a type annotation", local.name),
                    ));
                }
                local.ty = zonk(&resolved);
            } else if saw_proj && resolved.has_proj() {
                local.ty = traits::normalize(env, &assumed, Some(viewer), &resolved);
            } else {
                local.ty = resolved;
            }
            // a value of a type that may be a `dyn` type cannot be held: it has no size
            if matches!(local.ty, Ty::Dyn(_)) && local.span != (0, 0) {
                self.diags.push(Diagnostic::error(
                    local.span,
                    format!(
                        "`{}` would be a value of type `{}`, which has no size of its own; keep \
                         it behind a pointer",
                        local.name,
                        env.display(&local.ty, &self.sig.generics)
                    ),
                ));
            }
            // a parameter of such a type is reported with the signature
            let is_param = params.contains(&(index as LocalId));
            if (matches!(&local.ty, Ty::Param(i) if unsized_here.contains(i))
                || open_ended(&local.ty))
                && local.span != (0, 0)
                && !is_param
            {
                self.diags.push(Diagnostic::error(
                    local.span,
                    format!(
                        "`{}` would be a value of type `{}`, which may be a `dyn` type and so has \
                         no size of its own; keep it behind a pointer",
                        local.name,
                        env.display(&local.ty, &self.sig.generics)
                    ),
                ));
            }
        }
        // whether the type a trait's method is called for was left open, and whether the
        // arguments of the trait were; and the type as a message shows it, which has `_`
        // for what is unknown, not the `()` that stands for it from here on
        let unknown: Vec<(bool, bool, String)> = self
            .trait_calls
            .iter()
            .map(|id| match &self.exprs[*id as usize].kind {
                ExprKind::Call { callee: Callee::Fn(id, targs), .. }
                | ExprKind::FnRef(id, targs) => {
                    let arity =
                        env.fn_sig(*id).map_or(1, |s| s.impl_arity as usize).min(targs.len());
                    let open = |t: &Ty| infer.resolve(t).has_infer();
                    let shown = targs.first().map_or_else(String::new, |t| {
                        env.display(&infer.resolve(t), &self.sig.generics)
                    });
                    (
                        targs.first().is_some_and(open),
                        targs[1.min(arity)..arity].iter().any(open),
                        shown,
                    )
                }
                _ => (false, false, String::new()),
            })
            .collect();
        for e in &mut self.exprs {
            e.ty = zonk(&e.ty);
            match &mut e.kind {
                ExprKind::Call {
                    callee: Callee::Fn(_, targs) | Callee::Builtin(_, targs), ..
                }
                | ExprKind::FnRef(_, targs)
                | ExprKind::GenericConst(_, targs)
                | ExprKind::VariantCtor { targs, .. }
                | ExprKind::Adt { targs, .. }
                | ExprKind::AdtUpdate { targs, .. }
                | ExprKind::Try { wrap: Some((_, targs, _)), .. } => {
                    for t in targs.iter_mut() {
                        *t = zonk(t);
                    }
                }
                _ => {}
            }
            // A type without a size of its own, a `dyn` type or a type parameter that may
            // be one, can only be the argument of a type parameter marked `?Sized`.
            let sizeless = |t: &Ty| {
                matches!(t, Ty::Dyn(_))
                    || matches!(t, Ty::Param(i) if unsized_here.contains(i))
                    || open_ended(t)
            };
            let (targs, allowed, what): (&[Ty], &[u32], String) = match &e.kind {
                ExprKind::Call { callee: Callee::Fn(id, targs), .. }
                | ExprKind::FnRef(id, targs)
                    if targs.iter().any(sizeless) =>
                {
                    match env.fn_sig(*id) {
                        Some(sig) => (targs, &sig.maybe_unsized, format!("`{}`", sig.name)),
                        None => continue,
                    }
                }
                ExprKind::Adt { adt, targs, .. }
                | ExprKind::AdtUpdate { adt, targs, .. }
                | ExprKind::VariantCtor { adt, targs, .. }
                    if targs.iter().any(sizeless) =>
                {
                    match env.adt(*adt) {
                        Some(def) => (targs, &def.maybe_unsized, format!("`{}`", def.name)),
                        None => continue,
                    }
                }
                ExprKind::Call {
                    callee: Callee::Builtin(Builtin::SizeOf | Builtin::AlignOf, targs),
                    ..
                } if targs.iter().any(sizeless) => (targs, &[], "the size of a type".to_string()),
                _ => continue,
            };
            if let Some((_, bad)) = targs
                .iter()
                .enumerate()
                .find(|(i, t)| sizeless(t) && !allowed.contains(&(*i as u32)))
            {
                self.diags.push(Diagnostic::error(
                    e.span,
                    format!(
                        "`{}` has no size of its own and cannot be used for {what} here: only a \
                         type parameter marked `?Sized` takes such a type",
                        env.display(bad, &self.sig.generics)
                    ),
                ));
            }
        }
        // A call of a method as its trait declares it: now that the type is known, it is
        // the method of that type's impl, the trait's own body, or, for a type parameter,
        // something an instance of this function settles.
        for (call, (unknown, unknown_args, shown)) in
            std::mem::take(&mut self.trait_calls).into_iter().zip(unknown)
        {
            let e = &mut self.exprs[call as usize];
            let (id, targs, is_call) = match &mut e.kind {
                ExprKind::Call { callee: Callee::Fn(id, targs), .. } => (id, targs, true),
                ExprKind::FnRef(id, targs) => (id, targs, false),
                _ => continue,
            };
            let Some(sig) = env.fn_sig(*id) else { continue };
            let Some(trait_id) = sig.trait_decl else { continue };
            let tr = TraitRef {
                trait_id,
                args: targs[1..(sig.impl_arity as usize).min(targs.len())].to_vec(),
            };
            let trait_name = env.display_trait(&tr, &self.sig.generics);
            let trait_name = trait_name.as_str();
            match traits::select_method(env, &assumed, Some(viewer), sig, targs) {
                Method::Found(method, method_targs) => {
                    // an impl is for the type; what it asks of its own type parameters
                    // has to hold as well
                    if let Some(failed) = traits::unmet(env, &assumed, Some(viewer), &targs[0], &tr)
                        && !handled.contains(&call)
                    {
                        let needs = env.display_trait(&failed.trait_ref, &self.sig.generics);
                        let gave_up = traits::gave_up();
                        self.diags.push(Diagnostic::error(
                            e.span,
                            if gave_up {
                                traits::gave_up_message(&shown, trait_name)
                            } else {
                                format!(
                                    "`{shown}` does not implement `{trait_name}`: `{}` does not \
                                 implement `{needs}`",
                                    env.display(&failed.ty, &self.sig.generics)
                                )
                            },
                        ));
                    }
                    *id = method;
                    *targs = method_targs;
                }
                // settled when the function is instantiated, or, for what the compiler
                // derives for a type, when the call is compiled
                Method::Later | Method::Derived(_) | Method::Dynamic if is_call => {
                    let (id, targs) = (*id, std::mem::take(targs));
                    if let ExprKind::Call { callee, .. } = &mut e.kind {
                        *callee = Callee::TraitFn(id, targs);
                    }
                }
                Method::Derived(_) => {
                    self.diags.push(Diagnostic::error(
                        e.span,
                        format!(
                            "`{trait_name}` is derived for `{shown}`: there is no function to use \
                             as a value; wrap the call in a closure, as in `|x| x.{}(..)`",
                            sig.name
                        ),
                    ));
                }
                Method::Later | Method::Dynamic => {
                    self.diags.push(Diagnostic::error(
                        e.span,
                        format!(
                            "a method of `{trait_name}` cannot be used as a value for a type \
                             parameter or a `dyn` type; wrap the call in a closure, as in `|x| x.{}()`",
                            sig.name
                        ),
                    ));
                }
                Method::Missing if targs[0].has_error() || handled.contains(&call) => {}
                Method::Missing => {
                    let bare = env.trait_def(trait_id).map_or("?", |t| t.name.as_str());
                    let message = if unknown {
                        format!(
                            "cannot tell which type's `{}` is meant; name the type, as in \
                             `Type::{}(..)`",
                            sig.name, sig.name
                        )
                    } else if unknown_args {
                        format!(
                            "cannot tell which `{bare}` of `{shown}` is meant here: more than one \
                             fits; give the types involved"
                        )
                    } else if traits::implements(env, &assumed, Some(viewer), &targs[0], &tr) {
                        continue; // the impl lacks the method: reported at the impl
                    } else if matches!(targs[0], Ty::Param(_)) {
                        format!(
                            "`{shown}` is not known to implement `{trait_name}`; add the bound \
                             `{shown}: {trait_name}`"
                        )
                    } else {
                        let hint = self.operator_hints.get(&call).map_or("", String::as_str);
                        format!("`{shown}` does not implement `{trait_name}`{hint}")
                    };
                    self.diags.push(Diagnostic::error(e.span, message));
                }
            }
        }
        for p in &mut self.pats {
            p.ty = zonk(&p.ty);
        }

        let mut body = Body {
            def: self.sig.id,
            name: self.sig.name.clone(),
            generics: self.sig.generics.clone(),
            exprs: self.exprs,
            pats: self.pats,
            locals: self.locals,
            params: self.params,
            root,
            ret_ty: self.sig.ret.clone(),
            span: fn_span,
            has_errors: false,
            has_proj: saw_proj,
            closure: None,
            hidden,
        };
        let lifted: Vec<(Lifted, Ty)> = std::mem::take(&mut self.lifted)
            .into_iter()
            .map(|l| {
                let ret = zonk(&l.ret);
                (l, ret)
            })
            .collect();

        // Exhaustiveness needs fully resolved types.
        for m in &self.matches {
            let ExprKind::Match { scrutinee, arms } = &body.expr(*m).kind else { continue };
            let scrut_ty = body.expr(*scrutinee).ty.clone();
            if scrut_ty.has_error() {
                continue;
            }
            let pats: Vec<PatId> = arms.iter().map(|a| a.pat).collect();
            let guarded: Vec<bool> = arms.iter().map(|a| a.guard.is_some()).collect();
            let report = exhaust::check_match(&body, env, &scrut_ty, &pats, &guarded);
            if let Some(missing) = report.missing {
                // the fix writes the missing arms before the `}` that ends the match
                let data = DiagData {
                    span: Some(body.expr(*m).span),
                    items: report.missing_arms,
                    ..Default::default()
                };
                self.diags.push(
                    Diagnostic::error(
                        body.expr(*scrutinee).span,
                        format!("non-exhaustive patterns: {missing}"),
                    )
                    .with_code(Code::NonExhaustive)
                    .with_data(data),
                );
            }
            for i in report.unreachable {
                self.diags.push(Diagnostic::warning(
                    Code::Unreachable,
                    body.pat(pats[i]).span,
                    "unreachable pattern: earlier arms already cover it",
                ));
            }
        }

        // A guard runs after the pattern has bound its variables. If it then says no, the
        // next arm must still find the whole value, so a guarded arm may not move out of it.
        for pat in &self.guarded {
            let pat = body.pat(*pat);
            if let PatKind::Bind { local, by_ref: None } = &pat.kind
                && !env.is_copy(&pat.ty)
                && !pat.ty.has_error()
            {
                self.diags.push(Diagnostic::error(
                    pat.span,
                    format!(
                        "an arm with a guard cannot move `{}` out of the matched value; match on a \
                         reference instead (for example `match &value`)",
                        body.local(*local).name
                    ),
                ));
            }
        }

        body.has_errors = self.diags.iter().any(|d| d.severity == Severity::Error)
            || body.exprs.iter().any(|e| e.ty.has_error())
            || body.locals.iter().any(|l| l.ty.has_error());

        // Variables nothing reads and `mut` nothing needs. Not worth saying about a function
        // that does not compile: the missing use is often in the broken part.
        if !body.has_errors {
            for (id, local) in body.locals.iter().enumerate() {
                let id = id as LocalId;
                if local.name.starts_with('_') || local.name == "self" || local.span == (0, 0) {
                    continue;
                }
                let data = DiagData {
                    name: Some(local.name.clone()),
                    span: Some(local.span),
                    ..Default::default()
                };
                if !self.used.contains(&id) {
                    self.diags.push(
                        Diagnostic::warning(
                            Code::UnusedVariable,
                            local.span,
                            format!(
                                "unused variable `{}`; name it `_{}` if that is intended",
                                local.name, local.name
                            ),
                        )
                        .with_data(data),
                    );
                } else if local.mutable && !self.mutated.contains(&id) {
                    self.diags.push(
                        Diagnostic::warning(
                            Code::UnneededMut,
                            local.span,
                            format!("variable `{}` does not need to be `mut`", local.name),
                        )
                        .with_data(data),
                    );
                }
            }
        }

        // Uses of deprecated definitions, except inside deprecated code and a deprecated
        // type's own methods.
        let own_id = self.sig.id;
        let inside_deprecated = env.deprecated(own_id).is_some()
            || self.sig.parent.is_some_and(|parent| env.deprecated(parent).is_some());
        if !inside_deprecated {
            let mut warned = std::collections::HashSet::new();
            for r in &self.refs {
                let target = match &r.target {
                    RefTarget::Symbol(Symbol::Def(d) | Symbol::Variant(d, _)) => *d,
                    _ => continue,
                };
                if r.decl || target == own_id || !warned.insert(r.span) {
                    continue;
                }
                let Some(note) = env.deprecated(target) else { continue };
                let name = deprecated_name(env, target);
                let message = if note.is_empty() {
                    format!("`{name}` is deprecated")
                } else {
                    format!("`{name}` is deprecated: {note}")
                };
                self.diags.push(Diagnostic::warning(Code::Deprecated, r.span, message));
            }
        }

        // A program is built without test code, so only tests may use it.
        if self.check_test_isolation {
            let own_id = self.sig.id;
            for r in &self.refs {
                let target = match &r.target {
                    RefTarget::Symbol(
                        Symbol::Def(d) | Symbol::Variant(d, _) | Symbol::Field(d, _, _),
                    ) => *d,
                    RefTarget::Field(adt, _, _, _) => *adt,
                    _ => continue,
                };
                if target != own_id && env.is_test_code(target) {
                    self.diags.push(Diagnostic::error(
                        r.span,
                        "this is test code, written in a `_test.ebe` file or as a `#[test]`, \
                         and only tests can use it: programs are built without it",
                    ));
                }
            }
        }

        let mut lifted = lifted;
        if !self.collect_ide && env.hides_types() {
            super::opaque::reveal_hidden(env, env.owner_of(self.file), &mut body);
            for (_, ret) in &mut lifted {
                *ret = env.reveal(ret).into_owned();
            }
        }

        let refs = if self.collect_ide {
            let generics = &self.sig.generics;
            let shorthands = std::mem::take(&mut self.shorthands);
            self.refs
                .into_iter()
                .map(|r| match r.target {
                    RefTarget::Symbol(symbol) => IdeRef {
                        span: r.span,
                        symbol,
                        detail: None,
                        decl: r.decl,
                        shorthand: false,
                    },
                    RefTarget::Local(id) => {
                        let local = body.local(id);
                        let param = body.params.contains(&id);
                        let detail = format!(
                            "{}{}{}: {}",
                            if param { "" } else { "let " },
                            // a `self` taken by value can be changed without being
                            // written `mut`, and is shown as it is written
                            if local.mutable && !(param && local.name == "self") {
                                "mut "
                            } else {
                                ""
                            },
                            local.name,
                            env.display(&local.ty, generics)
                        );
                        IdeRef {
                            span: r.span,
                            symbol: Symbol::Local {
                                decl: local.span,
                                mutable: local.mutable,
                                param,
                            },
                            detail: Some(detail),
                            decl: r.decl,
                            shorthand: shorthands.contains(&r.span),
                        }
                    }
                    RefTarget::Field(adt, variant, index, ty) => {
                        let name = env
                            .adt(adt)
                            .and_then(|a| a.fields(variant).get(index as usize))
                            .map_or(String::new(), |f| f.name.clone());
                        let ty = zonk(&ty);
                        IdeRef {
                            span: r.span,
                            symbol: Symbol::Field(adt, variant, index),
                            detail: Some(format!("{name}: {}", env.display(&ty, generics))),
                            decl: r.decl,
                            shorthand: shorthands.contains(&r.span),
                        }
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        // Every closure becomes a body of its own, compacted to only the expressions,
        // patterns and locals reachable from that closure (avoiding O(N * C) cloning).
        let mut bodies = Vec::with_capacity(1 + lifted.len());
        let mut next_index = 0usize;
        for (closure, ret) in lifted {
            bodies.push(super::closure::extract_closure_body(&body, closure, ret, next_index));
            next_index += 1;
        }
        // Extract every `const { ... }` block into its own zero-argument `Body` so MIR
        // monomorphisation can evaluate it with `const_eval`.
        let mut const_blocks = Vec::new();
        for (eid, expr) in body.exprs.iter().enumerate() {
            if let ExprKind::ConstBlock(inner) = expr.kind {
                const_blocks.push((eid, inner));
            }
        }
        for (eid, inner) in const_blocks {
            let def = closure_def(body.def, next_index as u32);
            bodies.push(super::closure::extract_const_block_body(&body, inner, def, next_index));
            body.exprs[eid].kind = ExprKind::ConstBlockRef(def);
            next_index += 1;
        }
        bodies.insert(0, body);
        (bodies, self.diags, refs)
    }
}

/// The name a deprecation warning gives a definition.
fn deprecated_name(env: &Env, id: DefId) -> String {
    if let Some(sig) = env.fn_sig(id) {
        return sig.name.clone();
    }
    if let Some(adt) = env.adt(id) {
        return adt.name.clone();
    }
    if let Some(t) = env.trait_def(id) {
        return t.name.clone();
    }
    if let Some(c) = env.const_sig(id) {
        return c.name.clone();
    }
    if let Some(s) = env.static_sig(id) {
        return s.name.clone();
    }
    if let Some(a) = env.alias(id) {
        return a.name.clone();
    }
    "this".to_string()
}
