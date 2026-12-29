use super::*;

impl<'a> Checker<'a> {
    // --- small helpers ----------------------------------------------------------------------

    pub(super) fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, message));
    }

    /// An error with a code for tools, about `name`.
    pub(super) fn coded(&mut self, span: Span, message: impl Into<String>, code: Code, name: &str) {
        let data = DiagData { name: Some(name.to_string()), ..DiagData::default() };
        self.diags.push(Diagnostic::error(span, message).with_code(code).with_data(data));
    }

    /// How many loops out from the innermost the one a `break` or `continue` names is: the
    /// innermost without a label, else the nearest with that label.
    pub(super) fn loop_named(
        &mut self,
        label: Option<String>,
        word: &str,
        span: Span,
    ) -> Option<u32> {
        if self.loops.is_empty() {
            self.error(span, format!("`{word}` outside of a loop"));
            return None;
        }
        let Some(label) = label else { return Some(0) };
        match self
            .loops
            .iter()
            .rev()
            .position(|frame| frame.label.as_deref() == Some(label.as_str()))
        {
            Some(depth) => Some(depth as u32),
            None => {
                self.error(span, format!("no loop around this is labelled `'{label}`"));
                None
            }
        }
    }

    pub(super) fn fresh(&mut self) -> Ty {
        self.infer.fresh(VarKind::General)
    }

    pub(super) fn shallow(&self, ty: &Ty) -> Ty {
        self.infer.shallow(ty)
    }

    pub(super) fn show(&self, ty: &Ty) -> String {
        self.env.display(&self.infer.for_display(ty), &self.sig.generics)
    }

    pub(super) fn alloc(&mut self, kind: ExprKind, ty: Ty, span: Span) -> ExprId {
        self.exprs.push(Expr { kind, ty, span });
        self.exprs.len() as ExprId - 1
    }

    pub(super) fn err(&mut self, span: Span) -> ExprId {
        self.alloc(ExprKind::Error, Ty::Error, span)
    }

    pub(super) fn ty(&self, id: ExprId) -> Ty {
        self.exprs[id as usize].ty.clone()
    }

    pub(super) fn espan(&self, id: ExprId) -> Span {
        self.exprs[id as usize].span
    }

    pub(super) fn alloc_pat(&mut self, kind: PatKind, ty: Ty, span: Span) -> PatId {
        self.pats.push(Pat { kind, ty, span });
        self.pats.len() as PatId - 1
    }

    pub(super) fn add_ref(&mut self, span: Span, symbol: Symbol) {
        self.refs.push(PendingRef { span, target: RefTarget::Symbol(symbol), decl: false });
    }

    pub(super) fn declare(&mut self, name: &str, ty: Ty, mutable: bool, span: Span) -> LocalId {
        self.locals.push(Local { name: name.to_string(), ty, mutable, span });
        let id = self.locals.len() as LocalId - 1;
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), id);
        }
        self.refs.push(PendingRef { span, target: RefTarget::Local(id), decl: true });
        id
    }

    /// Note a use of a local: it is no longer unused, and a closure that reaches outside
    /// itself for it captures it.
    pub(super) fn touch(&mut self, local: LocalId) {
        self.used.insert(local);
        for closure in &mut self.closures {
            if local < closure.first_local && !closure.captures.contains(&local) {
                closure.captures.push(local);
            }
        }
    }

    /// A local nothing in the source names, such as a parameter the compiler adds.
    pub(super) fn hidden_local(&mut self, name: &str, ty: Ty) -> LocalId {
        self.locals.push(Local { name: name.to_string(), ty, mutable: false, span: (0, 0) });
        self.locals.len() as LocalId - 1
    }

    pub(super) fn lookup(&self, name: &str) -> Option<LocalId> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    pub(super) fn lookup_local_const(&self, name: &str) -> Option<&(Ty, Lit)> {
        self.local_consts.iter().rev().find_map(|s| s.get(name))
    }

    pub(super) fn eval_local_const(
        &self,
        expr: &crate::consteval::ConstExpr,
        expected_int: Option<IntTy>,
    ) -> Result<Lit, String> {
        let env = self.env;
        let mut layouts = crate::layout::Layouts::new(env);
        let self_ty = self.self_ty.as_ref();
        let cx = TyCx {
            generics: &self.sig.generics,
            self_ty,
            bounds: &self.assumed,
            assoc: &self.self_assoc,
            holes: false,
            opaques: None,
        };
        crate::consteval::eval_with(
            expr,
            expected_int,
            &mut |path| match path {
                [name] if self.lookup_local_const(name).is_some() => {
                    Ok(self.lookup_local_const(name).unwrap().1.clone())
                }
                [first, _]
                    if self.sig.generics.contains(first)
                        || (first == "Self" && matches!(self_ty, Some(Ty::Param(_)))) =>
                {
                    Err(format!(
                        "`{}` depends on a type parameter, so it is not known here; read it inside \
                         `const {{ .. }}`",
                        path.join("::")
                    ))
                }
                [first, name] if first == "Self" => {
                    if let Some(ty @ Ty::Adt(adt, _)) = self_ty {
                        let id = match self.resolver.assoc_const_of(*adt, name) {
                            Some(id) => id,
                            None => match crate::scope::head_key(ty) {
                                Some(head) => {
                                    self.resolver.trait_const_of(&head, "Self", name)?.ok_or_else(
                                        || format!("cannot find constant `Self::{name}`"),
                                    )?
                                }
                                None => return Err(format!("cannot find constant `Self::{name}`")),
                            },
                        };
                        env.const_sig(id)
                            .and_then(|c| c.value.clone())
                            .ok_or_else(|| format!("the value of `Self::{name}` is not known here"))
                    } else {
                        self.resolver.const_value(path)
                    }
                }
                _ => self.resolver.const_value(path),
            },
            &mut |ty_ref, size| {
                let mut diags = Vec::new();
                let ty = self.resolver.resolve_type(ty_ref, &cx, &mut diags);
                if !diags.is_empty() || matches!(ty, Ty::Error) || ty.has_param() {
                    return Err(
                        "cannot determine the type layout for `size_of`/`align_of` in a constant"
                            .into(),
                    );
                }
                let l = layouts.of(&ty);
                Ok(if size { l.size } else { l.align })
            },
        )
    }

    pub(super) fn ast_ty(&mut self, ty: Option<ast::Type>) -> Ty {
        let mut tr = lower_type(ty);
        if !self.local_consts.is_empty() {
            self.subst_local_consts_in_type(&mut tr);
        }
        let cx = TyCx {
            generics: &self.sig.generics,
            self_ty: self.self_ty.as_ref(),
            bounds: &self.assumed,
            assoc: &self.self_assoc,
            holes: true,
            opaques: None,
        };
        let ty = self.resolver.resolve_type(&tr, &cx, &mut self.diags);
        let ty = self.fill_holes(ty);
        self.norm(&ty)
    }

    fn subst_local_consts_in_type(&self, tr: &mut crate::item_tree::TypeRef) {
        use crate::item_tree::TypeRef;
        match tr {
            TypeRef::Path { args, .. } => {
                args.iter_mut().for_each(|a| self.subst_local_consts_in_type(a))
            }
            TypeRef::Array(elem, len, _) => {
                self.subst_local_consts_in_type(elem);
                if let Some(ce) = len {
                    self.subst_local_consts_in_expr(ce);
                }
            }
            TypeRef::Ref(t, _) | TypeRef::Ptr(t) | TypeRef::Slice(t) | TypeRef::SliceMut(t) => {
                self.subst_local_consts_in_type(t);
            }
            TypeRef::FnPtr(params, ret) | TypeRef::Closure(_, params, ret) => {
                params.iter_mut().for_each(|p| self.subst_local_consts_in_type(p));
                self.subst_local_consts_in_type(ret);
            }
            TypeRef::Tuple(items, _) => {
                items.iter_mut().for_each(|t| self.subst_local_consts_in_type(t))
            }
            TypeRef::Dyn(bound) => {
                bound.args.iter_mut().for_each(|t| self.subst_local_consts_in_type(t));
                bound.assoc.iter_mut().for_each(|(_, t)| self.subst_local_consts_in_type(t));
            }
            TypeRef::Impl(bounds, _) => {
                for bound in bounds {
                    bound.args.iter_mut().for_each(|t| self.subst_local_consts_in_type(t));
                    bound.assoc.iter_mut().for_each(|(_, t)| self.subst_local_consts_in_type(t));
                }
            }
            TypeRef::Unit | TypeRef::Never | TypeRef::Infer(_) | TypeRef::Error => {}
        }
    }

    fn subst_local_consts_in_expr(&self, expr: &mut crate::consteval::ConstExpr) {
        use crate::consteval::ConstExpr;
        match expr {
            ConstExpr::Path(path) if path.len() == 1 => {
                if let Some((_, lit)) = self.lookup_local_const(&path[0]) {
                    *expr = ConstExpr::Lit(lit.clone());
                }
            }
            ConstExpr::Neg(e)
            | ConstExpr::Not(e)
            | ConstExpr::Cast(e, _)
            | ConstExpr::Field(e, _) => {
                self.subst_local_consts_in_expr(e);
            }
            ConstExpr::Binary(_, a, b)
            | ConstExpr::Logic { lhs: a, rhs: b, .. }
            | ConstExpr::Repeat(a, b)
            | ConstExpr::Index(a, b) => {
                self.subst_local_consts_in_expr(a);
                self.subst_local_consts_in_expr(b);
            }
            ConstExpr::If { cond, then_br, else_br } => {
                self.subst_local_consts_in_expr(cond);
                self.subst_local_consts_in_expr(then_br);
                self.subst_local_consts_in_expr(else_br);
            }
            ConstExpr::Tuple(items)
            | ConstExpr::Array(items)
            | ConstExpr::Call { args: items, .. } => {
                items.iter_mut().for_each(|e| self.subst_local_consts_in_expr(e));
            }
            ConstExpr::Struct { fields, base, .. } => {
                fields.iter_mut().for_each(|(_, e)| self.subst_local_consts_in_expr(e));
                if let Some(b) = base {
                    self.subst_local_consts_in_expr(b);
                }
            }
            ConstExpr::Lit(_)
            | ConstExpr::Path(_)
            | ConstExpr::SizeOf(_)
            | ConstExpr::AlignOf(_) => {}
        }
    }

    /// A type with a fresh inference variable for each `_` in it.
    pub(super) fn fill_holes(&mut self, ty: Ty) -> Ty {
        if !ty.has_infer() {
            return ty;
        }
        match ty {
            t if t == crate::scope::HOLE => self.fresh(),
            other => other.map_parts(&mut |part| self.fill_holes(part.clone())),
        }
    }

    /// A type with the associated types in it looked up, as far as the types they are of
    /// are known by now.
    pub(super) fn norm(&mut self, ty: &Ty) -> Ty {
        let resolved = self.infer.resolve(ty);
        if !resolved.has_proj() {
            return ty.clone();
        }
        self.saw_proj = true;
        let viewer = self.env.owner_of(self.file);
        let normal = traits::normalize(self.env, &self.assumed, Some(viewer), &resolved);
        // `T::Output` where `T` is still the open type of a literal, as in `add(1, 2)`: no
        // impl can be chosen for it, and nothing later gives the literal another type than
        // its default, so it gets that one now, before the result is used
        let mut open = Vec::new();
        normal.walk(&mut |t| {
            if let Ty::Proj(p) = t {
                p.self_ty.walk(&mut |t| open.extend(matches!(t, Ty::Infer(_)).then(|| t.clone())));
                for arg in &p.trait_ref.args {
                    arg.walk(&mut |t| open.extend(matches!(t, Ty::Infer(_)).then(|| t.clone())));
                }
            }
        });
        let mut settled = false;
        for var in open {
            settled |= !matches!(self.infer.default_literal(&var), Ty::Infer(_));
        }
        if !settled {
            return normal;
        }
        traits::normalize(self.env, &self.assumed, Some(viewer), &self.infer.resolve(&normal))
    }

    /// The type of a parameter or the result of a function used with type arguments.
    pub(super) fn sig_ty(&mut self, sig: &FnSig, ty: &Ty, targs: &[Ty]) -> Ty {
        let ty = ty.subst(targs);
        if sig.has_proj { self.norm(&ty) } else { ty }
    }

    pub(super) fn coerce(&mut self, expected: &Ty, id: ExprId) {
        let e = self.shallow(expected);
        let a = self.shallow(&self.ty(id));
        if let (Ty::Ref(et, false), Ty::Ref(at, true)) = (&e, &a)
            && self.infer.unify(et, at)
        {
            return;
        }
        if self.coerce_closure(&e, &a, id) {
            return;
        }
        // a named function where a closure is expected: wrap it in one
        if let Some((params, ret)) = self.env.closure_sig(&e).map(|(p, r)| (p.to_vec(), r.clone()))
            && matches!(a, Ty::FnPtr(..))
            && self.infer.unify(&Ty::FnPtr(params.clone(), Box::new(ret.clone())), &a)
        {
            let named = matches!(
                self.exprs[id as usize].kind,
                ExprKind::FnRef(..) | ExprKind::VariantCtor { .. }
            );
            if named {
                self.wrap_function(id, params, ret, e);
            } else {
                self.error(
                    self.espan(id),
                    "a function pointer held in a variable is not a closure; wrap the call in one, \
                     as in `|x| f(x)`",
                );
            }
            return;
        }
        // a view that can be written through can be read through
        if let (Ty::Slice(et, false), Ty::Slice(at, true)) = (&e, &a)
            && self.infer.unify(et, at)
        {
            return;
        }
        // a pointer to a value where a pointer to a `dyn` value is expected
        if self.unsize(&e, &a, id) {
            return;
        }
        if !self.infer.unify(&e, &a) {
            let mut msg = format!(
                "mismatched types: expected `{}`, found `{}`",
                self.show(&e),
                self.show(&a)
            );
            // what a closure captured is looked at where it is written, not later
            if let (Some(wanted), Some(found)) =
                (self.env.closure_kind(&e), self.env.closure_kind(&a))
                && found.is_once()
                && !wanted.is_once()
            {
                match &self.argument_of {
                    Some(asked) => msg.push_str(&format!(
                        "; this closure can be called one time only, and {asked}, which may call it \
                         more than once"
                    )),
                    None => msg.push_str(
                        "; a `once` closure can be called one time only, and this type allows more calls",
                    ),
                }
            } else if let (Some(wanted), Some(found)) =
                (self.env.closure_kind(&e), self.env.closure_kind(&a))
                && !found.serves_as(wanted)
            {
                let word = wanted.prefix().trim_end();
                msg.push_str(&format!(
                    "; a closure is `{word}` where it is written: write it here, or give it this \
                     type where it is made"
                ));
            }
            msg.extend(self.supertrait_hint(&e, &a));
            msg.push_str(&self.hides_hint(&e, &a));
            let mut data =
                DiagData { items: vec![self.show(&e), self.show(&a)], ..Default::default() };
            if let Some(borrow) = self.borrowed_view(&e, &a, id) {
                msg.push_str("; a slice is a view already: leave out the `&`");
                let start = self.espan(borrow).0;
                data.edits = vec![((start, start + 1), String::new())];
            }
            let at = self.espan(id);
            self.diags
                .push(Diagnostic::error(at, msg).with_code(Code::MismatchedTypes).with_data(data));
        }
    }

    /// The `&` expression that is all that keeps `actual` from being `expected`: one in front
    /// of a `str` or a slice, which refer to their elements without it. It may be the value
    /// itself or one that a variant or a struct was made with.
    fn borrowed_view(&mut self, expected: &Ty, actual: &Ty, id: ExprId) -> Option<ExprId> {
        if let ExprKind::Block { tail: Some(tail), .. } = self.exprs[id as usize].kind {
            return self.borrowed_view(expected, actual, tail);
        }
        if let Ty::Ref(to, _) = actual
            && matches!(expected, Ty::Str | Ty::Slice(..))
            && self.shallow(to) == *expected
        {
            return matches!(self.exprs[id as usize].kind, ExprKind::Ref { .. }).then_some(id);
        }
        let (Ty::Adt(want, wanted), Ty::Adt(got, found)) = (expected, actual) else { return None };
        let fields = match &self.exprs[id as usize].kind {
            ExprKind::Adt { fields, .. } if want == got => fields.clone(),
            _ => return None,
        };
        let mut differ = wanted
            .iter()
            .zip(found)
            .map(|(w, f)| (self.shallow(w), self.shallow(f)))
            .filter(|(w, f)| w != f);
        let ((wanted, found), None) = (differ.next()?, differ.next()) else { return None };
        let field = fields.into_iter().find(|f| self.shallow(&self.ty(*f)) == found)?;
        self.borrowed_view(&wanted, &found, field)
    }

    /// A closure where one of another kind is expected. A closure written right here is
    /// of the kind that is asked for, if what it captured and what it does with that
    /// allow it; a `send` or `sync` closure serves as one that asks less of itself.
    /// Returns whether this was such a case.
    pub(super) fn coerce_closure(&mut self, expected: &Ty, actual: &Ty, id: ExprId) -> bool {
        let env = self.env;
        let (Some(wanted), Some(found)) = (env.closure_kind(expected), env.closure_kind(actual))
        else {
            return false;
        };
        if wanted == found {
            return false;
        }
        let (Ty::Adt(wanted_id, wanted_sig), Ty::Adt(_, found_sig)) = (expected, actual) else {
            return false;
        };
        let (wanted_id, wanted_sig, found_sig) =
            (*wanted_id, wanted_sig.clone(), found_sig.clone());
        let span = self.espan(id);
        let same_sig = |this: &mut Self| match (wanted_sig.first(), found_sig.first()) {
            (Some(w), Some(f)) => this.infer.unify(w, f),
            _ => false,
        };
        // the closures at the ends of a block, an `if` or a `match` are written where the
        // whole is expected
        let ends: Vec<ExprId> = match &self.exprs[id as usize].kind {
            ExprKind::Block { tail: Some(tail), .. } => vec![*tail],
            ExprKind::If { then, els: Some(els), .. } => vec![*then, *els],
            ExprKind::Match { arms, .. } => arms.iter().map(|arm| arm.body).collect(),
            _ => Vec::new(),
        };
        if !ends.is_empty() {
            if !same_sig(self) {
                return false;
            }
            let whole = Ty::Adt(wanted_id, found_sig.clone());
            for end in ends {
                let ty = self.shallow(&self.ty(end));
                if ty != Ty::Never {
                    self.coerce(&whole, end);
                }
            }
            self.exprs[id as usize].ty = whole;
            return true;
        }
        // written here as a plain closure: it is what is asked for
        if found == ClosureKind::Plain
            && let ExprKind::Closure { index, captures } = self.exprs[id as usize].kind.clone()
        {
            if !same_sig(self) {
                return false;
            }
            self.exprs[id as usize].ty = Ty::Adt(wanted_id, found_sig);
            if let Some(lifted) = self.lifted.get_mut(index as usize) {
                lifted.once = wanted.is_once();
            }
            // the word that asks something of the captured variables
            let word = wanted.prefix().trim_end().trim_end_matches(" once");
            let markers: &[Marker] = match wanted {
                ClosureKind::Sync => &[Marker::Send, Marker::Sync],
                ClosureKind::Send | ClosureKind::SendOnce => &[Marker::Send],
                ClosureKind::Plain | ClosureKind::Once => &[],
            };
            for local in &captures {
                let (ty, name) = {
                    let local = &self.locals[*local as usize];
                    (local.ty.clone(), local.name.clone())
                };
                for marker in markers {
                    let Some(trait_ref) = env.marker_ref(*marker) else { continue };
                    let bound = Bound { ty: ty.clone(), trait_ref, assoc_eq: Vec::new() };
                    let origin = BoundOrigin::Text(format!(
                        ", which a `{word}` closure asks of `{name}`, a variable it captures"
                    ));
                    self.obligations.push(Obligation::Bound { bound, span, origin });
                }
            }
            if wanted == ClosureKind::Sync {
                for (local, at, what) in
                    self.closure_writes.get(&index).cloned().unwrap_or_default()
                {
                    let name = self.locals[local as usize].name.clone();
                    self.error(
                        at,
                        format!(
                            "cannot {what} `{name}` in a `sync` closure: several threads may call \
                             it at once, so what it captured can only be read inside it"
                        ),
                    );
                }
            }
            return true;
        }
        if !found.serves_as(wanted) || !same_sig(self) {
            return false;
        }
        // the closure as it was moves aside; this expression is now the same one under
        // the type that is asked for
        let inner = self.exprs[id as usize].clone();
        let moved = self.alloc(inner.kind, inner.ty, span);
        self.exprs[id as usize] =
            Expr { kind: ExprKind::Retag { expr: moved }, ty: Ty::Adt(wanted_id, found_sig), span };
        true
    }

    /// `&Circle` where `&dyn Shape` is expected, and likewise for `&mut`, `*` and `Box`: the
    /// value keeps its place and its type is forgotten. Returns whether this was such a case.
    pub(super) fn unsize(&mut self, expected: &Ty, actual: &Ty, id: ExprId) -> bool {
        let env = self.env;
        let (target, source): (&Ty, &Ty) = match (expected, actual) {
            (Ty::Ref(et, em), Ty::Ref(at, am)) if *am || !*em => (et, at),
            (Ty::Ptr(et), Ty::Ptr(at)) => (et, at),
            (Ty::Adt(e, eargs), Ty::Adt(a, aargs))
                if e == a && env.adt(*e).is_some_and(|def| def.is_owning_pointer()) =>
            {
                (&eargs[0], &aargs[0])
            }
            _ => return false,
        };
        let Ty::Dyn(d) = self.shallow(target) else { return false };
        let source = self.infer.default_literal(source);
        match &source {
            Ty::Infer(_) | Ty::Error => return false,
            // a `dyn` value of the same trait has the type it has, or the wrong one
            Ty::Dyn(s) if s.trait_ref.trait_id == d.trait_ref.trait_id || !self.upcast(s, &d) => {
                return false;
            }
            _ => {}
        }
        let shown = self.show(&Ty::Dyn(d.clone()));
        if let Some(why) = traits::dyn_violation(env, &d) {
            let name = env.trait_def(d.trait_ref.trait_id).map_or("?", |t| t.name.as_str());
            self.error(self.espan(id), format!("`{name}` cannot be used as `{shown}`: {why}"));
        }
        // what is behind the pointer has to be what the `dyn` type says. A `dyn` value of a
        // subtrait was checked when it was made.
        if !matches!(source, Ty::Dyn(_)) {
            let bound = Bound {
                ty: source,
                trait_ref: d.trait_ref.clone(),
                assoc_eq: d.assoc.iter().cloned().enumerate().map(|(i, t)| (i as u32, t)).collect(),
            };
            let origin = BoundOrigin::Text(format!(", which it has to for a `{shown}`"));
            // what the `dyn` type says of an associated type takes part in inference
            self.add_goal(&bound);
            self.solve_goals();
            self.obligations.push(Obligation::Bound { bound, span: self.espan(id), origin });
        }
        // the pointer as it was moves aside; this expression is now the wider one
        let span = self.espan(id);
        let inner = self.exprs[id as usize].clone();
        let moved = self.alloc(inner.kind, inner.ty, span);
        if let Some(source) = self.views.remove(&id) {
            self.views.insert(moved, source);
        }
        if let Some(entry) = self.index_calls.remove(&id) {
            self.index_calls.insert(moved, entry);
        }
        if let Some(entry) = self.pointer_derefs.remove(&id) {
            self.pointer_derefs.insert(moved, entry);
        }
        if let Some(slot) = self.trait_calls.iter_mut().find(|c| **c == id) {
            *slot = moved;
        }
        self.exprs[id as usize] =
            Expr { kind: ExprKind::Unsize { expr: moved }, ty: expected.clone(), span };
        true
    }

    /// Whether the trait of `target` is a supertrait of that of `source`. The type arguments
    /// of the supertrait that fits are then those of `target`.
    fn upcast(&mut self, source: &DynTy, target: &DynTy) -> bool {
        let env = self.env;
        let Ty::Dyn(source) = self.infer.resolve(&Ty::Dyn(Box::new(source.clone()))) else {
            return false;
        };
        let same = |this: &mut Self, sup: &DynTy| {
            let pairs = sup.trait_ref.args.iter().zip(&target.trait_ref.args);
            pairs.fold(true, |fits, (a, b)| fits && this.infer.unify(a, b))
        };
        let mut fits = Vec::new();
        for sup in traits::upcast_targets(env, &source) {
            if sup.trait_ref.trait_id == target.trait_ref.trait_id {
                let snapshot = self.infer.snapshot();
                if same(self, &sup) {
                    fits.push(sup);
                }
                self.infer.restore(snapshot);
            }
        }
        // with two supertraits that fit, the type arguments have to be written
        fits.len() == 1 && same(self, &fits[0])
    }

    /// What to add to a type mismatch between pointers to `dyn` values of two traits, when
    /// the conversion to a supertrait could not be made.
    fn supertrait_hint(&mut self, expected: &Ty, actual: &Ty) -> Option<String> {
        let env = self.env;
        let behind = |ty: &Ty| match ty {
            Ty::Ref(inner, _) | Ty::Ptr(inner) => Some((**inner).clone()),
            Ty::Adt(id, args) if env.adt(*id).is_some_and(|def| def.is_owning_pointer()) => {
                args.first().cloned()
            }
            _ => None,
        };
        let (Ty::Dyn(target), Ty::Dyn(source)) =
            (self.shallow(&behind(expected)?), self.shallow(&behind(actual)?))
        else {
            return None;
        };
        let wanted = target.trait_ref.trait_id;
        if source.trait_ref.trait_id == wanted {
            return None;
        }
        let reached =
            traits::dyn_traits(env, &source).iter().filter(|t| t.trait_id == wanted).count();
        let name = |id| env.trait_def(id).map_or("?", |t| t.name.as_str());
        let (from, to) = (name(source.trait_ref.trait_id), name(wanted));
        match reached {
            0 => {}
            1 => return None,
            _ => {
                return Some(format!(
                    "; `{from}` has more than one supertrait `{to}`, so write its type arguments"
                ));
            }
        }
        let held = self.show(&Ty::Dyn(source.clone()));
        let value = self.show(&Ty::Dyn(target.clone()));
        Some(format!(
            "; `{to}` is not a supertrait of `{from}`, and a `{held}` value does not keep its type. Make the \
             `{value}` value from the value of the known type, or add a method to `{from}` that returns it"
        ))
    }

    /// Whether a trait in scope gives values of type `ty` a method named `name`. Nothing is
    /// settled by asking.
    pub(super) fn has_trait_method(&mut self, ty: &Ty, name: &str) -> bool {
        let env = self.env;
        let Some(head) = crate::scope::head_key(ty) else { return false };
        let viewer = env.owner_of(self.file);
        for trait_id in env.method_traits(self.file, name) {
            for imp in env.impls_for(trait_id, &head, viewer) {
                let snapshot = self.infer.snapshot();
                let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
                let fits = self.infer.unify(&imp.self_ty.subst(&vars), ty);
                self.infer.restore(snapshot);
                if fits && self.impl_may_hold(trait_id, ty) {
                    return true;
                }
            }
        }
        false
    }

    /// Whether a trait without parameters of its own may be implemented by `ty`, as far as
    /// the bounds of a conditional impl can be told already: a `Box<Point>` has the methods
    /// of `Point`, not those of `Iterator`, which a `Box` only implements for iterators.
    pub(super) fn impl_may_hold(&mut self, trait_id: DefId, ty: &Ty) -> bool {
        let env = self.env;
        let full = self.infer.resolve(ty);
        let plain = env.trait_def(trait_id).is_some_and(|t| t.generics.len() == 1);
        if !plain || full.has_infer() {
            return true;
        }
        let viewer = env.owner_of(self.file);
        let tr = TraitRef { trait_id, args: Vec::new() };
        traits::implements(env, &self.assumed, Some(viewer), &full, &tr)
    }

    /// Type of two joined control-flow branches.
    pub(super) fn join(&mut self, a: ExprId, b: ExprId, what: &str) -> Ty {
        let ta = self.shallow(&self.ty(a));
        let tb = self.shallow(&self.ty(b));
        if ta == Ty::Never {
            return tb;
        }
        if tb == Ty::Never {
            return ta;
        }
        // Branches that are pointers to values of different types, where a pointer to a
        // `dyn` value is expected: each becomes one.
        let (mut full_a, mut full_b) = (self.infer.resolve(&ta), self.infer.resolve(&tb));
        // A branch that points at a number whose type is still that of a literal
        // (`let n = 8;` then `&n`): when the two branches cannot be of one type, the
        // number is of the type it would be in the end.
        if self.branch_target.is_some()
            && full_a != full_b
            && (full_a.has_infer() || full_b.has_infer())
        {
            let snapshot = self.infer.snapshot();
            let meet = self.infer.unify(&ta, &tb);
            self.infer.restore(snapshot);
            if !meet {
                for ty in [&ta, &tb] {
                    let pointee = match ty {
                        Ty::Ref(inner, _) | Ty::Ptr(inner) => Some(&**inner),
                        Ty::Adt(id, args)
                            if self.env.adt(*id).is_some_and(|def| def.is_owning_pointer()) =>
                        {
                            args.first()
                        }
                        _ => None,
                    };
                    if let Some(pointee) = pointee {
                        self.infer.default_literal(pointee);
                    }
                }
                (full_a, full_b) = (self.infer.resolve(&ta), self.infer.resolve(&tb));
            }
        }
        if let Some(target) = self.branch_target.clone()
            && full_a != full_b
            && !full_a.has_infer()
            && !full_b.has_infer()
        {
            let (ta, tb) = (full_a, full_b);
            let before = (self.exprs[a as usize].clone(), self.diags.len(), self.obligations.len());
            // a branch that is of the expected type already stays as it is
            if ta == target || self.unsize(&target, &ta, a) {
                if tb == target || self.unsize(&target, &tb, b) {
                    return target;
                }
                // not both: leave the first as it was and report the two types
                self.exprs[a as usize] = before.0;
                self.diags.truncate(before.1);
                self.obligations.truncate(before.2);
            }
        }
        if !self.infer.unify(&ta, &tb) {
            let mut msg = format!(
                "{what} have incompatible types: `{}` and `{}`",
                self.show(&ta),
                self.show(&tb)
            );
            msg.push_str(&self.hides_hint(&ta, &tb));
            // two types where the function can only return one
            let boxed = self.either_needs_box(&ta, &tb);
            let note = boxed
                .is_some()
                .then(|| (self.espan(a), format!("here it is `{}`", self.show(&ta))));
            msg.extend(boxed);
            self.error(self.espan(b), msg);
            if let (Some((at, text)), Some(last)) = (note, self.diags.last_mut()) {
                last.notes.push((at, text));
            }
        }
        ta
    }

    pub(super) fn require_unchecked(&mut self, span: Span, what: &str) {
        if self.unchecked == 0 {
            self.error(span, format!("{what} is only allowed inside an `unchecked` block"));
        }
    }

    pub(super) fn deref(&mut self, id: ExprId) -> ExprId {
        let inner = match self.shallow(&self.ty(id)) {
            Ty::Ref(inner, _) | Ty::Ptr(inner) => *inner,
            _ => Ty::Error,
        };
        self.alloc(ExprKind::Deref(id), inner, self.espan(id))
    }

    pub(super) fn make_ref(&mut self, id: ExprId, mutable: bool) -> ExprId {
        let ty = Ty::reference(self.ty(id), mutable);
        self.alloc(ExprKind::Ref { expr: id, mutable }, ty, self.espan(id))
    }

    /// Dereference every reference layer, yielding the underlying value/place.
    pub(super) fn strip_refs(&mut self, mut id: ExprId) -> ExprId {
        while let Ty::Ref(..) = self.shallow(&self.ty(id)) {
            id = self.deref(id);
        }
        id
    }

    /// The operands of a comparison between a `String` and a `str`, which compares their
    /// text, with the references taken off. Both have to be behind as many references, as
    /// two values of one type are. Only the core `String` takes part: another type with an
    /// `AsStr` impl may have its own idea of equality. Nothing is unified, so a type that is
    /// still unknown is inferred from the other side as for any comparison.
    pub(super) fn text_operands(&mut self, lhs: ExprId, rhs: ExprId) -> Option<(ExprId, ExprId)> {
        let peel = |this: &Self, mut ty: Ty| {
            let mut depth = 0;
            loop {
                match this.shallow(&ty) {
                    Ty::Ref(inner, _) => (ty, depth) = (*inner, depth + 1),
                    base => return (base, depth),
                }
            }
        };
        let (left, left_depth) = peel(self, self.ty(lhs));
        let (right, right_depth) = peel(self, self.ty(rhs));
        if left != Ty::Str && right != Ty::Str {
            return None;
        }
        let string = self.env.core_type("String")?;
        let is_string = |t: &Ty| matches!(t, Ty::Adt(id, _) if *id == string);
        let text = (left == Ty::Str && is_string(&right)) || (is_string(&left) && right == Ty::Str);
        (text && left_depth == right_depth).then(|| (self.strip_refs(lhs), self.strip_refs(rhs)))
    }

    /// A single-level reference to the value denoted by `id`.
    pub(super) fn autoref(&mut self, mut id: ExprId, mutable: bool) -> ExprId {
        loop {
            match self.shallow(&self.ty(id)) {
                Ty::Ref(inner, _) if matches!(self.shallow(&inner), Ty::Ref(..)) => {
                    id = self.deref(id);
                }
                Ty::Ref(..) => return id,
                _ => return self.make_ref(id, mutable),
            }
        }
    }

    pub(super) fn check_mutable(&mut self, id: ExprId, what: &str) {
        let mut cur = id;
        // Past a `&mut` that is written through, what is left to check is how that reference
        // is reached: it is only read, so its variable need not be `mut`, but a `&` on the
        // way to it gives no leave to write: `**r = 1` for an `r: &&mut i32`.
        let mut reading = false;
        loop {
            if reading {
                match &self.exprs[cur as usize].kind {
                    ExprKind::Field { base, .. } => cur = *base,
                    ExprKind::Deref(inner)
                        if !self.index_calls.contains_key(&cur)
                            && !self.pointer_derefs.contains_key(&cur) =>
                    {
                        match self.shallow(&self.ty(*inner)) {
                            Ty::Ref(_, false)
                                if !matches!(
                                    self.exprs[*inner as usize].kind,
                                    ExprKind::Static(_)
                                ) =>
                            {
                                self.error(
                                    self.espan(id),
                                    format!(
                                        "cannot {what} data behind a `&` reference; use `&mut`"
                                    ),
                                );
                                return;
                            }
                            Ty::Ref(_, true) => cur = *inner,
                            _ => return,
                        }
                    }
                    _ => return,
                }
                continue;
            }
            match &self.exprs[cur as usize].kind {
                ExprKind::ConstData(_) => {
                    self.error(self.espan(id), format!("cannot {what} a constant: it is read-only data; copy it into a `let mut` first"));
                    return;
                }
                ExprKind::Local(l) => {
                    let l = *l;
                    // a variable of the code around a closure, changed inside it
                    let at = self.espan(id);
                    for cx in self.closures.iter_mut().filter(|cx| l < cx.first_local) {
                        cx.writes.push((l, at, what.to_string()));
                    }
                    let l = &l;
                    self.mutated.insert(*l);
                    let local = &self.locals[*l as usize];
                    if !local.mutable {
                        let msg =
                            format!("cannot {what} `{}`: it is not declared `mut`", local.name);
                        let data = DiagData {
                            name: Some(local.name.clone()),
                            span: Some(local.span),
                            ..Default::default()
                        };
                        let at = self.espan(id);
                        self.diags.push(
                            Diagnostic::error(at, msg).with_code(Code::NotMut).with_data(data),
                        );
                    }
                    return;
                }
                ExprKind::Field { base, .. } => cur = *base,
                ExprKind::Index { base, .. } => {
                    let base = *base;
                    if !matches!(self.shallow(&self.ty(base)), Ty::Slice(..)) {
                        cur = base;
                        continue;
                    }
                    // An element reached through a `[T]` view is as mutable as the value the
                    // view was taken from.
                    match self.view_source(base, id, what) {
                        Some(source) => cur = source,
                        None => return,
                    }
                }
                ExprKind::Deref(_) if self.index_calls.contains_key(&cur) => {
                    // an element written to: it is reached with `index_mut`, through a
                    // `&mut` to what is indexed
                    let (call, reference, base, writer) = self.index_calls[&cur];
                    if !self.reach_mutably(call, id, writer) {
                        return;
                    }
                    if reference == base {
                        // what is indexed was a reference to begin with
                        if let Ty::Ref(_, false) = self.shallow(&self.ty(base)) {
                            self.error(
                                self.espan(id),
                                format!("cannot {what} data behind a `&` reference; use `&mut`"),
                            );
                        }
                        return;
                    }
                    let base_ty = self.ty(base);
                    let r = &mut self.exprs[reference as usize];
                    r.kind = ExprKind::Ref { expr: base, mutable: true };
                    r.ty = Ty::reference(base_ty, true);
                    cur = base;
                }
                ExprKind::Deref(_) if self.pointer_derefs.contains_key(&cur) => {
                    // what a `Box` holds is written to as `deref_mut` gives it: through
                    // a box that can itself be changed
                    let holder = self.pointer_derefs[&cur];
                    if let Some(trait_id) = self.resolver.core_type("DerefMut") {
                        let bound = Bound {
                            ty: self.ty(holder),
                            trait_ref: TraitRef { trait_id, args: Vec::new() },
                            assoc_eq: Vec::new(),
                        };
                        self.obligations.push(Obligation::Bound {
                            bound,
                            span: self.espan(id),
                            origin: BoundOrigin::Empty,
                        });
                    }
                    cur = holder;
                }
                ExprKind::Deref(inner) => {
                    if let ExprKind::Static(def) = self.exprs[*inner as usize].kind {
                        let name = self.env.static_sig(def).map_or("?", |s| s.name.as_str());
                        self.error(
                            self.espan(id),
                            format!(
                                "cannot {what} `{name}`: a static is shared by everything that \
                                 uses it and is not changed directly; give it a type that changes \
                                 through `&`, such as an `Atomic` or a `Mutex`"
                            ),
                        );
                    } else if let Ty::Ref(_, false) = self.shallow(&self.ty(*inner)) {
                        self.error(
                            self.espan(id),
                            format!("cannot {what} data behind a `&` reference; use `&mut`"),
                        );
                    } else if let Ty::Ref(_, true) = self.shallow(&self.ty(*inner)) {
                        cur = *inner;
                        reading = true;
                        continue;
                    }
                    return;
                }
                _ => return,
            }
        }
    }

    /// Turn the `Index::index` call behind `a[i]` into `IndexMut::index_mut`, which gives
    /// a reference the element can be written through; likewise `Deref::deref` into
    /// `DerefMut::deref_mut`.
    pub(super) fn reach_mutably(
        &mut self,
        call: ExprId,
        at: ExprId,
        (trait_name, method): (&str, &str),
    ) -> bool {
        let env = self.env;
        let writer = self
            .resolver
            .core_type(trait_name)
            .and_then(|t| env.trait_def(t))
            .and_then(|t| t.methods.get(method).copied());
        let (Some(writer), Ty::Ref(elem, _)) = (writer, self.shallow(&self.ty(call))) else {
            self.error(self.espan(at), format!("internal error: no `{trait_name}` to write with"));
            return false;
        };
        let e = &mut self.exprs[call as usize];
        if let ExprKind::Call { callee: Callee::Fn(id, _), .. } = &mut e.kind {
            *id = writer;
        }
        e.ty = Ty::Ref(elem, true);
        true
    }

    /// Whether a value of type `ty` stands for another value it gives access to: whether
    /// the type implements `Deref`. Nothing is settled by asking.
    pub(super) fn derefs(&mut self, ty: &Ty) -> bool {
        if !matches!(ty, Ty::Adt(..) | Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_)) {
            return false;
        }
        let cacheable = !ty.has_infer();
        if cacheable && let Some(&cached) = self.derefs_cache.get(ty) {
            return cached;
        }
        let env = self.env;
        let Some(deref) = self.resolver.core_type("Deref") else { return false };
        let result = match ty {
            Ty::Adt(..) => {
                let Some(head) = crate::scope::head_key(ty) else { return false };
                let viewer = env.owner_of(self.file);
                let mut found = false;
                for imp in env.impls_for(deref, &head, viewer) {
                    let snapshot = self.infer.snapshot();
                    let vars: Vec<Ty> = imp.generics.iter().map(|_| self.fresh()).collect();
                    let fits = self.infer.unify(&imp.self_ty.subst(&vars), ty);
                    self.infer.restore(snapshot);
                    if fits {
                        found = true;
                        break;
                    }
                }
                found
            }
            Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_) => traits::bounds_on(env, &self.assumed, ty)
                .iter()
                .any(|b| b.trait_ref.trait_id == deref),
            _ => false,
        };
        if cacheable {
            self.derefs_cache.insert(ty.clone(), result);
        }
        result
    }

    /// What a value of a type that implements `Deref` gives access to, as a place: `*b`
    /// for a `Box`. It is read through `Deref::deref`, and through `DerefMut::deref_mut`
    /// once it turns out to be written to.
    pub(super) fn deref_through(&mut self, value: ExprId) -> ExprId {
        let span = self.espan(value);
        let mut ty = self.shallow(&self.ty(value));
        while let Ty::Ref(inner, _) = &ty {
            ty = self.shallow(inner);
        }
        // The pointer types of the core library, `Box` among them, are one pointer to what
        // they hold, and their `deref` is that pointer followed. Following it here spares
        // a call wherever a box is used; the rules are those of the call all the same.
        if let Ty::Adt(adt, targs) = &ty
            && self.env.adt(*adt).is_some_and(|def| def.in_core() && def.is_owning_pointer())
        {
            let held = targs[0].clone();
            let holder = self.strip_refs(value);
            let pointer =
                self.alloc(ExprKind::Field { base: holder, index: 0 }, Ty::ptr(held.clone()), span);
            let target = self.alloc(ExprKind::Deref(pointer), held, span);
            self.pointer_derefs.insert(target, holder);
            return target;
        }
        let reference = self.autoref(value, false);
        let call = self.op_call(("Deref", "deref"), ty, vec![reference], true, span);
        let target = self.deref(call);
        self.exprs[target as usize].span = span;
        self.index_calls.insert(target, (call, reference, value, ("DerefMut", "deref_mut")));
        target
    }

    /// Whether `name` on a value of type `ty` is a method of what the value gives access
    /// to: the type implements `Deref` and has no method of that name itself, neither its
    /// own nor one of a trait in scope.
    pub(super) fn method_is_behind(&mut self, ty: &Ty, name: &str) -> bool {
        if Self::is_builtin_method(ty, name) || !self.derefs(ty) {
            return false;
        }
        match ty {
            Ty::Adt(adt, _) => {
                self.env.method(*adt, name).is_none_or(|m| self.env.fn_sig(m).is_none())
                    && !self.has_trait_method(ty, name)
            }
            _ => self.bound_methods(ty, name).is_empty(),
        }
    }

    /// A call of a method of one of the operator traits of `core`, with arguments that are
    /// checked already: `a + b` is `Add::add(a, b)`. The type the method is called for is
    /// `self_ty`; the arguments of the trait follow from the other operands. With
    /// `keep_args` false the call only names the method: the arguments are put in later.
    pub(super) fn op_call(
        &mut self,
        (trait_name, method): (&str, &str),
        self_ty: Ty,
        args: Vec<ExprId>,
        keep_args: bool,
        span: Span,
    ) -> ExprId {
        let env = self.env;
        let decl = self
            .resolver
            .core_type(trait_name)
            .and_then(|t| env.trait_def(t))
            .and_then(|t| t.methods.get(method).copied());
        let Some(sig) = decl.and_then(|d| env.fn_sig(d)) else {
            self.error(
                span,
                format!("internal error: the core library has no `{trait_name}::{method}`"),
            );
            return self.err(span);
        };
        // a type parameter has an operator only when a bound gives it one; saying so here
        // spares the errors that would follow from a result of unknown type
        if matches!(self_ty, Ty::Param(_) | Ty::Proj(_) | Ty::Opaque(_))
            && let Some(trait_id) = sig.trait_decl
            && !traits::bounds_on(env, &self.assumed, &self_ty)
                .iter()
                .any(|b| b.trait_ref.trait_id == trait_id)
        {
            let others: Vec<String> =
                args.iter().skip(1).map(|a| self.show(&self.ty(*a))).collect();
            let wanted = if sig.impl_arity > 1 && !others.is_empty() {
                format!("{trait_name}<{}>", others.join(", "))
            } else {
                trait_name.to_string()
            };
            let shown = self.show(&self_ty);
            self.error(
                span,
                format!("`{shown}` is not known to implement `{wanted}`; add the bound `{shown}: {wanted}`"),
            );
            return self.err(span);
        }
        let mut head = vec![self_ty.clone()];
        head.extend((1..sig.impl_arity).map(|_| self.fresh()));
        let targs = self.instantiate(sig, &head, &None, span);
        for (i, arg) in args.iter().enumerate() {
            if let Some(p) = sig.params.get(i) {
                let p = self.sig_ty(sig, &p.1, &targs);
                self.coerce(&p, *arg);
            }
            self.settle_trait_call(sig, &targs);
        }
        self.settle_assoc(sig, &targs);
        self.require_bounds(sig, &targs, span);
        self.solve_goals();
        let ret = self.sig_ty(sig, &sig.ret, &targs);
        let first = args.first().copied();
        let args = if keep_args { args } else { Vec::new() };
        let call =
            self.alloc(ExprKind::Call { callee: Callee::Fn(sig.id, targs), args }, ret, span);
        self.trait_calls.push(call);
        // A type with no impl at all is reported with the other calls, at the end. What the
        // operator gives is unknown then, so that nothing is said of what is done with it.
        if sig.trait_decl.is_some_and(|t| self.has_no_impl(t, &self_ty)) {
            if let Some(hint) =
                first.and_then(|first| self.reference_operand(trait_name, &self_ty, first))
            {
                self.operator_hints.insert(call, hint);
            }
            return self.err(span);
        }
        call
    }

    /// Whether no impl of the trait is for a type of this shape.
    fn has_no_impl(&self, trait_id: DefId, ty: &Ty) -> bool {
        if matches!(
            ty,
            Ty::Infer(_)
                | Ty::Param(_)
                | Ty::Proj(_)
                | Ty::Opaque(_)
                | Ty::Dyn(..)
                | Ty::Error
                | Ty::Never
        ) {
            return false;
        }
        let viewer = self.env.owner_of(self.file);
        crate::scope::head_key(ty)
            .is_none_or(|head| self.env.impls_for(trait_id, &head, viewer).is_empty())
    }

    /// For an operator on a reference to what has the operator: the dereference to write.
    fn reference_operand(&self, trait_name: &str, ty: &Ty, operand: ExprId) -> Option<String> {
        let mut inner = ty.clone();
        let mut stars = String::new();
        while let Ty::Ref(to, _) = inner {
            inner = self.shallow(&to);
            stars.push('*');
        }
        let trait_id = self.resolver.core_type(trait_name)?;
        let has = self.builtin_arithmetic(&inner) || !self.has_no_impl(trait_id, &inner);
        has.then(|| self.dereference(stars, operand))
    }

    /// The `*`s that `stars` are, in front of `operand` as it is written.
    fn dereference(&self, stars: String, operand: ExprId) -> String {
        let name = |id: ExprId| match self.exprs[id as usize].kind {
            ExprKind::Local(l) => Some(self.locals[l as usize].name.clone()),
            _ => None,
        };
        let written = match self.exprs[operand as usize].kind {
            ExprKind::Deref(of) => name(of).map(|n| format!("*{n}")),
            _ => name(operand),
        };
        match written {
            Some(written) => format!(": write `{stars}{written}`"),
            None => format!(": read through the reference with `{stars}`"),
        }
    }

    /// An operator that only numbers, or also `bool`, have, on a reference to one: the one
    /// error for it. Returns whether it was one.
    pub(super) fn reference_to_builtin(
        &mut self,
        operand: ExprId,
        boolean: bool,
        span: Span,
    ) -> bool {
        let found = self.shallow(&self.ty(operand));
        let mut inner = found.clone();
        let mut stars = String::new();
        while let Ty::Ref(to, _) = inner {
            inner = self.shallow(&to);
            stars.push('*');
        }
        let has = matches!(inner, Ty::Int(_) | Ty::Infer(_)) || boolean && inner == Ty::Bool;
        if stars.is_empty() || !has {
            return false;
        }
        let needs = if boolean { "an integer or `bool`" } else { "an integer" };
        let hint = self.dereference(stars, operand);
        let message = format!("this operator needs {needs}, found `{}`{hint}", self.show(&found));
        self.error(span, message);
        true
    }

    /// The trait and method an arithmetic operator stands for on a type that is not a
    /// number.
    pub(super) fn operator_trait(op: BinOp) -> Option<(&'static str, &'static str)> {
        Some(match op {
            BinOp::Add => ("Add", "add"),
            BinOp::Sub => ("Sub", "sub"),
            BinOp::Mul => ("Mul", "mul"),
            BinOp::Div => ("Div", "div"),
            BinOp::Rem => ("Rem", "rem"),
            _ => return None,
        })
    }

    /// The number type, `ty` itself or one an open literal can become, whose impl of the
    /// operator trait `trait_name` takes a value of the struct or enum `other`.
    pub(super) fn number_with_operator(
        &self,
        trait_name: &str,
        ty: &Ty,
        other: DefId,
    ) -> Option<Ty> {
        use crate::infer::VarKind;
        let candidates: Vec<Ty> = match (self.shallow(ty), self.infer.open_kind(ty)) {
            (t @ (Ty::Int(_) | Ty::Float(_)), _) => vec![t],
            (_, Some(VarKind::Float)) => vec![Ty::Float(FloatTy::F32), Ty::Float(FloatTy::F64)],
            (_, Some(VarKind::Int)) => [
                IntTy::I32,
                IntTy::I64,
                IntTy::U32,
                IntTy::U64,
                IntTy::Isize,
                IntTy::Usize,
                IntTy::I8,
                IntTy::I16,
                IntTy::U8,
                IntTy::U16,
            ]
            .into_iter()
            .map(Ty::Int)
            .collect(),
            _ => return None,
        };
        let env = self.env;
        let trait_id = self.resolver.core_type(trait_name)?;
        let viewer = env.owner_of(self.file);
        candidates.into_iter().find(|t| {
            let Some(head) = crate::scope::head_key(t) else { return false };
            env.impls_for(trait_id, &head, viewer).iter().any(
                |imp| matches!(imp.trait_ref.args.first(), Some(Ty::Adt(id, _)) if *id == other),
            )
        })
    }

    /// Whether arithmetic on a value of this type is the built-in arithmetic on numbers.
    /// A type that is still open is taken for a number, as a literal is.
    pub(super) fn builtin_arithmetic(&self, ty: &Ty) -> bool {
        matches!(self.shallow(ty), Ty::Int(_) | Ty::Float(_) | Ty::Infer(_) | Ty::Never | Ty::Error)
    }

    /// The place behind the `[T]` view `view` when writing through the view still has to be
    /// justified by that place being mutable. Reports views that can never be written through.
    pub(super) fn view_source(&mut self, view: ExprId, at: ExprId, what: &str) -> Option<ExprId> {
        if matches!(self.shallow(&self.ty(view)), Ty::Slice(_, true)) {
            // a `[mut T]` carries the right to write with it
            return None;
        }
        let Some(&source) = self.views.get(&view) else {
            self.error(
                self.espan(at),
                format!("cannot {what} data behind a `[T]` view; only a `[mut T]` can be written through"),
            );
            return None;
        };
        match self.shallow(&self.ty(source)) {
            Ty::Ref(_, true) => None,
            Ty::Ref(_, false) => {
                self.error(
                    self.espan(at),
                    format!("cannot {what} data behind a `&` reference; use `&mut`"),
                );
                None
            }
            _ if self.exprs[source as usize].kind.is_place() => Some(source),
            // a temporary: nothing else can observe the write
            _ => None,
        }
    }
}
