use super::*;

impl<'a> Checker<'a> {
    // --- closures ---------------------------------------------------------------------------

    /// `|params| body`. The body is checked here, in the middle of the function around it,
    /// and later compiled as a function of its own that receives the captured variables.
    pub(super) fn closure_expr(
        &mut self,
        c: &ast::ClosureExpr,
        span: Span,
        expected: Option<&Ty>,
    ) -> ExprId {
        let hint = expected
            .map(|t| self.shallow(t))
            .and_then(|t| self.env.closure_sig(&t).map(|(p, r)| (p.to_vec(), r.clone())));
        self.scopes.push(HashMap::new());
        let first_local = self.locals.len() as LocalId;
        let env_ty = self.fresh();
        let env = self.hidden_local("_env", env_ty.clone());
        self.closures.push(ClosureCx { first_local, captures: Vec::new(), writes: Vec::new() });
        let mut params = Vec::new();
        let mut param_tys = Vec::new();
        for (i, p) in c.params().enumerate() {
            let ty = match (p.ty(), &hint) {
                (Some(t), _) => self.ast_ty(Some(t)),
                (None, Some((hinted, _))) if i < hinted.len() => hinted[i].clone(),
                (None, _) => self.fresh(),
            };
            let (name, at) = match p.name() {
                Some(n) => (n.text(), sp(n.syntax())),
                None => ("_".to_string(), span),
            };
            params.push(self.declare(&name, ty.clone(), p.is_mut(), at));
            param_tys.push(ty);
        }
        let ret = match (c.ret(), &hint) {
            (Some(t), _) => self.ast_ty(Some(t)),
            (None, Some((_, hinted))) => hinted.clone(),
            (None, None) => self.fresh(),
        };
        // `return`, `?`, `break` and `defer` inside belong to the closure
        let outer_ret = std::mem::replace(&mut self.ret_ty, ret.clone());
        let outer_loops = std::mem::take(&mut self.loops);
        let outer_defer = std::mem::replace(&mut self.in_defer, 0);
        // a result that was written is what the body is expected to be
        let body = match c.body() {
            Some(body) if c.ret().is_some() => self.expr_expecting(&body, Some(&ret)),
            body => self.expr_opt(body, span),
        };
        self.ret_ty = outer_ret;
        self.loops = outer_loops;
        self.in_defer = outer_defer;
        if self.shallow(&self.ty(body)) != Ty::Never {
            self.coerce(&ret, body);
        } else if matches!(self.shallow(&ret), Ty::Infer(_)) {
            // nothing says what a closure that never finishes would have returned
            self.infer.unify(&ret, &Ty::Unit);
        }
        let (captures, writes) =
            self.closures.pop().map_or_else(Default::default, |cx| (cx.captures, cx.writes));
        self.scopes.pop();
        if !writes.is_empty() {
            self.closure_writes.insert(self.lifted.len() as u32, writes);
        }
        self.finish_closure(body, env, env_ty, params, param_tys, captures, ret, span)
    }

    /// Record a checked closure and make the expression that creates it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_closure(
        &mut self,
        root: ExprId,
        env: LocalId,
        env_ty: Ty,
        params: Vec<LocalId>,
        param_tys: Vec<Ty>,
        captures: Vec<LocalId>,
        ret: Ty,
        span: Span,
    ) -> ExprId {
        if self.lifted.len() >= MAX_CLOSURES {
            self.error(span, format!("a function can contain at most {MAX_CLOSURES} closures"));
        }
        // the captured variables travel as a tuple behind a pointer
        let captured: Vec<Ty> =
            captures.iter().map(|l| self.locals[*l as usize].ty.clone()).collect();
        let resolver = &self.resolver;
        let stored =
            crate::hir::captures_ty(&captured, &|name| resolver.core_type(name)).unwrap_or(Ty::U8);
        self.infer.unify(&env_ty, &Ty::ptr(stored));
        let index = self.lifted.len() as u32;
        let lifted = Lifted {
            root,
            env,
            params,
            captures: captures.clone(),
            ret: ret.clone(),
            span,
            once: false,
            asked: None,
        };
        self.lifted.push(lifted);
        let ty = match self.resolver.core_type("Closure") {
            Some(closure) => Ty::Adt(closure, vec![Ty::FnPtr(param_tys, Box::new(ret))]),
            None => Ty::Error,
        };
        self.alloc(ExprKind::Closure { index, captures }, ty, span)
    }

    /// Turn the function or variant constructor named at `id` into a closure that calls it.
    pub(super) fn wrap_function(&mut self, id: ExprId, params: Vec<Ty>, ret: Ty, closure_ty: Ty) {
        let span = self.espan(id);
        let named = self.exprs[id as usize].kind.clone();
        let env_ty = self.fresh();
        let env = self.hidden_local("_env", env_ty.clone());
        let locals: Vec<LocalId> =
            params.iter().map(|ty| self.hidden_local("_arg", ty.clone())).collect();
        let args: Vec<ExprId> = locals
            .iter()
            .zip(&params)
            .map(|(l, ty)| self.alloc(ExprKind::Local(*l), ty.clone(), span))
            .collect();
        let call = match named {
            ExprKind::VariantCtor { adt, targs, variant } => {
                ExprKind::Adt { adt, targs, variant, fields: args }
            }
            ExprKind::FnRef(def, targs) => ExprKind::Call { callee: Callee::Fn(def, targs), args },
            other => other,
        };
        let call = self.alloc(call, ret.clone(), span);
        // a method named through its trait (`Shape::sides`) is settled once the type it is
        // for is known: the call inside the closure is what is settled now
        for settled in &mut self.trait_calls {
            if *settled == id {
                *settled = call;
            }
        }
        let made = self.finish_closure(call, env, env_ty, locals, params, Vec::new(), ret, span);
        // the closure takes the place of the function reference
        let kind = self.exprs[made as usize].kind.clone();
        self.exprs[id as usize] = Expr { kind, ty: closure_ty, span };
    }
}

/// Compact a lifted closure into a self-contained `Body` containing only the expressions,
/// patterns and locals reachable from `closure.root` (plus its env, params and captures),
/// remapping all `ExprId`, `PatId` and `LocalId` indices.
pub(super) fn extract_closure_body(
    parent: &Body,
    closure: Lifted,
    ret_ty: Ty,
    index: usize,
) -> Body {
    struct Compactor<'a> {
        parent: &'a Body,
        exprs: Vec<Expr>,
        pats: Vec<Pat>,
        locals: Vec<Local>,
        local_map: HashMap<LocalId, LocalId>,
    }

    impl Compactor<'_> {
        fn local(&mut self, old: LocalId) -> LocalId {
            if let Some(&new) = self.local_map.get(&old) {
                return new;
            }
            let new = self.locals.len() as LocalId;
            self.locals.push(self.parent.local(old).clone());
            self.local_map.insert(old, new);
            new
        }

        fn pat(&mut self, old: PatId) -> PatId {
            let p = self.parent.pat(old).clone();
            let kind = match p.kind {
                PatKind::Wild => PatKind::Wild,
                PatKind::Bind { local, by_ref } => {
                    PatKind::Bind { local: self.local(local), by_ref }
                }
                PatKind::Lit(lit) => PatKind::Lit(lit),
                PatKind::Adt { adt, variant, fields } => PatKind::Adt {
                    adt,
                    variant,
                    fields: fields.into_iter().map(|(i, sub)| (i, self.pat(sub))).collect(),
                },
                PatKind::Deref(inner) => PatKind::Deref(self.pat(inner)),
                PatKind::Or(alts) => PatKind::Or(alts.into_iter().map(|a| self.pat(a)).collect()),
                PatKind::Range { low, high, inclusive } => PatKind::Range { low, high, inclusive },
                PatKind::Error => PatKind::Error,
            };
            let id = self.pats.len() as PatId;
            self.pats.push(Pat { kind, ty: p.ty, span: p.span });
            id
        }

        fn expr(&mut self, old: ExprId) -> ExprId {
            let e = self.parent.expr(old).clone();
            let kind = match e.kind {
                ExprKind::Lit(lit) => ExprKind::Lit(lit),
                ExprKind::Local(l) => ExprKind::Local(self.local(l)),
                ExprKind::FnRef(id, targs) => ExprKind::FnRef(id, targs),
                ExprKind::VariantCtor { adt, targs, variant } => {
                    ExprKind::VariantCtor { adt, targs, variant }
                }
                ExprKind::Adt { adt, targs, variant, fields } => ExprKind::Adt {
                    adt,
                    targs,
                    variant,
                    fields: fields.into_iter().map(|f| self.expr(f)).collect(),
                },
                ExprKind::AdtUpdate { adt, targs, fields, base } => ExprKind::AdtUpdate {
                    adt,
                    targs,
                    fields: fields.into_iter().map(|f| f.map(|f| self.expr(f))).collect(),
                    base: self.expr(base),
                },
                ExprKind::Block { stmts, tail } => ExprKind::Block {
                    stmts: stmts
                        .into_iter()
                        .map(|s| match s {
                            Stmt::Let { pat, init } => {
                                Stmt::Let { pat: self.pat(pat), init: init.map(|i| self.expr(i)) }
                            }
                            Stmt::Expr(x) => Stmt::Expr(self.expr(x)),
                            Stmt::Defer(x) => Stmt::Defer(self.expr(x)),
                        })
                        .collect(),
                    tail: tail.map(|t| self.expr(t)),
                },
                ExprKind::ConstBlock(inner) => ExprKind::ConstBlock(self.expr(inner)),
                ExprKind::ConstBlockRef(def) => ExprKind::ConstBlockRef(def),
                ExprKind::GenericConst(def, targs) => ExprKind::GenericConst(def, targs),
                ExprKind::If { cond, then, els } => ExprKind::If {
                    cond: self.expr(cond),
                    then: self.expr(then),
                    els: els.map(|x| self.expr(x)),
                },
                ExprKind::Match { scrutinee, arms } => ExprKind::Match {
                    scrutinee: self.expr(scrutinee),
                    arms: arms
                        .into_iter()
                        .map(|a| Arm {
                            pat: self.pat(a.pat),
                            guard: a.guard.map(|g| self.expr(g)),
                            body: self.expr(a.body),
                        })
                        .collect(),
                },
                ExprKind::While { cond, body } => {
                    ExprKind::While { cond: self.expr(cond), body: self.expr(body) }
                }
                ExprKind::Loop { body } => ExprKind::Loop { body: self.expr(body) },
                ExprKind::ForRange { var, start, end, inclusive, body } => ExprKind::ForRange {
                    var: self.local(var),
                    start: self.expr(start),
                    end: self.expr(end),
                    inclusive,
                    body: self.expr(body),
                },
                ExprKind::ForEach { var, slice, by_ref, body } => ExprKind::ForEach {
                    var: self.local(var),
                    slice: self.expr(slice),
                    by_ref,
                    body: self.expr(body),
                },
                ExprKind::Return(v) => ExprKind::Return(v.map(|x| self.expr(x))),
                ExprKind::ConstData(id) => ExprKind::ConstData(id),
                ExprKind::Break { depth, value } => {
                    ExprKind::Break { depth, value: value.map(|x| self.expr(x)) }
                }
                ExprKind::Continue { depth } => ExprKind::Continue { depth },
                ExprKind::Unary(op, x) => ExprKind::Unary(op, self.expr(x)),
                ExprKind::Binary(op, a, b) => ExprKind::Binary(op, self.expr(a), self.expr(b)),
                ExprKind::Logic { and, lhs, rhs } => {
                    ExprKind::Logic { and, lhs: self.expr(lhs), rhs: self.expr(rhs) }
                }
                ExprKind::Assign { place, value } => {
                    ExprKind::Assign { place: self.expr(place), value: self.expr(value) }
                }
                ExprKind::AssignOp { op, place, value, call } => ExprKind::AssignOp {
                    op,
                    place: self.expr(place),
                    value: self.expr(value),
                    call: call.map(|c| self.expr(c)),
                },
                ExprKind::Call { callee, args } => ExprKind::Call {
                    callee: match callee {
                        Callee::Fn(id, targs) => Callee::Fn(id, targs),
                        Callee::TraitFn(id, targs) => Callee::TraitFn(id, targs),
                        Callee::Ptr(p) => Callee::Ptr(self.expr(p)),
                        Callee::Builtin(b, targs) => Callee::Builtin(b, targs),
                    },
                    args: args.into_iter().map(|a| self.expr(a)).collect(),
                },
                ExprKind::Field { base, index } => ExprKind::Field { base: self.expr(base), index },
                ExprKind::Index { base, index } => {
                    ExprKind::Index { base: self.expr(base), index: self.expr(index) }
                }
                ExprKind::Closure { index, captures } => ExprKind::Closure {
                    index,
                    captures: captures.into_iter().map(|l| self.local(l)).collect(),
                },
                ExprKind::CallClosure { f, args } => ExprKind::CallClosure {
                    f: self.expr(f),
                    args: args.into_iter().map(|a| self.expr(a)).collect(),
                },
                ExprKind::SubSlice { base, start, end, inclusive } => ExprKind::SubSlice {
                    base: self.expr(base),
                    start: start.map(|x| self.expr(x)),
                    end: end.map(|x| self.expr(x)),
                    inclusive,
                },
                ExprKind::Deref(x) => ExprKind::Deref(self.expr(x)),
                ExprKind::Ref { expr, mutable } => ExprKind::Ref { expr: self.expr(expr), mutable },
                ExprKind::Unsize { expr } => ExprKind::Unsize { expr: self.expr(expr) },
                ExprKind::Static(id) => ExprKind::Static(id),
                ExprKind::Retag { expr } => ExprKind::Retag { expr: self.expr(expr) },
                ExprKind::Cast(x) => ExprKind::Cast(self.expr(x)),
                ExprKind::Try { expr, is_option, wrap } => {
                    ExprKind::Try { expr: self.expr(expr), is_option, wrap }
                }
                ExprKind::Format { kind, pieces, args, specs } => ExprKind::Format {
                    kind,
                    pieces,
                    args: args.into_iter().map(|a| self.expr(a)).collect(),
                    specs,
                },
                ExprKind::Array(elems) => {
                    ExprKind::Array(elems.into_iter().map(|x| self.expr(x)).collect())
                }
                ExprKind::Repeat(val, n) => ExprKind::Repeat(self.expr(val), n),
                ExprKind::Error => ExprKind::Error,
            };
            let id = self.exprs.len() as ExprId;
            self.exprs.push(Expr { kind, ty: e.ty, span: e.span });
            id
        }
    }

    let mut compactor = Compactor {
        parent,
        exprs: Vec::new(),
        pats: Vec::new(),
        locals: Vec::new(),
        local_map: HashMap::new(),
    };
    let env = compactor.local(closure.env);
    let mut params = Vec::with_capacity(1 + closure.params.len());
    params.push(env);
    for p in closure.params {
        params.push(compactor.local(p));
    }
    let (once, asked) = (closure.once, closure.asked);
    let captures: Vec<LocalId> = closure.captures.into_iter().map(|c| compactor.local(c)).collect();
    let root = compactor.expr(closure.root);
    Body {
        def: closure_def(parent.def, index as u32),
        name: format!("{}::closure{index}", parent.name),
        generics: parent.generics.clone(),
        exprs: compactor.exprs,
        pats: compactor.pats,
        locals: compactor.locals,
        params,
        root,
        ret_ty,
        span: closure.span,
        has_errors: parent.has_errors,
        has_proj: parent.has_proj,
        closure: Some(ClosureBody { owner: parent.def, env, captures, once, asked }),
        hidden: Vec::new(),
    }
}

/// Compact a `const { ... }` block into a self-contained zero-argument `Body` with `def`.
pub(super) fn extract_const_block_body(
    parent: &Body,
    root_expr: ExprId,
    def: DefId,
    index: usize,
) -> Body {
    let ret_ty = parent.expr(root_expr).ty.clone();
    let span = parent.expr(root_expr).span;
    if parent.locals.is_empty() {
        // No locals exist in parent; build a minimal body with a dummy parent local only if needed.
        let mut temp_parent = parent.clone();
        temp_parent.locals.push(Local {
            name: String::new(),
            ty: Ty::Unit,
            mutable: false,
            span: (0, 0),
        });
        let mut b = extract_closure_body(
            &temp_parent,
            Lifted {
                env: 0,
                params: Vec::new(),
                captures: Vec::new(),
                root: root_expr,
                ret: ret_ty.clone(),
                span,
                once: false,
                asked: None,
            },
            ret_ty,
            index,
        );
        b.def = def;
        b.name = format!("{}::const{index}", parent.name);
        b.params.clear();
        b.closure = None;
        return b;
    }
    let mut b = extract_closure_body(
        parent,
        Lifted {
            env: 0,
            params: Vec::new(),
            captures: Vec::new(),
            root: root_expr,
            ret: ret_ty.clone(),
            span,
            once: false,
            asked: None,
        },
        ret_ty,
        index,
    );
    b.def = def;
    b.name = format!("{}::const{index}", parent.name);
    b.params.clear();
    b.closure = None;
    b
}
