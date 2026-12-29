use super::*;

impl<'a> Checker<'a> {
    // --- blocks and statements --------------------------------------------------------------

    /// `let pattern = value else { .. };` as a `match` that hands the pattern's bindings out
    /// of its first arm and runs the block, which must not finish, in the other:
    ///
    /// ```text
    /// let (a, b) = match value { pattern => (a, b), _ => { .. } };
    /// ```
    pub(super) fn let_else(&mut self, l: &ast::LetStmt) -> (PatId, ExprId) {
        let span = sp(l.syntax());
        let ann = l.ty().map(|t| self.ast_ty(Some(t)));
        let init = match l.init() {
            Some(e @ ast::Expr::Bin(_)) if ann.is_none() => self.let_value(Some(e), span),
            Some(e) => {
                let id = self.expr_expecting(&e, ann.as_ref());
                if let Some(a) = &ann {
                    self.coerce(a, id);
                }
                id
            }
            None => self.err(span),
        };
        let ty = match &ann {
            Some(a) => a.clone(),
            None => self.ty(init),
        };
        // the arm's bindings, in a scope of their own
        self.scopes.push(HashMap::new());
        let first = self.locals.len() as LocalId;
        let arm_pat = self.pat(l.pat(), &ty, None);
        let bound: Vec<LocalId> = (first..self.locals.len() as LocalId).collect();
        self.scopes.pop();
        let else_block = match l.else_block() {
            Some(b) => self.block(&b),
            None => self.err(span),
        };
        let else_ty = self.shallow(&self.ty(else_block));
        if else_ty != Ty::Never && !else_ty.is_error() {
            self.error(
                self.espan(else_block),
                "the `else` of a `let` must not finish: end it with `return`, `break`, `continue` or \
                 a call that does not return",
            );
        }
        let wild = self.alloc_pat(PatKind::Wild, ty.clone(), span);
        let values: Vec<ExprId> = bound
            .iter()
            .map(|&id| {
                self.touch(id);
                let local = self.locals[id as usize].clone();
                self.alloc(ExprKind::Local(id), local.ty, local.span)
            })
            .collect();
        let tuple = if values.len() > 1 { self.resolver.tuple_type(values.len()) } else { None };
        if values.len() > 1 && tuple.is_none() {
            let most = crate::scope::MAX_TUPLE;
            self.error(span, format!("a `let` with an `else` binds at most {most} names"));
            let pat = self.alloc_pat(PatKind::Error, Ty::Error, span);
            return (pat, self.err(span));
        }
        let (body, out_ty) = match (values.len(), tuple) {
            (0, _) => (self.alloc(ExprKind::Lit(Lit::Unit), Ty::Unit, span), Ty::Unit),
            (1, _) => (values[0], self.ty(values[0])),
            (_, Some(adt)) => {
                let targs: Vec<Ty> = values.iter().map(|v| self.ty(*v)).collect();
                let t = Ty::Adt(adt, targs.clone());
                (
                    self.alloc(
                        ExprKind::Adt { adt, targs, variant: None, fields: values },
                        t.clone(),
                        span,
                    ),
                    t,
                )
            }
            _ => unreachable!(),
        };
        let arms = vec![
            Arm { pat: arm_pat, guard: None, body },
            Arm { pat: wild, guard: None, body: else_block },
        ];
        let matched = self.alloc(ExprKind::Match { scrutinee: init, arms }, out_ty.clone(), span);
        // the same names, bound for the rest of the block; the arm's own are only moved out
        let outer: Vec<PatId> = bound
            .iter()
            .map(|&id| {
                let local = self.locals[id as usize].clone();
                self.locals[id as usize].mutable = false;
                let new = self.declare(&local.name, local.ty.clone(), local.mutable, local.span);
                self.alloc_pat(PatKind::Bind { local: new, by_ref: None }, local.ty, local.span)
            })
            .collect();
        let pat = match (outer.len(), tuple) {
            (0, _) => self.alloc_pat(PatKind::Wild, Ty::Unit, span),
            (1, _) => outer[0],
            (_, Some(adt)) => {
                let fields = outer.iter().enumerate().map(|(i, p)| (i as u32, *p)).collect();
                self.alloc_pat(PatKind::Adt { adt, variant: None, fields }, out_ty, span)
            }
            _ => unreachable!(),
        };
        (pat, matched)
    }

    /// The warning for a value of type `ty` that the statement `id` leaves unused, when the
    /// function it comes from or its type is `#[must_use]`. Binding it, `let _ = f();`, uses it.
    fn unused_value(&self, id: ExprId, ty: &Ty) -> Option<String> {
        if matches!(ty, Ty::Unit | Ty::Never | Ty::Error) {
            return None;
        }
        let with =
            |head: String, why: &str| if why.is_empty() { head } else { format!("{head}: {why}") };
        match &self.exprs[id as usize].kind {
            ExprKind::Assign { .. } => return None,
            ExprKind::Call {
                callee: crate::hir::Callee::Fn(f, _) | crate::hir::Callee::TraitFn(f, _),
                ..
            } => {
                if let Some(sig) = self.env.fn_sig(*f)
                    && let Some(why) = &sig.must_use
                {
                    return Some(with(format!("unused result of `{}`", sig.name), why));
                }
            }
            _ => {}
        }
        if let Ty::Adt(adt, _) = ty
            && let Some(def) = self.env.adt(*adt)
            && let Some(why) = &def.must_use
        {
            return Some(with(format!("unused `{}`", def.name), why));
        }
        None
    }

    /// Whether a statement, a match arm or a field of a struct literal is part of the
    /// program: every `#[cfg(..)]` on it holds. `#[cfg]` and `#[allow]` are the only
    /// attributes that can be written there; one that cannot be read, or any other
    /// attribute, is reported and keeps the node.
    pub(super) fn cfg_keeps(&mut self, node: &ebe_syntax::SyntaxNode, place: &str) -> bool {
        let mut keeps = true;
        for attr in ast::attrs(node) {
            let Some(name) = attr.name() else { continue };
            // the engine reads `#[allow]` when it sets the levels of a file's warnings
            if name == "allow" {
                continue;
            }
            if name != "cfg" {
                self.error(
                    sp(attr.syntax()),
                    format!("`#[{name}]` cannot be written on {place}: the only attributes allowed here are `#[cfg(..)]` and `#[allow(..)]`"),
                );
                continue;
            }
            match crate::cfg::parse(&attr, &self.scope.features) {
                Ok(pred) => keeps &= crate::cfg::eval(&pred, &self.scope.features),
                Err(message) => self.error(sp(attr.syntax()), message),
            }
        }
        keeps
    }

    pub(super) fn block(&mut self, b: &ast::BlockExpr) -> ExprId {
        let tail_hint = self.tail_hint.take();
        self.scopes.push(HashMap::new());
        self.local_consts.push(HashMap::new());
        let mut stmts = Vec::new();
        let mut diverges = false;
        let mut warned = false;
        for stmt in b.stmts() {
            if !self.cfg_keeps(stmt.syntax(), "a statement") {
                continue;
            }
            if diverges && !warned {
                warned = true;
                self.diags.push(Diagnostic::warning(
                    Code::Unreachable,
                    sp(stmt.syntax()),
                    "unreachable code: the statement before this one never finishes",
                ));
            }
            match stmt {
                ast::Stmt::Let(l) if l.else_block().is_some() => {
                    let (pat, init) = self.let_else(&l);
                    stmts.push(Stmt::Let { pat, init: Some(init) });
                }
                ast::Stmt::Let(l) => {
                    let ann = l.ty().map(|t| self.ast_ty(Some(t)));
                    let init = l.init().map(|e| {
                        let id = self.expr_expecting(&e, ann.as_ref());
                        if let Some(a) = &ann {
                            self.coerce(a, id);
                        }
                        id
                    });
                    let ty = match (&ann, init) {
                        (Some(a), _) => a.clone(),
                        (None, Some(i)) => self.ty(i),
                        (None, None) => self.fresh(),
                    };
                    if init.is_some_and(|i| self.shallow(&self.ty(i)) == Ty::Never) {
                        diverges = true;
                    }
                    let first_local = self.locals.len() as LocalId;
                    let pat = self.pat(l.pat(), &ty, None);
                    self.check_irrefutable(pat);
                    if init.is_none() {
                        for id in first_local..self.locals.len() as LocalId {
                            self.deferred_init.insert(id);
                        }
                    }
                    stmts.push(Stmt::Let { pat, init });
                }
                ast::Stmt::Expr(es) => {
                    let Some(e) = es.expr() else { continue };
                    let id = self.expr(&e);
                    let ty = self.shallow(&self.ty(id));
                    if ty == Ty::Never {
                        diverges = true;
                    }
                    // an expression under `#[cfg]` that was not ended is reported by the parser
                    let unended = ast::attrs(es.syntax()).next().is_some()
                        && !matches!(
                            e.syntax().kind(),
                            SyntaxKind::BLOCK_EXPR
                                | SyntaxKind::UNCHECKED_EXPR
                                | SyntaxKind::IF_EXPR
                                | SyntaxKind::MATCH_EXPR
                                | SyntaxKind::WHILE_EXPR
                                | SyntaxKind::LOOP_EXPR
                                | SyntaxKind::FOR_EXPR
                        );
                    if !es.has_semi() && !unended && !matches!(ty, Ty::Never | Ty::Unit | Ty::Error)
                    {
                        // block-like expression used as a statement must be unit
                        self.coerce(&Ty::Unit, id);
                    }
                    if let Some(message) = self.unused_value(id, &ty) {
                        self.diags.push(Diagnostic::warning(
                            Code::UnusedResult,
                            self.espan(id),
                            message,
                        ));
                    }
                    stmts.push(Stmt::Expr(id));
                }
                ast::Stmt::Defer(d) => {
                    let Some(e) = d.expr() else { continue };
                    self.in_defer += 1;
                    let loops = std::mem::take(&mut self.loops);
                    let id = self.expr(&e);
                    self.loops = loops;
                    self.in_defer -= 1;
                    stmts.push(Stmt::Defer(id));
                }
                ast::Stmt::Const(c) => {
                    let cspan = sp(c.syntax());
                    let name = c.name().map(|n| n.text()).unwrap_or_default();
                    let ty = self.ast_ty(c.ty());
                    let expected_int = match &ty {
                        Ty::Int(int) => Some(*int),
                        _ => None,
                    };
                    if !matches!(
                        ty,
                        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Error
                    ) {
                        self.error(
                            cspan,
                            "a local constant must have a number, `bool`, `char` or `str` type",
                        );
                    } else if let Some(ce) = crate::consteval::lower(c.value()) {
                        match self.eval_local_const(&ce, expected_int) {
                            Ok(val) => {
                                let fits = matches!(
                                    (&ty, &val),
                                    (Ty::Int(_), Lit::Int(_))
                                        | (Ty::Float(_), Lit::Float(_) | Lit::Int(_))
                                        | (Ty::Bool, Lit::Bool(_))
                                        | (Ty::Char, Lit::Char(_))
                                        | (Ty::Str, Lit::Str(_))
                                        | (Ty::Error, _)
                                );
                                if !fits {
                                    self.error(
                                        cspan,
                                        format!(
                                            "the value of constant `{name}` does not match its type"
                                        ),
                                    );
                                } else {
                                    if let (Ty::Int(int), Lit::Int(v)) = (&ty, &val) {
                                        let (min, max) = int.range();
                                        if *v < min || *v > max {
                                            self.error(
                                                cspan,
                                                format!(
                                                    "constant out of range for `{}`",
                                                    int.name()
                                                ),
                                            );
                                        }
                                    }
                                    let val = match (&ty, val) {
                                        (Ty::Float(_), Lit::Int(v)) => {
                                            Lit::Float((v as f64).to_bits())
                                        }
                                        (_, v) => v,
                                    };
                                    if let Some(scope) = self.local_consts.last_mut() {
                                        scope.insert(name, (ty, val));
                                    }
                                }
                            }
                            Err(msg) => self.error(cspan, msg),
                        }
                    } else {
                        self.error(cspan, "a constant must be a constant expression: literals, other constants and operators");
                    }
                }
            }
        }
        if diverges
            && !warned
            && let Some(tail) = b.tail_expr()
        {
            self.diags.push(Diagnostic::warning(
                Code::Unreachable,
                sp(tail.syntax()),
                "unreachable code: the statement before this one never finishes",
            ));
        }
        let tail = b.tail_expr().map(|e| self.expr_hinted(&e, &tail_hint));
        let ty = match tail {
            Some(t) if diverges => {
                let _ = t;
                Ty::Never
            }
            Some(t) => self.ty(t),
            None if diverges => Ty::Never,
            None => Ty::Unit,
        };
        self.scopes.pop();
        self.local_consts.pop();
        self.alloc(ExprKind::Block { stmts, tail }, ty, sp(b.syntax()))
    }

    pub(super) fn check_irrefutable(&mut self, pat: PatId) {
        let p = &self.pats[pat as usize];
        let span = p.span;
        let refutable = match &p.kind {
            PatKind::Wild | PatKind::Bind { .. } | PatKind::Error => false,
            PatKind::Lit(_) | PatKind::Or(_) | PatKind::Range { .. } => true,
            PatKind::Adt { variant: Some(_), adt, .. } => {
                self.env.adt(*adt).is_none_or(|a| a.variants().len() != 1)
            }
            PatKind::Adt { variant: None, fields, .. } => {
                let subs: Vec<PatId> = fields.iter().map(|f| f.1).collect();
                for s in subs {
                    self.check_irrefutable(s);
                }
                false
            }
            PatKind::Deref(inner) => {
                let inner = *inner;
                self.check_irrefutable(inner);
                false
            }
        };
        if refutable {
            self.error(span, "refutable pattern in `let`; use `if let` or `match` instead");
        }
    }

    // --- expressions ------------------------------------------------------------------------

    pub(super) fn expr_opt(&mut self, e: Option<ast::Expr>, fallback: Span) -> ExprId {
        match e {
            Some(e) => self.expr(&e),
            None => self.err(fallback),
        }
    }

    /// An expression that is expected to be what the expression around it is: the value
    /// of a block, a branch, what is between parentheses.
    /// Whether an element that is expected to be a `wanted` is checked against it: one that
    /// is to become a pointer to a `dyn` value, or a closure, which a named function becomes.
    fn wanted_as_written(&self, wanted: &Ty) -> bool {
        let wanted = self.infer.resolve(wanted);
        wanted.has_dyn() || self.env.closure_sig(&wanted).is_some()
    }

    fn expr_hinted(&mut self, e: &ast::Expr, hint: &Option<Ty>) -> ExprId {
        self.hint = hint.clone();
        self.expr(e)
    }

    /// A block whose value is expected to be what the expression it belongs to is.
    fn block_hinted(&mut self, b: &ast::BlockExpr, hint: &Option<Ty>) -> ExprId {
        self.tail_hint = hint.clone();
        self.block(b)
    }

    pub(super) fn expr(&mut self, e: &ast::Expr) -> ExprId {
        let span = sp(e.syntax());
        // only this expression is expected to be it, not the ones inside or after
        let hint = self.hint.take();
        match e {
            ast::Expr::Literal(l) => self.literal(l, span),
            ast::Expr::Path(p) => self.path_expr(p, span),
            ast::Expr::Struct(s) => self.struct_expr(s, span, hint),
            ast::Expr::Block(b) => self.block_hinted(b, &hint),
            ast::Expr::Unchecked(u) => {
                self.unchecked += 1;
                let id = match u.block() {
                    Some(b) => self.block_hinted(&b, &hint),
                    None => self.err(span),
                };
                self.unchecked -= 1;
                id
            }
            ast::Expr::ConstBlock(cb) => {
                self.in_const += 1;
                self.const_scope_depth.push(self.scopes.len());
                let inner = match cb.block() {
                    Some(b) => self.block_hinted(&b, &hint),
                    None => self.err(span),
                };
                self.const_scope_depth.pop();
                self.in_const -= 1;
                let ty = self.ty(inner);
                self.alloc(ExprKind::ConstBlock(inner), ty, span)
            }
            ast::Expr::If(i) => self.if_expr(i, span, &hint),
            ast::Expr::Match(m) => self.match_expr(m, span, &hint),
            ast::Expr::While(w) if w.let_cond().is_some() => {
                // `while let P = value { body }` is
                // `loop { match value { P => body, _ => break } }`
                let lc = w.let_cond().expect("checked by the guard");
                self.loops.push(LoopFrame::new(w.label(), false));
                let scrutinee = self.let_value(lc.expr(), span);
                let sty = self.ty(scrutinee);
                self.scopes.push(HashMap::new());
                let pat = self.pat(lc.pat(), &sty, None);
                let body = match w.body() {
                    Some(b) => self.block(&b),
                    None => self.err(span),
                };
                self.scopes.pop();
                self.loops.pop();
                self.coerce(&Ty::Unit, body);
                let wild = self.alloc_pat(PatKind::Wild, sty, span);
                let stop = self.alloc(ExprKind::Break { depth: 0, value: None }, Ty::Never, span);
                let arms = vec![
                    Arm { pat, guard: None, body },
                    Arm { pat: wild, guard: None, body: stop },
                ];
                let step = self.alloc(ExprKind::Match { scrutinee, arms }, Ty::Unit, span);
                self.alloc(ExprKind::Loop { body: step }, Ty::Unit, span)
            }
            ast::Expr::While(w) => {
                let cond = self.expr_opt(w.cond(), span);
                self.coerce(&Ty::Bool, cond);
                self.loops.push(LoopFrame::new(w.label(), false));
                let body = match w.body() {
                    Some(b) => self.block(&b),
                    None => self.err(span),
                };
                self.loops.pop();
                self.coerce(&Ty::Unit, body);
                self.alloc(ExprKind::While { cond, body }, Ty::Unit, span)
            }
            ast::Expr::Loop(l) => {
                self.loops.push(LoopFrame::new(l.label(), true));
                let body = match l.body() {
                    Some(b) => self.block(&b),
                    None => self.err(span),
                };
                let frame = self.loops.pop().expect("pushed above");
                self.coerce(&Ty::Unit, body);
                // what the `break`s leave it with; a loop nothing leaves never ends
                let ty = match (frame.broken, frame.value) {
                    (false, _) => Ty::Never,
                    (true, Some(value)) => value,
                    (true, None) => Ty::Unit,
                };
                self.alloc(ExprKind::Loop { body }, ty, span)
            }
            ast::Expr::For(f) => self.for_expr(f, span),
            ast::Expr::Return(r) => {
                if self.in_defer > 0 {
                    self.error(span, "`return` is not allowed inside `defer`");
                }
                let ret = self.ret_ty.clone();
                let value = r.expr().map(|e| {
                    let id = self.expr_expecting(&e, Some(&ret));
                    self.coerce_ret(id, None);
                    id
                });
                // in a closure that has not said what it returns, `return;` says it
                if value.is_none() && matches!(self.shallow(&ret), Ty::Infer(_)) {
                    self.infer.unify(&ret, &Ty::Unit);
                }
                let ret = self.shallow(&ret);
                if value.is_none() && !matches!(ret, Ty::Unit | Ty::Error) {
                    let msg = format!("`return;` in a function that returns `{}`", self.show(&ret));
                    self.error(span, msg);
                }
                self.alloc(ExprKind::Return(value), Ty::Never, span)
            }
            ast::Expr::Break(b) => {
                let value = b.expr().map(|v| self.expr(&v));
                let Some(depth) = self.loop_named(b.label(), "break", span) else {
                    return self.alloc(ExprKind::Break { depth: 0, value }, Ty::Never, span);
                };
                let index = self.loops.len() - 1 - depth as usize;
                self.loops[index].broken = true;
                match value {
                    Some(id) if !self.loops[index].valued => {
                        self.error(
                            self.espan(id),
                            "only a `loop` can be left with a value; `while` and `for` end with `()`",
                        );
                    }
                    Some(id) => {
                        let wanted = match self.loops[index].value.clone() {
                            Some(t) => t,
                            None => {
                                let fresh = self.fresh();
                                self.loops[index].value = Some(fresh.clone());
                                fresh
                            }
                        };
                        self.coerce(&wanted, id);
                    }
                    None => {
                        // a plain `break` leaves the loop with `()`, as every other must then
                        if let Some(t) = self.loops[index].value.clone() {
                            if !self.infer.unify(&t, &Ty::Unit) {
                                let msg = format!(
                                    "this `break` leaves the loop without a value, where others give a `{}`",
                                    self.show(&t)
                                );
                                self.error(span, msg);
                            }
                        } else {
                            self.loops[index].value = Some(Ty::Unit);
                        }
                    }
                }
                self.alloc(ExprKind::Break { depth, value }, Ty::Never, span)
            }
            ast::Expr::Continue(c) => {
                let depth = self.loop_named(c.label(), "continue", span).unwrap_or(0);
                self.alloc(ExprKind::Continue { depth }, Ty::Never, span)
            }
            ast::Expr::Prefix(p) => self.prefix_expr(p, span),
            ast::Expr::Bin(b) => self.bin_expr(b, span),
            ast::Expr::Call(c) => self.call_expr(c, span, hint),
            ast::Expr::MethodCall(m) => self.method_call(m, span),
            ast::Expr::Field(f) => self.field_expr(f, span),
            ast::Expr::Index(i) => self.index_expr(i, span),
            ast::Expr::Cast(c) => {
                let inner = self.expr_opt(c.expr(), span);
                let to = self.ast_ty(c.ty());
                let from = self.ty(inner);
                let unchecked = self.unchecked > 0;
                self.obligations.push(Obligation::Cast { from, to: to.clone(), span, unchecked });
                self.alloc(ExprKind::Cast(inner), to, span)
            }
            ast::Expr::Try(t) => self.try_expr(t, span),
            ast::Expr::Ref(r) => {
                let inner = self.expr_opt(r.expr(), span);
                let mutable = r.is_mut();
                if mutable && self.exprs[inner as usize].kind.is_place() {
                    self.check_mutable(inner, "borrow as mutable");
                }
                let ty = Ty::reference(self.ty(inner), mutable);
                self.alloc(ExprKind::Ref { expr: inner, mutable }, ty, span)
            }
            ast::Expr::Paren(p) => match p.expr() {
                Some(inner) => self.expr_hinted(&inner, &hint),
                None => self.err(span),
            },
            ast::Expr::Tuple(t) => {
                // the elements of a tuple that is expected to hold pointers to `dyn` values
                let wanted = match hint.map(|h| self.shallow(&h)) {
                    Some(Ty::Adt(id, args)) if self.resolver.tuple_type(args.len()) == Some(id) => {
                        args
                    }
                    _ => Vec::new(),
                };
                let wanted = if wanted.len() == t.exprs().count() { wanted } else { Vec::new() };
                let fields: Vec<ExprId> = t
                    .exprs()
                    .enumerate()
                    .map(|(i, e)| match wanted.get(i) {
                        Some(w) if self.wanted_as_written(w) => {
                            let id = self.expr_expecting(&e, Some(w));
                            self.coerce(w, id);
                            id
                        }
                        _ => self.expr(&e),
                    })
                    .collect();
                // an element that was expected to be of a type is of it, or was reported
                let targs: Vec<Ty> = fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| match wanted.get(i) {
                        Some(w) if self.wanted_as_written(w) => w.clone(),
                        _ => self.ty(*f),
                    })
                    .collect();
                let Some(adt) = self.resolver.tuple_type(fields.len()) else {
                    let most = crate::scope::MAX_TUPLE;
                    self.error(span, format!("a tuple has between 2 and {most} elements"));
                    return self.err(span);
                };
                let ty = Ty::Adt(adt, targs.clone());
                self.alloc(ExprKind::Adt { adt, targs, variant: None, fields }, ty, span)
            }
            ast::Expr::Closure(c) => self.closure_expr(c, span, None),
            ast::Expr::Unit(_) => self.alloc(ExprKind::Lit(Lit::Unit), Ty::Unit, span),
            ast::Expr::Array(a) => {
                let elem = self.fresh();
                if a.is_repeat() {
                    let mut it = a.exprs();
                    let value = self.expr_opt(it.next(), span);
                    self.coerce(&elem, value);
                    let len = match crate::consteval::lower(it.next()) {
                        Some(expr) => {
                            self.eval_local_const(&expr, Some(IntTy::Usize)).and_then(|v| match v {
                                Lit::Int(n) => u64::try_from(n)
                                    .map_err(|_| "an array length cannot be negative".to_string()),
                                _ => Err("an array length must be an integer".to_string()),
                            })
                        }
                        None => Err("an array length must be a constant expression".to_string()),
                    };
                    let len = match len {
                        Ok(len) => len,
                        Err(message) => {
                            self.error(span, message);
                            return self.err(span);
                        }
                    };
                    self.obligations.push(Obligation::RepeatCopy(elem.clone(), self.espan(value)));
                    let ty = Ty::Array(Box::new(elem), len);
                    return self.alloc(ExprKind::Repeat(value, len), ty, span);
                }
                // the elements of an array that is expected to hold pointers to `dyn` values
                let hinted = match hint.map(|h| self.shallow(&h)) {
                    Some(Ty::Array(wanted, _)) => self.infer.unify(&elem, &wanted),
                    _ => false,
                };
                let ids: Vec<ExprId> = a
                    .exprs()
                    .map(|e| {
                        let id = if hinted {
                            self.expr_expecting(&e, Some(&elem))
                        } else {
                            self.expr(&e)
                        };
                        self.coerce(&elem, id);
                        id
                    })
                    .collect();
                let ty = Ty::Array(Box::new(elem), ids.len() as u64);
                self.alloc(ExprKind::Array(ids), ty, span)
            }
            ast::Expr::Range(r) => self.range_value(r, span),
        }
    }

    /// `a..b` or `a..=b` as a value: a `core::Range` or `core::RangeInclusive`, which are
    /// iterators. A range in a `for` header or an index does not come here.
    pub(super) fn range_value(&mut self, r: &ast::RangeExpr, span: Span) -> ExprId {
        let (Some(start_ast), Some(end_ast)) = (r.start(), r.end()) else {
            self.error(span, "a range used as a value needs both its bounds: `a..b` or `a..=b`");
            return self.err(span);
        };
        let start = self.expr(&start_ast);
        let end = self.expr(&end_ast);
        let ty = self.ty(start);
        self.coerce(&ty, end);
        self.obligations.push(Obligation::Integer(ty.clone(), self.espan(start)));
        let inclusive = r.is_inclusive();
        let name = if inclusive { "RangeInclusive" } else { "Range" };
        let Some(adt) = self.resolver.core_type(name) else {
            self.error(span, format!("`core::{name}` is missing"));
            return self.err(span);
        };
        let mut fields = vec![start, end];
        if inclusive {
            fields.push(self.alloc(ExprKind::Lit(Lit::Bool(false)), Ty::Bool, span));
        }
        let targs = vec![ty];
        let rty = Ty::Adt(adt, targs.clone());
        self.alloc(ExprKind::Adt { adt, targs, variant: None, fields }, rty, span)
    }

    pub(super) fn literal(&mut self, l: &ast::Literal, span: Span) -> ExprId {
        let kind = match l.kind() {
            Ok(k) => k,
            Err(msg) => {
                self.error(span, msg);
                return self.err(span);
            }
        };
        let ty = match kind {
            ast::LiteralKind::Int { value, suffix } => {
                return self.int_literal_val(value, suffix.as_deref(), false, span);
            }
            ast::LiteralKind::Float { ref suffix, value } => match suffix.as_deref() {
                Some("f32") => Ty::Float(FloatTy::F32),
                Some(_) => Ty::Float(FloatTy::F64),
                None => {
                    let ty = self.infer.fresh(VarKind::Float);
                    // it may turn out to be an `f32`, which holds less
                    if (value as f32).is_infinite() {
                        self.obligations.push(Obligation::FloatRange(ty.clone(), span));
                    }
                    ty
                }
            },
            ast::LiteralKind::String(_) => Ty::Str,
            ast::LiteralKind::CString(_) => Ty::ptr(Ty::U8),
            ast::LiteralKind::Char(_) => Ty::Char,
            ast::LiteralKind::Byte(_) => Ty::U8,
            ast::LiteralKind::Bool(_) => Ty::Bool,
        };
        self.alloc(ExprKind::Lit(lit_value(kind)), ty, span)
    }

    /// An integer literal, with the sign that precedes it.
    pub(super) fn int_literal_val(
        &mut self,
        value: u128,
        suffix: Option<&str>,
        negative: bool,
        span: Span,
    ) -> ExprId {
        let ty = match suffix {
            Some(s) => match IntTy::from_name(s) {
                Some(i) => Ty::Int(i),
                None => {
                    self.error(span, format!("invalid integer suffix `{s}`"));
                    Ty::Error
                }
            },
            None => self.infer.fresh(VarKind::Int),
        };
        // every integer type is narrower than 128 bits, so this magnitude is out of range
        // for all of them and the conversion only has to keep it out of range
        let magnitude = i128::try_from(value).unwrap_or(i128::MAX);
        let value = if negative { -magnitude } else { magnitude };
        self.obligations.push(Obligation::LitRange(value, ty.clone(), span));
        self.alloc(ExprKind::Lit(Lit::Int(value)), ty, span)
    }

    // --- paths ------------------------------------------------------------------------------

    pub(super) fn head_targs(
        &mut self,
        adt: DefId,
        args: &Option<ast::GenericArgs>,
        span: Span,
    ) -> Vec<Ty> {
        let Some(args) = args else { return Vec::new() };
        let tys: Vec<Ty> = args.types().map(|t| self.ast_ty(Some(t))).collect();
        let arity = self.env.adt(adt).map_or(0, |a| a.generics.len());
        if tys.len() != arity {
            self.error(span, format!("expected {arity} generic argument(s), found {}", tys.len()));
            return Vec::new();
        }
        tys
    }

    /// The type arguments of the enum a path to one of its variants names. Those written on
    /// the variant, `Some::<i64>` or `Shape::Circle::<f32>`, are the enum's, as
    /// `Option::<i64>::Some` gives them; `settled` says the type before the variant has
    /// them already (written out, or as `Self` or an alias), and then they are given twice.
    pub(super) fn variant_head(
        &mut self,
        adt: DefId,
        variant: &Seg,
        head: Vec<Ty>,
        settled: bool,
    ) -> Vec<Ty> {
        if variant.args.is_none() {
            return head;
        }
        if settled {
            let msg = format!(
                "the type of variant `{}` has its generic arguments already; remove those on the variant",
                variant.name
            );
            self.error(variant.span, msg);
            return head;
        }
        self.head_targs(adt, &variant.args, variant.span)
    }

    /// A type alias where a value is made or a function called, `Point { .. }`,
    /// `ByName::new()`: the struct or enum it stands for, with the type arguments the alias
    /// gives it. The alias's own parameters are the arguments the path gives, or are worked
    /// out. `None` when `id` is no alias; `Some(None)` when it stands for another kind of
    /// type, which is reported.
    pub(super) fn alias_head(
        &mut self,
        id: DefId,
        args: &Option<ast::GenericArgs>,
        span: Span,
    ) -> Option<Option<(DefId, Vec<Ty>)>> {
        let alias = self.resolver.alias(id)?;
        let given: Vec<Ty> =
            args.iter().flat_map(|a| a.types()).map(|t| self.ast_ty(Some(t))).collect();
        let arity = alias.generics.len();
        let params: Vec<Ty> = if given.is_empty() {
            (0..arity).map(|_| self.fresh()).collect()
        } else if given.len() == arity {
            given
        } else {
            self.error(
                span,
                format!(
                    "type alias `{}` takes {arity} generic argument(s), found {}",
                    alias.name,
                    given.len()
                ),
            );
            return Some(None);
        };
        match alias.ty.subst(&params) {
            Ty::Adt(adt, targs) => Some(Some((adt, targs))),
            Ty::Error => Some(None),
            other => {
                let msg = format!(
                    "type alias `{}` stands for `{}`, which is not a struct or an enum; use `{}` itself here",
                    alias.name,
                    self.show(&other),
                    self.show(&other)
                );
                self.error(span, msg);
                Some(None)
            }
        }
    }

    pub(super) fn value_in(&mut self, id: DefId, seg: &Seg, head: Vec<Ty>) -> PathRes {
        self.add_ref(seg.span, Symbol::Def(id));
        if self.env.static_sig(id).is_some() {
            PathRes::Static(id)
        } else if self.env.fn_sig(id).is_some() {
            PathRes::Fn(id, head, seg.args.clone())
        } else {
            PathRes::Const(id, head)
        }
    }

    pub(super) fn resolve_path(&mut self, path: &ast::Path) -> PathRes {
        let segs = segments(path);
        let full = sp(path.syntax());
        if segs.is_empty() {
            return PathRes::Err;
        }
        if segs.len() == 1 {
            let s = &segs[0];
            if let Some(local) = self.lookup(&s.name) {
                if let Some(&depth) = self.const_scope_depth.last() {
                    let in_const_scope =
                        self.scopes[depth..].iter().any(|sc| sc.values().any(|&id| id == local));
                    if !in_const_scope {
                        self.error(
                            s.span,
                            format!(
                                "cannot use runtime variable `{}` inside a `const` block",
                                s.name
                            ),
                        );
                    }
                }
                self.touch(local);
                self.refs.push(PendingRef {
                    span: s.span,
                    target: RefTarget::Local(local),
                    decl: false,
                });
                return PathRes::Local(local);
            }
            if let Some((ty, lit)) = self.lookup_local_const(&s.name) {
                return PathRes::Lit(lit.clone(), ty.clone());
            }
            if s.name == "Self"
                && let Some(Ty::Adt(id, args)) = self.self_ty.clone()
            {
                self.add_ref(s.span, Symbol::Def(id));
                return PathRes::Adt(id, args);
            }
            match self.resolver.value_named(&s.name) {
                Some(Res::Value(id)) => return self.value_in(id, s, Vec::new()),
                Some(Res::Variant(adt, idx)) => {
                    self.add_ref(s.span, Symbol::Variant(adt, idx));
                    let head = self.variant_head(adt, s, Vec::new(), false);
                    return PathRes::Variant(adt, idx, head);
                }
                _ => {}
            }
            if BUILTIN_FNS.contains(&s.name.as_str()) {
                self.add_ref(s.span, Symbol::Builtin(s.name.clone()));
                return PathRes::Builtin(s.name.clone(), s.args.clone());
            }
            if let Some(id) = self.resolver.type_named(&s.name) {
                self.add_ref(s.span, Symbol::Def(id));
                if self.env.trait_def(id).is_some() {
                    let msg = format!(
                        "`{}` is a trait, not a value; call one of its methods, as in `{}::name(..)`",
                        s.name, s.name
                    );
                    self.error(s.span, msg);
                    return PathRes::Err;
                }
                return match self.alias_head(id, &s.args, s.span) {
                    Some(Some((adt, targs))) => PathRes::Adt(adt, targs),
                    Some(None) => PathRes::Err,
                    None => {
                        let targs = self.head_targs(id, &s.args, s.span);
                        PathRes::Adt(id, targs)
                    }
                };
            }
            if s.name == "self" {
                self.error(s.span, "`self` is only available in methods with a `self` parameter");
            } else {
                let hint = {
                    let locals =
                        self.scopes.iter().flat_map(|scope| scope.keys().map(String::as_str));
                    self.env.read_interface(&self.scope.path);
                    let items =
                        self.scope.values.keys().chain(self.scope.types.keys()).map(String::as_str);
                    let builtins = BUILTIN_FNS.iter().copied().chain(["Some", "None", "Ok", "Err"]);
                    crate::ty::did_you_mean(&s.name, locals.chain(items).chain(builtins))
                };
                self.coded(
                    s.span,
                    format!("cannot find `{}` in this scope{hint}", s.name),
                    Code::UnknownName,
                    &s.name,
                );
            }
            return PathRes::Err;
        }

        let names: Vec<String> = segs.iter().map(|s| s.name.clone()).collect();
        if let [ty, name] = names.as_slice()
            && let Some(primitive) = crate::ty::primitive_type(ty)
            && self.resolver.type_named(ty).is_none()
        {
            if let Some((lit, ty)) = crate::consteval::primitive_const(ty, name) {
                return PathRes::Lit(lit, ty);
            }
            if let Some(method) = self.env.prim_method(&primitive, name)
                && self.env.fn_sig(method).is_some_and(|sig| sig.self_kind.is_none())
            {
                self.check_method_visible(method, segs[1].span);
                return self.value_in(method, &segs[1], Vec::new());
            }
            if !self.const_traits(name).is_empty()
                && let Some(found) = self.type_const(&primitive, name, None, segs[1].span)
            {
                return self.use_trait_const(found, segs[1].span);
            }
            if let Some((method, head)) = self.trait_method(&primitive, name, segs[1].span) {
                return self.value_in(method, &segs[1], head);
            }
            let kind = if primitive == Ty::Str { "associated function" } else { "constant" };
            self.error(full, format!("`{ty}` has no {kind} named `{name}`"));
            return PathRes::Err;
        }
        // a function of a type parameter, which its bounds give it, or of the type an impl
        // is for when that is not a struct or an enum
        let of_param = match self.sig.generics.iter().position(|g| *g == names[0]) {
            Some(i) => Some(Ty::Param(i as u32)),
            None if names[0] == "Self" => {
                self.self_ty.clone().filter(|t| !matches!(t, Ty::Adt(..)))
            }
            None => None,
        };
        if let (Some(ty), [_, member]) = (of_param, segs.as_slice()) {
            self.add_ref(segs[0].span, Symbol::TypeParam);
            let constant = match &ty {
                Ty::Param(_) => self.bound_const(&ty, &member.name, None, member.span),
                other if !self.const_traits(&member.name).is_empty() => {
                    self.type_const(other, &member.name, None, member.span).map(Some)
                }
                _ => None,
            };
            if let Some(constant) = constant {
                return match constant {
                    Some(found) => self.use_trait_const(found, member.span),
                    None => PathRes::Err,
                };
            }
            let found = match &ty {
                Ty::Param(_) => self.bound_method(&ty, &member.name, member.span),
                other => match self.env.prim_method(other, &member.name) {
                    Some(method) => Some((method, Vec::new())),
                    None => self.trait_method(other, &member.name, member.span),
                },
            };
            return match found {
                Some((method, head)) => self.value_in(method, member, head),
                None => {
                    let constant = Self::constant_like(&member.name);
                    let traits = match constant {
                        true => self.const_traits(&member.name),
                        false => self.env.method_traits(self.file, &member.name),
                    };
                    let hint = match (&ty, traits.first()) {
                        (Ty::Param(_), Some(tr)) => {
                            let tr = self.env.trait_def(*tr).map_or("?", |t| t.name.as_str());
                            format!("; add the bound `{}: {tr}`", self.show(&ty))
                        }
                        _ => String::new(),
                    };
                    let hint = if constant && hint.is_empty() {
                        crate::ty::did_you_mean(&member.name, self.bound_const_names(&ty))
                    } else {
                        hint
                    };
                    let msg = format!(
                        "no {} named `{}` found for type `{}`{hint}",
                        if constant { "constant" } else { "function" },
                        member.name,
                        self.show(&ty)
                    );
                    self.error(member.span, msg);
                    PathRes::Err
                }
            };
        }
        let (adt, adt_seg, self_head): (DefId, usize, Option<Vec<Ty>>) = if names[0] == "Self" {
            match self.self_ty.clone() {
                Some(Ty::Adt(id, args)) => (id, 0, Some(args)),
                _ => {
                    self.error(segs[0].span, "`Self` is only available inside an `impl` block");
                    return PathRes::Err;
                }
            }
        } else {
            let (pkg, used) = self.resolver.package_prefix(&names);
            match pkg {
                Some(pkg) => {
                    for s in &segs[..used] {
                        self.add_ref(s.span, Symbol::Package(pkg.clone()));
                    }
                    let rest = &segs[used..];
                    match rest.len() {
                        0 => {
                            self.error(full, "expected a value, found a package");
                            return PathRes::Err;
                        }
                        1 => {
                            let s = &rest[0];
                            match self.resolver.in_package(&pkg, &s.name, false) {
                                Ok(Some(id)) => return self.value_in(id, s, Vec::new()),
                                Err(msg) => {
                                    self.error(s.span, msg);
                                    return PathRes::Err;
                                }
                                Ok(None) => {}
                            }
                            match self.resolver.in_package(&pkg, &s.name, true) {
                                Ok(Some(id)) => {
                                    self.add_ref(s.span, Symbol::Def(id));
                                    return match self.alias_head(id, &s.args, s.span) {
                                        Some(Some((adt, targs))) => PathRes::Adt(adt, targs),
                                        Some(None) => PathRes::Err,
                                        None => {
                                            let targs = self.head_targs(id, &s.args, s.span);
                                            PathRes::Adt(id, targs)
                                        }
                                    };
                                }
                                Err(msg) => self.error(s.span, msg),
                                Ok(None) => self.error(
                                    s.span,
                                    format!(
                                        "cannot find `{}` in package `{}`",
                                        s.name,
                                        pkg.replace('/', "::")
                                    ),
                                ),
                            }
                            return PathRes::Err;
                        }
                        2 => match self.resolver.in_package(&pkg, &rest[0].name, true) {
                            Ok(Some(id)) => (id, used, None),
                            Ok(None) => {
                                let message = self
                                    .resolver
                                    .not_imported(&pkg, &rest[0].name)
                                    .unwrap_or_else(|| {
                                        format!(
                                            "cannot find type `{}` in package `{}`",
                                            rest[0].name,
                                            pkg.replace('/', "::")
                                        )
                                    });
                                self.error(rest[0].span, message);
                                return PathRes::Err;
                            }
                            Err(msg) => {
                                self.error(rest[0].span, msg);
                                return PathRes::Err;
                            }
                        },
                        _ => {
                            let message = rest
                                .first()
                                .and_then(|next| self.resolver.not_imported(&pkg, &next.name))
                                .unwrap_or_else(|| {
                                    format!("cannot resolve `{}`", names.join("::"))
                                });
                            self.error(full, message);
                            return PathRes::Err;
                        }
                    }
                }
                None => match self.resolver.type_named(&names[0]) {
                    Some(id) => (id, 0, None),
                    None => {
                        let name = names[0].clone();
                        if matches!(name.as_str(), "std" | "alloc")
                            && self.rust_library_path(&segs, &names)
                        {
                            return PathRes::Err;
                        }
                        self.coded(
                            segs[0].span,
                            format!("cannot find type or package `{name}`"),
                            Code::UnknownName,
                            &name,
                        );
                        return PathRes::Err;
                    }
                },
            }
        };
        if segs.len() != adt_seg + 2 {
            self.error(full, format!("cannot resolve `{}`", names.join("::")));
            return PathRes::Err;
        }
        self.add_ref(segs[adt_seg].span, Symbol::Def(adt));
        // `Alias::new()`: the type the alias stands for
        let (adt, self_head) = match self_head {
            Some(head) => (adt, Some(head)),
            None => match self.alias_head(adt, &segs[adt_seg].args, segs[adt_seg].span) {
                Some(Some((adt, targs))) => (adt, Some(targs)),
                Some(None) => return PathRes::Err,
                None => (adt, None),
            },
        };
        let env = self.env;
        if let Some(tr) = env.trait_def(adt) {
            // `Trait::method`: which type's method it is shows in how it is called
            let member = &segs[adt_seg + 1];
            if tr.consts.iter().any(|c| c.name == member.name) {
                return self.named_trait_const(adt, member);
            }
            return match tr.methods.get(&member.name) {
                Some(m) => self.value_in(*m, member, Vec::new()),
                None => {
                    let hint = crate::ty::did_you_mean(
                        &member.name,
                        tr.methods.keys().map(String::as_str),
                    );
                    let msg =
                        format!("trait `{}` has no method named `{}`{hint}", tr.name, member.name);
                    self.error(member.span, msg);
                    PathRes::Err
                }
            };
        }
        let settled = self_head.is_some() || segs[adt_seg].args.is_some();
        let head = match self_head {
            Some(h) => h,
            None => self.head_targs(adt, &segs[adt_seg].args, segs[adt_seg].span),
        };
        let member = &segs[adt_seg + 1];
        let Some(adt_def) = env.adt(adt) else { return PathRes::Err };
        if let Some(idx) = adt_def.variants().iter().position(|v| v.name == member.name) {
            self.add_ref(member.span, Symbol::Variant(adt, idx as u32));
            let head = self.variant_head(adt, member, head, settled);
            return PathRes::Variant(adt, idx as u32, head);
        }
        if let Some(m) = env.method(adt, &member.name) {
            self.check_method_visible(m, member.span);
            return self.value_in(m, member, head);
        }
        // a function a trait in scope gives the type
        let arity = adt_def.generics.len();
        let targs =
            if head.len() == arity { head } else { (0..arity).map(|_| self.fresh()).collect() };
        if !self.const_traits(&member.name).is_empty()
            && let Some(found) =
                self.type_const(&Ty::Adt(adt, targs.clone()), &member.name, None, member.span)
        {
            return self.use_trait_const(found, member.span);
        }
        if let Some((m, impl_targs)) =
            self.trait_method(&Ty::Adt(adt, targs), &member.name, member.span)
        {
            return self.value_in(m, member, impl_targs);
        }
        self.error(
            member.span,
            format!(
                "no variant or associated function named `{}` found for type `{}`",
                member.name, adt_def.name
            ),
        );
        PathRes::Err
    }

    /// The method named `name` that a trait in scope gives values of type `ty`, with the
    /// type arguments of the impl it comes from. Two traits that both have one are reported.
    pub(super) fn trait_method(
        &mut self,
        ty: &Ty,
        name: &str,
        span: Span,
    ) -> Option<(DefId, Vec<Ty>)> {
        let env = self.env;
        let head = crate::scope::head_key(ty)?;
        let viewer = env.owner_of(self.file);
        let mut found: Vec<(DefId, Vec<&crate::scope::ImplDef>)> = Vec::new();
        for trait_id in env.method_traits(self.file, name) {
            let mut matching = Vec::new();
            for imp in env.impls_for(trait_id, &head, viewer) {
                // only a try: whatever it binds is undone
                let snapshot = self.infer.snapshot();
                let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
                if self.infer.unify(&imp.self_ty.subst(&vars), ty) {
                    matching.push(imp);
                }
                self.infer.restore(snapshot);
            }
            if !matching.is_empty() {
                found.push((trait_id, matching));
            }
        }
        let Some((trait_id, matching)) = found.first() else {
            // no impl: `==`, ordering, hashing and printing are derived for every type, and
            // so are the methods of their traits
            let derived = env.method_traits(self.file, name).into_iter().find(|tr| {
                env.lang_trait(*tr).is_some_and(|lang| lang.derived() && lang.method() == name)
            })?;
            let declared = *env.trait_def(derived)?.methods.get(name)?;
            return Some((declared, vec![ty.clone()]));
        };
        let imp = matching[0];
        if let [(a, _), (b, _), ..] = found.as_slice() {
            let trait_name = |id: &DefId| env.trait_def(*id).map_or("?", |t| t.name.as_str());
            let msg = format!(
                "`{name}` is a method of both `{}` and `{}` here; say which one, as in `{}::{name}(..)`",
                trait_name(a),
                trait_name(b),
                trait_name(a),
            );
            self.error(span, msg);
        }
        if matching.len() > 1 {
            // a trait the type implements more than once, with different arguments: the
            // arguments of the call say which impl it is
            let tr = env.trait_def(*trait_id)?;
            let mut head = vec![ty.clone()];
            head.extend((1..tr.generics.len()).map(|_| self.fresh()));
            return Some((*tr.methods.get(name)?, head));
        }
        let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
        self.infer.unify(&imp.self_ty.subst(&vars), ty);
        if let Some(method) = imp.methods.get(name) {
            return Some((*method, vars));
        }
        // the impl leaves the method to the trait: the trait's body, for this type
        let declared = *env.trait_def(imp.trait_ref.trait_id)?.methods.get(name)?;
        let mut head = vec![ty.clone()];
        head.extend(imp.trait_ref.args.iter().map(|a| a.subst(&vars)));
        Some((declared, head))
    }

    /// A destructor runs exactly once, when its value goes out of scope.
    pub(super) fn reject_destructor(&mut self, f: DefId, span: Span) {
        if let Some(adt) = self.env.destructor_owner(f) {
            let msg = format!(
                "the destructor of `{}` cannot be called explicitly; it runs when the value goes \
                 out of scope",
                adt.name
            );
            self.error(span, msg);
        }
    }

    pub(super) fn check_method_visible(&mut self, method: DefId, span: Span) {
        if let Some(sig) = self.env.fn_sig(method)
            && !sig.is_pub
            && sig.package != self.scope.path
        {
            let name = sig.name.clone();
            self.coded(span, format!("method `{name}` is private"), Code::Private, &name);
        }
        if let Some(c) = self.env.const_sig(method)
            && !c.is_pub
            && self.env.scope_of(method.file).is_some_and(|s| s.path != self.scope.path)
        {
            let name = c.name.clone();
            self.coded(span, format!("constant `{name}` is private"), Code::Private, &name);
        }
    }

    pub(super) fn instantiate(
        &mut self,
        sig: &FnSig,
        head: &[Ty],
        own: &Option<ast::GenericArgs>,
        span: Span,
    ) -> Vec<Ty> {
        let parent_arity = sig.impl_arity as usize;
        let mut targs = Vec::with_capacity(sig.generics.len());
        for i in 0..sig.generics.len() {
            if i < parent_arity && head.len() == parent_arity {
                targs.push(head[i].clone());
            } else {
                targs.push(self.fresh());
            }
        }
        if let Some(ga) = own {
            let tys: Vec<Ty> = ga.types().map(|t| self.ast_ty(Some(t))).collect();
            let own_n = sig.generics.len() - parent_arity.min(sig.generics.len());
            if tys.len() != own_n {
                self.error(
                    span,
                    format!(
                        "`{}` takes {own_n} generic argument(s) but {} were supplied",
                        sig.name,
                        tys.len()
                    ),
                );
            } else {
                for (i, t) in tys.into_iter().enumerate() {
                    targs[parent_arity + i] = t;
                }
            }
        }
        targs
    }

    pub(super) fn adt_targs(&mut self, adt: DefId, head: Vec<Ty>) -> Vec<Ty> {
        let arity = self.env.adt(adt).map_or(0, |a| a.generics.len());
        if head.len() == arity { head } else { (0..arity).map(|_| self.fresh()).collect() }
    }

    pub(super) fn path_expr(&mut self, p: &ast::PathExpr, span: Span) -> ExprId {
        let Some(path) = p.path() else { return self.err(span) };
        let env = self.env;
        match self.resolve_path(&path) {
            PathRes::Local(l) => {
                let ty = self.locals[l as usize].ty.clone();
                self.alloc(ExprKind::Local(l), ty, span)
            }
            PathRes::Fn(id, head, own) => {
                let Some(sig) = env.fn_sig(id) else { return self.err(span) };
                if sig.unchecked || sig.is_extern {
                    self.require_unchecked(span, "taking the address of an unchecked function");
                }
                self.reject_destructor(id, span);
                let targs = self.instantiate(sig, &head, &own, span);
                let ty = self.sig_ty(sig, &sig.fn_ptr_ty(), &targs);
                self.require_bounds(sig, &targs, span);
                let expr = self.alloc(ExprKind::FnRef(id, targs), ty, span);
                if sig.trait_decl.is_some() {
                    self.trait_calls.push(expr);
                }
                expr
            }
            PathRes::Const(id, head) => {
                let Some(c) = env.const_sig(id) else { return self.err(span) };
                if !c.generics.is_empty() {
                    let mut targs = head;
                    while targs.len() < c.generics.len() {
                        targs.push(self.fresh());
                    }
                    targs.truncate(c.generics.len());
                    if let Some(init) = c.init.as_deref() {
                        self.require_bounds(init, &targs, span);
                    }
                    let ty = c.ty.subst(&targs);
                    let ty = self.norm(&ty);
                    return self.alloc(ExprKind::GenericConst(id, targs), ty, span);
                }
                if c.eval_in_mir {
                    return self.alloc(ExprKind::ConstData(id), c.ty.clone(), span);
                }
                if matches!(c.ty, Ty::Adt(..) | Ty::Array(..) | Ty::Slice(_, false)) {
                    if c.aggregate.is_none() {
                        // its definition says why
                        return self.err(span);
                    }
                    return self.alloc(ExprKind::ConstData(id), c.ty.clone(), span);
                }
                match &c.value {
                    Some(value) => self.alloc(ExprKind::Lit(value.clone()), c.ty.clone(), span),
                    // its definition says why
                    None => self.err(span),
                }
            }
            PathRes::Static(id) => {
                if self.in_const > 0 {
                    self.error(span, "cannot read a `static` in a constant context");
                }
                self.static_place(id, span)
            }
            PathRes::Variant(adt, idx, head) => {
                let Some(def) = env.adt(adt) else { return self.err(span) };
                let variant = &def.variants()[idx as usize];
                let targs = self.adt_targs(adt, head);
                let adt_ty = Ty::Adt(adt, targs.clone());
                match variant.kind {
                    VariantKind::Unit => self.alloc(
                        ExprKind::Adt { adt, targs, variant: Some(idx), fields: Vec::new() },
                        adt_ty,
                        span,
                    ),
                    VariantKind::Tuple => {
                        let params = variant.fields.iter().map(|f| f.ty.subst(&targs)).collect();
                        let ty = Ty::FnPtr(params, Box::new(adt_ty));
                        self.alloc(
                            ExprKind::VariantCtor { adt, targs, variant: Some(idx) },
                            ty,
                            span,
                        )
                    }
                    VariantKind::Record => {
                        self.error(
                            span,
                            format!(
                                "variant `{}` has named fields; construct it with `{} {{ .. }}`",
                                variant.name, variant.name
                            ),
                        );
                        self.err(span)
                    }
                }
            }
            PathRes::Adt(id, head) => {
                // the name of a tuple struct is the function that constructs it
                if let Some(def) = env.adt(id).filter(|a| a.tuple) {
                    self.require_constructor(def, span);
                    let targs = self.adt_targs(id, head);
                    let params = def.struct_fields().iter().map(|f| f.ty.subst(&targs)).collect();
                    let ty = Ty::FnPtr(params, Box::new(Ty::Adt(id, targs.clone())));
                    return self.alloc(
                        ExprKind::VariantCtor { adt: id, targs, variant: None },
                        ty,
                        span,
                    );
                }
                if env.adt(id).is_some_and(|a| a.is_unit_struct()) {
                    let targs = self.adt_targs(id, head);
                    let ty = Ty::Adt(id, targs.clone());
                    return self.alloc(
                        ExprKind::Adt { adt: id, targs, variant: None, fields: Vec::new() },
                        ty,
                        span,
                    );
                }
                let name = env.adt(id).map_or(String::new(), |a| a.name.clone());
                self.error(span, format!("expected a value, found type `{name}`"));
                self.err(span)
            }
            PathRes::Builtin(name, _) => {
                self.error(span, format!("built-in function `{name}` must be called"));
                self.err(span)
            }
            PathRes::Lit(lit, ty) => self.alloc(ExprKind::Lit(lit), ty, span),
            PathRes::Err => self.err(span),
        }
    }

    /// A tuple struct is constructed only where all of its fields can be written.
    pub(super) fn require_constructor(&mut self, def: &crate::scope::AdtDef, span: Span) {
        if def.package != self.scope.path && def.struct_fields().iter().any(|f| !f.is_pub) {
            let name = def.name.clone();
            self.coded(
                span,
                format!("the constructor of `{name}` is private: a field of it is not `pub`"),
                Code::Private,
                &name,
            );
        }
    }

    pub(super) fn struct_expr(
        &mut self,
        s: &ast::StructExpr,
        span: Span,
        hint: Option<Ty>,
    ) -> ExprId {
        let Some(path) = s.path() else { return self.err(span) };
        let env = self.env;
        let (adt, variant, head) = match self.resolve_path(&path) {
            PathRes::Adt(id, head) => (id, None, head),
            PathRes::Variant(id, idx, head) => (id, Some(idx), head),
            PathRes::Err => {
                for f in s.fields() {
                    if !self.cfg_keeps(f.syntax(), "a field of a struct literal") {
                        continue;
                    }
                    if let Some(e) = f.expr() {
                        self.expr(&e);
                    }
                }
                if let Some(e) = s.base().and_then(|b| b.expr()) {
                    self.expr(&e);
                }
                return self.err(span);
            }
            _ => {
                self.error(sp(path.syntax()), "expected a struct or variant name");
                return self.err(span);
            }
        };
        let Some(def) = env.adt(adt) else { return self.err(span) };
        if variant.is_none() && def.is_enum() {
            self.error(
                sp(path.syntax()),
                format!(
                    "`{}` is an enum; name a variant such as `{}::Variant`",
                    def.name, def.name
                ),
            );
            return self.err(span);
        }
        let targs = self.adt_targs(adt, head);
        self.meet_hint(adt, &targs, hint.as_ref());
        if variant.is_none() && def.is_schema_newtype() {
            self.error(
                span,
                format!(
                    "schema newtype `{}` must be constructed with `{}::parse(..)`",
                    def.name, def.name
                ),
            );
        }
        let decl = def.fields(variant);
        let foreign = def.package != self.scope.path;
        let mut values: Vec<Option<ExprId>> = vec![None; decl.len()];
        for f in s.fields() {
            if !self.cfg_keeps(f.syntax(), "a field of a struct literal") {
                continue;
            }
            let Some(name_ref) = f.name_ref() else { continue };
            let name = name_ref.text();
            let fspan = sp(name_ref.syntax());
            // the type of the field is what its value is expected to be
            let wanted = decl.iter().find(|d| d.name == name).map(|d| d.ty.subst(&targs));
            let value = match f.expr() {
                Some(e) => self.expr_expecting(&e, wanted.as_ref()),
                None => match self.lookup(&name) {
                    Some(l) => {
                        self.touch(l);
                        self.refs.push(PendingRef {
                            span: fspan,
                            target: RefTarget::Local(l),
                            decl: false,
                        });
                        let ty = self.locals[l as usize].ty.clone();
                        self.alloc(ExprKind::Local(l), ty, fspan)
                    }
                    None => {
                        self.coded(
                            fspan,
                            format!("cannot find `{name}` in this scope"),
                            Code::UnknownName,
                            &name,
                        );
                        self.err(fspan)
                    }
                },
            };
            let Some(index) = decl.iter().position(|d| d.name == name) else {
                self.error(fspan, format!("`{}` has no field named `{name}`", def.name));
                continue;
            };
            self.refs.push(PendingRef {
                span: fspan,
                target: RefTarget::Field(adt, variant, index as u32, decl[index].ty.subst(&targs)),
                decl: false,
            });
            if f.expr().is_none() {
                self.shorthands.insert(fspan);
            }
            if foreign && !decl[index].is_pub {
                self.coded(
                    fspan,
                    format!("field `{name}` of `{}` is private", def.name),
                    Code::Private,
                    &name,
                );
            }
            let expected = decl[index].ty.subst(&targs);
            self.coerce(&expected, value);
            if values[index].is_some() {
                self.error(fspan, format!("field `{name}` is specified more than once"));
            }
            values[index] = Some(value);
        }
        if let Some(base) = s.base() {
            let bspan = sp(base.syntax());
            let ty = Ty::Adt(adt, targs.clone());
            let base_expr = match base.expr() {
                Some(e) => {
                    let id = self.expr(&e);
                    self.coerce(&ty, id);
                    id
                }
                None => self.err(bspan),
            };
            if variant.is_some() {
                self.error(bspan, "`..` takes the other fields of a struct; an enum variant must name all of its fields");
                return self.alloc(ExprKind::Error, ty, span);
            }
            if foreign {
                let private: Vec<&str> = decl
                    .iter()
                    .zip(&values)
                    .filter(|(d, v)| v.is_none() && !d.is_pub)
                    .map(|(d, _)| d.name.as_str())
                    .collect();
                if !private.is_empty() {
                    self.error(
                        bspan,
                        format!(
                            "`..` cannot take the private field{} `{}` of `{}`",
                            if private.len() == 1 { "" } else { "s" },
                            private.join("`, `"),
                            def.name
                        ),
                    );
                    return self.alloc(ExprKind::Error, ty, span);
                }
            }
            return self.alloc(
                ExprKind::AdtUpdate { adt, targs, fields: values, base: base_expr },
                ty,
                span,
            );
        }
        let missing: Vec<&str> = decl
            .iter()
            .zip(&values)
            .filter(|(_, v)| v.is_none())
            .map(|(d, _)| d.name.as_str())
            .collect();
        if !missing.is_empty() {
            self.error(
                sp(path.syntax()),
                format!(
                    "missing field{}: `{}`",
                    if missing.len() == 1 { "" } else { "s" },
                    missing.join("`, `")
                ),
            );
            return self.alloc(ExprKind::Error, Ty::Adt(adt, targs), span);
        }
        let fields = values.into_iter().map(|v| v.unwrap()).collect();
        let ty = Ty::Adt(adt, targs.clone());
        self.alloc(ExprKind::Adt { adt, targs, variant, fields }, ty, span)
    }

    // --- control flow -----------------------------------------------------------------------

    pub(super) fn if_expr(&mut self, i: &ast::IfExpr, span: Span, hint: &Option<Ty>) -> ExprId {
        let else_id = |this: &mut Self| -> Option<ExprId> {
            match i.else_branch() {
                Some(ast::ElseBranch::Block(b)) => Some(this.block_hinted(&b, hint)),
                Some(ast::ElseBranch::If(nested)) => {
                    let s = sp(nested.syntax());
                    Some(this.if_expr(&nested, s, hint))
                }
                None => None,
            }
        };
        if let Some(lc) = i.let_cond() {
            let scrutinee = self.let_value(lc.expr(), span);
            let sty = self.ty(scrutinee);
            self.scopes.push(HashMap::new());
            let pat = self.pat(lc.pat(), &sty, None);
            let then = match i.then_branch() {
                Some(b) => self.block_hinted(&b, hint),
                None => self.err(span),
            };
            self.scopes.pop();
            let els = match else_id(self) {
                Some(e) => e,
                None => {
                    self.coerce(&Ty::Unit, then);
                    self.alloc(ExprKind::Lit(Lit::Unit), Ty::Unit, span)
                }
            };
            let ty = self.join(then, els, "`if` and `else`");
            let wild = self.alloc_pat(PatKind::Wild, sty, span);
            let arms = vec![
                Arm { pat, guard: None, body: then },
                Arm { pat: wild, guard: None, body: els },
            ];
            return self.alloc(ExprKind::Match { scrutinee, arms }, ty, span);
        }
        let cond = self.expr_opt(i.cond(), span);
        self.coerce(&Ty::Bool, cond);
        let then = match i.then_branch() {
            Some(b) => self.block_hinted(&b, hint),
            None => self.err(span),
        };
        let els = else_id(self);
        let ty = match els {
            Some(e) => self.join(then, e, "`if` and `else`"),
            None => {
                self.coerce(&Ty::Unit, then);
                Ty::Unit
            }
        };
        self.alloc(ExprKind::If { cond, then, els }, ty, span)
    }

    /// The value an `if let`, `while let` or `let .. else` matches. `let P = a && b` parses as
    /// matching `a && b`, which is one mistake when `a` is what the pattern was meant for: it is
    /// reported as such, and `a` is matched so that the pattern's names keep their types. The
    /// same goes for `||`.
    fn let_value(&mut self, expr: Option<ast::Expr>, span: Span) -> ExprId {
        let said = self.diags.len();
        let value = self.expr_opt(expr.clone(), span);
        let and = match &expr {
            Some(ast::Expr::Bin(b)) if b.op() == Some(ast::BinaryOp::And) => true,
            Some(ast::Expr::Bin(b)) if b.op() == Some(ast::BinaryOp::Or) => false,
            _ => return value,
        };
        let mut first = value;
        while let ExprKind::Logic { lhs, .. } = self.exprs[first as usize].kind {
            first = lhs;
        }
        // with a `bool` on the left the operator is meant, and any mismatch is an ordinary one
        if matches!(self.shallow(&self.ty(first)), Ty::Bool | Ty::Never | Ty::Error | Ty::Infer(_))
        {
            return value;
        }
        // what was said about the rest follows from reading it without the pattern's names
        self.diags.truncate(said);
        // a second `let` in the chain is where the parser has reported it already
        let reported = expr.is_some_and(|e| {
            e.syntax().descendants().any(|n| {
                n.kind() == SyntaxKind::ERROR
                    && n.first_token().is_some_and(|t| t.kind() == SyntaxKind::LET_KW)
            })
        });
        if !reported {
            let message = if and { ebe_syntax::LET_CHAIN } else { ebe_syntax::LET_ALTERNATIVE };
            self.error(self.espan(value), message);
        }
        first
    }

    pub(super) fn match_expr(
        &mut self,
        m: &ast::MatchExpr,
        span: Span,
        hint: &Option<Ty>,
    ) -> ExprId {
        let scrutinee = self.expr_opt(m.scrutinee(), span);
        let sty = self.ty(scrutinee);
        let mut arms = Vec::new();
        let mut ty: Option<Ty> = None;
        let mut first_body: Option<ExprId> = None;
        for arm in m.arms() {
            if !self.cfg_keeps(arm.syntax(), "a match arm") {
                continue;
            }
            self.scopes.push(HashMap::new());
            let first_pat = self.pats.len() as PatId;
            let pat = self.pat(arm.pat(), &sty, None);
            let guard = arm.guard().map(|g| {
                let id = self.expr(&g);
                self.coerce(&Ty::Bool, id);
                self.guarded.extend(first_pat..self.pats.len() as PatId);
                id
            });
            let body = match arm.expr() {
                Some(e) => self.expr_hinted(&e, hint),
                None => self.err(sp(arm.syntax())),
            };
            self.scopes.pop();
            ty = Some(match first_body {
                None => self.ty(body),
                Some(first) => {
                    let joined = self.join(first, body, "match arms");
                    // keep comparing against the first arm with a real type
                    if self.shallow(&self.ty(first)) == Ty::Never {
                        first_body = Some(body);
                    }
                    joined
                }
            });
            if first_body.is_none() {
                first_body = Some(body);
            }
            arms.push(Arm { pat, guard, body });
        }
        let ty = ty.unwrap_or(Ty::Never);
        let id = self.alloc(ExprKind::Match { scrutinee, arms }, ty, span);
        self.matches.push(id);
        id
    }

    /// Turn an iterable or indexable expression into a `[T]` value.
    pub(super) fn slice_view(&mut self, id: ExprId) -> Option<(ExprId, Ty)> {
        let env = self.env;
        let mut base = self.shallow(&self.ty(id));
        while let Ty::Ref(inner, _) = &base {
            base = self.shallow(inner);
        }
        let span = self.espan(id);
        match base {
            Ty::Slice(elem, _) => {
                let value = self.strip_refs(id);
                Some((value, *elem))
            }
            Ty::Array(elem, _) => {
                let r = self.autoref(id, false);
                let ty = Ty::Slice(elem.clone(), false);
                let call = self.alloc(
                    ExprKind::Call {
                        callee: Callee::Builtin(Builtin::ArrayAsSlice, vec![(*elem).clone()]),
                        args: vec![r],
                    },
                    ty,
                    span,
                );
                self.views.insert(call, id);
                Some((call, *elem))
            }
            Ty::Adt(adt, targs) => {
                let method = env.adt(adt)?.hooks.as_slice?;
                let sig = env.fn_sig(method)?;
                let Ty::Slice(elem, _) = sig.ret.subst(&targs) else { return None };
                if sig.self_kind != Some(SelfKind::Ref) || sig.params.len() != 1 {
                    return None;
                }
                let r = self.autoref(id, false);
                let ty = Ty::Slice(elem.clone(), false);
                let call = self.alloc(
                    ExprKind::Call { callee: Callee::Fn(method, targs), args: vec![r] },
                    ty,
                    span,
                );
                self.views.insert(call, id);
                Some((call, *elem))
            }
            _ => None,
        }
    }

    pub(super) fn for_expr(&mut self, f: &ast::ForExpr, span: Span) -> ExprId {
        let (var_name, var_span, var_mut) = match f.pat() {
            Some(ast::Pat::Ident(p)) => match p.name() {
                Some(n) => (n.text(), sp(n.syntax()), p.is_mut()),
                None => ("_".to_string(), span, false),
            },
            Some(ast::Pat::Wildcard(w)) => ("_".to_string(), sp(w.syntax()), false),
            // any other pattern takes the element apart at the top of the body
            Some(other) => ("_item".to_string(), sp(other.syntax()), false),
            None => ("_".to_string(), span, false),
        };
        let destructure =
            f.pat().filter(|p| !matches!(p, ast::Pat::Ident(_) | ast::Pat::Wildcard(_)));
        let body_of = |this: &mut Self| -> ExprId {
            // `for (a, b) in ..` is `for _item in .. { let (a, b) = _item; .. }`
            let binding = destructure.clone().and_then(|pattern| {
                let item = this.lookup("_item")?;
                let ty = this.locals[item as usize].ty.clone();
                let value = this.alloc(ExprKind::Local(item), ty.clone(), var_span);
                let pat = this.pat(Some(pattern), &ty, None);
                this.check_irrefutable(pat);
                Some(Stmt::Let { pat, init: Some(value) })
            });
            this.loops.push(LoopFrame::new(f.label(), false));
            let body = match f.body() {
                Some(b) => this.block(&b),
                None => this.err(span),
            };
            this.loops.pop();
            this.coerce(&Ty::Unit, body);
            match binding {
                Some(binding) => this.alloc(
                    ExprKind::Block { stmts: vec![binding], tail: Some(body) },
                    Ty::Unit,
                    span,
                ),
                None => body,
            }
        };
        match f.iterable() {
            Some(ast::Expr::Range(r)) => {
                let start = self.expr_opt(r.start(), span);
                let end = self.expr_opt(r.end(), span);
                let ty = self.ty(start);
                self.coerce(&ty, end);
                self.obligations.push(Obligation::Integer(ty.clone(), self.espan(start)));
                self.scopes.push(HashMap::new());
                let var = self.declare(&var_name, ty, var_mut, var_span);
                let body = body_of(self);
                self.scopes.pop();
                self.alloc(
                    ExprKind::ForRange { var, start, end, inclusive: r.is_inclusive(), body },
                    Ty::Unit,
                    span,
                )
            }
            Some(iterable) => {
                let (inner_ast, by_ref) = match &iterable {
                    ast::Expr::Ref(r) => (r.expr(), Some(r.is_mut())),
                    other => (Some(other.clone()), None),
                };
                let it = self.expr_opt(inner_ast, span);
                let Some((slice, elem)) = self.slice_view(it) else {
                    if let Some(looped) = self.for_iterator(f, it, by_ref, span) {
                        return looped;
                    }
                    if !self.shallow(&self.ty(it)).is_error() {
                        let msg = format!(
                            "`{}` cannot be iterated; expected a range, an array, a `[T]`, a type \
                             that implements `AsSlice`, or an `Iterator`",
                            self.show(&self.ty(it))
                        );
                        self.error(self.espan(it), msg);
                    }
                    self.scopes.push(HashMap::new());
                    self.declare(&var_name, Ty::Error, var_mut, var_span);
                    body_of(self);
                    self.scopes.pop();
                    return self.err(span);
                };
                if by_ref == Some(true)
                    && let Some(source) = self.view_source(slice, it, "borrow as mutable")
                {
                    self.check_mutable(source, "borrow as mutable");
                }
                let var_ty = match by_ref {
                    Some(m) => Ty::reference(elem.clone(), m),
                    None => {
                        self.obligations.push(Obligation::IterCopy(elem.clone(), self.espan(it)));
                        elem
                    }
                };
                self.scopes.push(HashMap::new());
                let var = self.declare(&var_name, var_ty, var_mut, var_span);
                let body = body_of(self);
                self.scopes.pop();
                self.alloc(ExprKind::ForEach { var, slice, by_ref, body }, Ty::Unit, span)
            }
            None => self.err(span),
        }
    }

    /// `for pattern in it` over an `Iterator`: the loop takes the iterator and asks it for
    /// one item after another.
    ///
    /// ```text
    /// { let _iter = it; loop { match Iterator::next(&mut _iter) { Some(pattern) => body, _ => break } } }
    /// ```
    ///
    /// `for x in &mut it` advances `it` where it is and leaves it usable afterwards.
    pub(super) fn for_iterator(
        &mut self,
        f: &ast::ForExpr,
        it: ExprId,
        by_ref: Option<bool>,
        span: Span,
    ) -> Option<ExprId> {
        let env = self.env;
        let iterator =
            self.resolver.core_type("Iterator").filter(|t| env.trait_def(*t).is_some())?;
        let ity = self.infer.resolve(&self.ty(it));
        let mut own = ity.clone();
        while let Ty::Ref(inner, _) = own {
            own = *inner;
        }
        let viewer = env.owner_of(self.file);
        let tr = TraitRef { trait_id: iterator, args: Vec::new() };
        // a type that is still open in its parts, as a `Vec` of literals is, is known well
        // enough to say whether it is an iterator
        let known = self.infer.for_display(&own);
        if matches!(known, Ty::Infer(_) | Ty::Error)
            || !traits::implements(env, &self.assumed, Some(viewer), &known, &tr)
        {
            return None;
        }
        if by_ref == Some(false) {
            self.error(
                self.espan(it),
                "an iterator moves on as it is looped over: write `for x in &mut it` to go on \
                 with it afterwards, or `for x in it` to use it up",
            );
        }
        // where the iterator lives while the loop runs
        let mut stmts = Vec::new();
        let place = if by_ref.is_some() || matches!(ity, Ty::Ref(..)) {
            it
        } else {
            let local = self.hidden_local("_iter", ity.clone());
            let pat = self.alloc_pat(PatKind::Bind { local, by_ref: None }, ity.clone(), span);
            stmts.push(Stmt::Let { pat, init: Some(it) });
            self.alloc(ExprKind::Local(local), ity.clone(), self.espan(it))
        };
        let receiver = match self.shallow(&self.ty(place)) {
            Ty::Ref(_, true) => place,
            Ty::Ref(_, false) => {
                self.error(self.espan(it), "an iterator is advanced through a `&mut`, not a `&`");
                place
            }
            _ => {
                if by_ref == Some(true) && self.exprs[place as usize].kind.is_place() {
                    self.check_mutable(place, "borrow as mutable");
                }
                self.make_ref(place, true)
            }
        };
        let next = self.op_call(("Iterator", "next"), own, vec![receiver], true, span);
        let next_ty = self.shallow(&self.ty(next));
        let Ty::Adt(option, args) = &next_ty else { return Some(self.err(span)) };
        let item = args.first().cloned().unwrap_or(Ty::Error);
        // `Some(pattern) => body`, `_ => break`
        self.loops.push(LoopFrame::new(f.label(), false));
        self.scopes.push(HashMap::new());
        let inner = self.pat(f.pat(), &item, None);
        self.check_irrefutable(inner);
        let some = self.alloc_pat(
            PatKind::Adt { adt: *option, variant: Some(0), fields: vec![(0, inner)] },
            next_ty.clone(),
            span,
        );
        let body = match f.body() {
            Some(b) => self.block(&b),
            None => self.err(span),
        };
        self.scopes.pop();
        self.loops.pop();
        self.coerce(&Ty::Unit, body);
        let wild = self.alloc_pat(PatKind::Wild, next_ty, span);
        let stop = self.alloc(ExprKind::Break { depth: 0, value: None }, Ty::Never, span);
        let arms =
            vec![Arm { pat: some, guard: None, body }, Arm { pat: wild, guard: None, body: stop }];
        let step = self.alloc(ExprKind::Match { scrutinee: next, arms }, Ty::Unit, span);
        let looped = self.alloc(ExprKind::Loop { body: step }, Ty::Unit, span);
        Some(self.alloc(ExprKind::Block { stmts, tail: Some(looped) }, Ty::Unit, span))
    }

    // --- operators --------------------------------------------------------------------------

    pub(super) fn prefix_expr(&mut self, p: &ast::PrefixExpr, span: Span) -> ExprId {
        // `-128i8` is one literal: its magnitude alone does not fit the type
        if p.op() == Some(ast::UnaryOp::Neg)
            && let Some(ast::Expr::Literal(l)) = p.expr()
            && let Ok(ast::LiteralKind::Int { value, suffix }) = l.kind()
        {
            return self.int_literal_val(value, suffix.as_deref(), true, span);
        }
        let inner = self.expr_opt(p.expr(), span);
        let ty = self.ty(inner);
        match p.op() {
            Some(ast::UnaryOp::Neg) if !self.builtin_arithmetic(&ty) => {
                let own = self.shallow(&ty);
                self.op_call(("Neg", "neg"), own, vec![inner], true, span)
            }
            Some(ast::UnaryOp::Neg) => {
                self.obligations.push(Obligation::Neg(ty.clone(), span));
                self.alloc(ExprKind::Unary(UnOp::Neg, inner), ty, span)
            }
            Some(ast::UnaryOp::Not) if self.reference_to_builtin(inner, true, span) => {
                self.err(span)
            }
            Some(ast::UnaryOp::Not) => {
                self.obligations.push(Obligation::IntOrBool(ty.clone(), span));
                self.alloc(ExprKind::Unary(UnOp::Not, inner), ty, span)
            }
            Some(ast::UnaryOp::Deref) => match self.shallow(&ty) {
                Ty::Ref(t, _) => self.alloc(ExprKind::Deref(inner), *t, span),
                Ty::Ptr(t) => {
                    self.require_unchecked(span, "dereferencing a raw pointer");
                    self.alloc(ExprKind::Deref(inner), *t, span)
                }
                Ty::Error => self.err(span),
                // `*b` is what a `Box` holds: what `Deref` gives access to
                other if self.derefs(&other) => {
                    let target = self.deref_through(inner);
                    self.exprs[target as usize].span = span;
                    target
                }
                other => {
                    let msg = format!("type `{}` cannot be dereferenced", self.show(&other));
                    self.error(span, msg);
                    self.err(span)
                }
            },
            None => self.err(span),
        }
    }

    /// A `static` where it is used: its value as a place that can be read and referred
    /// to, and not written or moved out of. It is reached through a reference that the
    /// first use anywhere in the program makes the value for.
    pub(super) fn static_place(&mut self, id: DefId, span: Span) -> ExprId {
        let Some(sig) = self.env.static_sig(id) else { return self.err(span) };
        let ty = sig.ty.clone();
        let address = self.alloc(ExprKind::Static(id), Ty::reference(ty.clone(), false), span);
        self.alloc(ExprKind::Deref(address), ty, span)
    }

    pub(super) fn check_assignable(&mut self, place: ExprId) {
        if !self.exprs[place as usize].kind.is_place() {
            if !matches!(self.exprs[place as usize].kind, ExprKind::Error) {
                self.error(self.espan(place), "invalid left-hand side of assignment");
            }
            return;
        }
        if let ExprKind::Local(l) = self.exprs[place as usize].kind
            && self.deferred_init.contains(&l)
        {
            // the first value of `let x;`; a second one needs the `mut`, which the
            // move checker sees to
            if self.locals[l as usize].mutable {
                self.mutated.insert(l);
            }
            return;
        }
        self.check_mutable(place, "assign to");
    }

    /// A path of Rust's library in code: say what Ebe has instead. Returns whether it did.
    fn rust_library_path(&mut self, segs: &[Seg], names: &[String]) -> bool {
        let Some(advice) = crate::std_paths::advice(names, false) else { return false };
        let span = (segs[0].span.0, segs[segs.len() - 1].span.1);
        let edits = match (advice.write, advice.taken.checked_sub(1).and_then(|i| segs.get(i))) {
            (Some(write), Some(last)) => vec![((segs[0].span.0, last.span.1), write)],
            _ => Vec::new(),
        };
        let data = DiagData { edits, ..DiagData::default() };
        self.diags
            .push(Diagnostic::error(span, advice.message).with_code(Code::Foreign).with_data(data));
        true
    }

    pub(super) fn bin_expr(&mut self, b: &ast::BinExpr, span: Span) -> ExprId {
        let Some(op) = b.op() else { return self.err(span) };
        use ast::BinaryOp as B;
        let lhs = self.expr_opt(b.lhs(), span);
        let lt = self.ty(lhs);
        // what is assigned is expected to be of the type of the place
        let rhs = match b.rhs() {
            Some(value) if matches!(op, B::Assign) => self.expr_expecting(&value, Some(&lt)),
            value => self.expr_opt(value, span),
        };
        let arith = |a: ast::ArithOp| match a {
            ast::ArithOp::Add => BinOp::Add,
            ast::ArithOp::Sub => BinOp::Sub,
            ast::ArithOp::Mul => BinOp::Mul,
            ast::ArithOp::Div => BinOp::Div,
            ast::ArithOp::Rem => BinOp::Rem,
            ast::ArithOp::BitAnd => BinOp::BitAnd,
            ast::ArithOp::BitOr => BinOp::BitOr,
            ast::ArithOp::BitXor => BinOp::BitXor,
            ast::ArithOp::Shl => BinOp::Shl,
            ast::ArithOp::Shr => BinOp::Shr,
        };
        match op {
            B::Assign => {
                self.check_assignable(lhs);
                self.coerce(&lt, rhs);
                self.alloc(ExprKind::Assign { place: lhs, value: rhs }, Ty::Unit, span)
            }
            B::AssignOp(a) => {
                self.check_assignable(lhs);
                match a {
                    // the amount to shift by may be any integer type
                    ast::ArithOp::Shl | ast::ArithOp::Shr => {
                        self.obligations.push(Obligation::Integer(lt.clone(), self.espan(lhs)));
                        self.obligations.push(Obligation::Integer(self.ty(rhs), self.espan(rhs)));
                    }
                    ast::ArithOp::BitAnd | ast::ArithOp::BitOr | ast::ArithOp::BitXor => {
                        self.coerce(&lt, rhs);
                        self.obligations.push(Obligation::IntOrBool(lt, span));
                    }
                    _ if !self.builtin_arithmetic(&lt) => {
                        // `a += b` on a type of its own is `a = a + b`: the method takes
                        // the old value and gives the new one, which has to be of the type
                        let Some(names) = Self::operator_trait(arith(a)) else {
                            return self.err(span);
                        };
                        let own = self.shallow(&lt);
                        let call = self.op_call(names, own.clone(), vec![lhs, rhs], false, span);
                        let out = self.ty(call);
                        if !self.infer.unify(&out, &own) {
                            let msg = format!(
                                "this assigns the result back to a `{}`, and `{}::{}` gives a `{}` here",
                                self.show(&own),
                                names.0,
                                names.1,
                                self.show(&out)
                            );
                            self.error(span, msg);
                        }
                        let kind = ExprKind::AssignOp {
                            op: arith(a),
                            place: lhs,
                            value: rhs,
                            call: Some(call),
                        };
                        return self.alloc(kind, Ty::Unit, span);
                    }
                    _ => {
                        self.coerce(&lt, rhs);
                        self.obligations.push(Obligation::Numeric(lt, span));
                    }
                }
                let kind = ExprKind::AssignOp { op: arith(a), place: lhs, value: rhs, call: None };
                self.alloc(kind, Ty::Unit, span)
            }
            B::And | B::Or => {
                self.coerce(&Ty::Bool, lhs);
                self.coerce(&Ty::Bool, rhs);
                self.alloc(ExprKind::Logic { and: op == B::And, lhs, rhs }, Ty::Bool, span)
            }
            B::Shl | B::Shr | B::BitAnd | B::BitOr | B::BitXor
                if self.reference_to_builtin(
                    lhs,
                    !matches!(op, B::Shl | B::Shr),
                    self.espan(lhs),
                ) =>
            {
                self.err(span)
            }
            B::Shl | B::Shr => {
                self.obligations.push(Obligation::Integer(lt.clone(), self.espan(lhs)));
                self.obligations.push(Obligation::Integer(self.ty(rhs), self.espan(rhs)));
                let bop = if op == B::Shl { BinOp::Shl } else { BinOp::Shr };
                self.alloc(ExprKind::Binary(bop, lhs, rhs), lt, span)
            }
            _ => {
                let bop = match op {
                    B::Add => BinOp::Add,
                    B::Sub => BinOp::Sub,
                    B::Mul => BinOp::Mul,
                    B::Div => BinOp::Div,
                    B::Rem => BinOp::Rem,
                    B::BitAnd => BinOp::BitAnd,
                    B::BitOr => BinOp::BitOr,
                    B::BitXor => BinOp::BitXor,
                    B::Eq => BinOp::Eq,
                    B::Ne => BinOp::Ne,
                    B::Lt => BinOp::Lt,
                    B::Le => BinOp::Le,
                    B::Gt => BinOp::Gt,
                    _ => BinOp::Ge,
                };
                // arithmetic on a type of its own is a method of the operator's trait
                if let Some(names) = Self::operator_trait(bop)
                    && !self.builtin_arithmetic(&lt)
                {
                    let own = self.shallow(&lt);
                    return self.op_call(names, own, vec![lhs, rhs], true, span);
                }
                // `2.0 * v`: a number and a value of a type of its own is the operator's
                // trait on the number's type, as `impl Mul<Vec3> for f32` gives it
                if let Some(names) = Self::operator_trait(bop)
                    && let Ty::Adt(other, _) = self.shallow(&self.ty(rhs))
                    && let Some(own) = self.number_with_operator(names.0, &lt, other)
                {
                    self.infer.unify(&lt, &own);
                    return self.op_call(names, own, vec![lhs, rhs], true, span);
                }
                if bop.is_comparison()
                    && let Some((lhs, rhs)) = self.text_operands(lhs, rhs)
                {
                    return self.alloc(ExprKind::Binary(bop, lhs, rhs), Ty::Bool, span);
                }
                let rt = self.ty(rhs);
                if !self.infer.unify(&lt, &rt) {
                    let msg = format!(
                        "mismatched operand types: `{}` and `{}`",
                        self.show(&lt),
                        self.show(&rt)
                    );
                    self.error(span, msg);
                }
                let result = match bop {
                    BinOp::Eq | BinOp::Ne => {
                        self.obligations.push(Obligation::Compare(lt, span));
                        Ty::Bool
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        self.obligations.push(Obligation::Compare(lt.clone(), span));
                        self.obligations.push(Obligation::Ordered(lt, span));
                        Ty::Bool
                    }
                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
                        self.obligations.push(Obligation::IntOrBool(lt.clone(), span));
                        lt
                    }
                    _ => {
                        self.obligations.push(Obligation::Numeric(lt.clone(), span));
                        // If the left side diverges, take the type of the right side.
                        if self.shallow(&lt) == Ty::Never { rt } else { lt }
                    }
                };
                self.alloc(ExprKind::Binary(bop, lhs, rhs), result, span)
            }
        }
    }
}
