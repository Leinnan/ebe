use super::*;

const OR_BINDS: &str = "the alternatives of a `|` pattern cannot bind variables";

impl<'a> Checker<'a> {
    // --- patterns ---------------------------------------------------------------------------

    pub(super) fn pat(
        &mut self,
        p: Option<ast::Pat>,
        expected: &Ty,
        by_ref: Option<bool>,
    ) -> PatId {
        let first = self.locals.len();
        let said = self.diags.len();
        self.pat_depth += 1;
        let id = self.pat_inner(p, expected, by_ref);
        self.pat_depth -= 1;
        // `Circle(r) | Square(r)` is refused for binding at all, which says enough
        let alternatives_bind = self.diags[said..].iter().any(|d| d.message == OR_BINDS);
        if self.pat_depth == 0 && !alternatives_bind {
            // one name twice in a pattern: `let (b, b) = pair;`
            for at in first..self.locals.len() {
                let local = &self.locals[at];
                if local.span != (0, 0)
                    && self.locals[first..at]
                        .iter()
                        .any(|l| l.name == local.name && l.span != (0, 0))
                {
                    let message =
                        format!("`{}` is bound more than once in this pattern", local.name);
                    self.error(local.span, message);
                }
            }
        }
        id
    }

    fn pat_inner(&mut self, p: Option<ast::Pat>, expected: &Ty, by_ref: Option<bool>) -> PatId {
        let Some(p) = p else {
            return self.alloc_pat(PatKind::Error, expected.clone(), (0, 0));
        };
        let span = sp(p.syntax());
        let env = self.env;

        if let ast::Pat::Or(or) = &p {
            let before = self.locals.len();
            let alternatives: Vec<PatId> =
                or.pats().map(|alt| self.pat(Some(alt), expected, by_ref)).collect();
            if self.locals.len() > before {
                self.error(span, OR_BINDS);
            }
            return self.alloc_pat(PatKind::Or(alternatives), expected.clone(), span);
        }

        // A plain identifier is a binding unless it names a unit variant or a constant.
        let mut ident_res = None;
        if let ast::Pat::Ident(ip) = &p {
            let name = ip.name().map(|n| n.text()).unwrap_or_default();
            if !ip.is_mut()
                && let Some((ty, lit)) = self.lookup_local_const(&name).cloned()
            {
                if !self.infer.unify(expected, &ty) {
                    let msg = format!(
                        "mismatched pattern: expected `{}`, found constant of type `{}`",
                        self.show(expected),
                        self.show(&ty)
                    );
                    self.error(span, msg);
                }
                return self.alloc_pat(PatKind::Lit(lit), expected.clone(), span);
            }
            let res = if ip.is_mut() { None } else { self.resolver.value_named(&name) };
            let res = match res {
                Some(Res::Variant(adt, idx)) => Some(Res::Variant(adt, idx)),
                Some(Res::Value(id)) if env.const_sig(id).is_some() => Some(Res::Value(id)),
                Some(_) => None,
                // a struct without fields is its own only value
                None if ip.is_mut() => None,
                None => self
                    .resolver
                    .type_named(&name)
                    .filter(|id| env.adt(*id).is_some_and(|a| a.is_unit_struct()))
                    .map(Res::Adt),
            };
            match res {
                None => {
                    let ty = match by_ref {
                        Some(m) => Ty::reference(expected.clone(), m),
                        None => expected.clone(),
                    };
                    if name == "_" || name.is_empty() {
                        return self.alloc_pat(PatKind::Wild, expected.clone(), span);
                    }
                    let nspan = ip.name().map_or(span, |n| sp(n.syntax()));
                    let local = self.declare(&name, ty, ip.is_mut(), nspan);
                    return self.alloc_pat(PatKind::Bind { local, by_ref }, expected.clone(), span);
                }
                some => ident_res = some,
            }
        }
        if let ast::Pat::Wildcard(_) = &p {
            return self.alloc_pat(PatKind::Wild, expected.clone(), span);
        }

        // Constructor and literal patterns look through references.
        if let Ty::Ref(inner, m) = self.shallow(expected) {
            let mode = Some(by_ref.map_or(m, |outer| outer && m));
            let inner_pat = self.pat(Some(p), &inner, mode);
            return self.alloc_pat(PatKind::Deref(inner_pat), expected.clone(), span);
        }

        match &p {
            ast::Pat::Literal(l) => {
                let kind = match l.kind() {
                    Ok(k) => k,
                    Err(msg) => {
                        self.error(span, msg);
                        return self.alloc_pat(PatKind::Error, expected.clone(), span);
                    }
                };
                let (lit, ty) = match lit_value(kind) {
                    Lit::Int(v) => {
                        let v = if l.is_negative() { -v } else { v };
                        let ty = self.infer.fresh(VarKind::Int);
                        self.obligations.push(Obligation::LitRange(v, ty.clone(), span));
                        (Lit::Int(v), ty)
                    }
                    Lit::Float(bits) => {
                        let value = f64::from_bits(bits);
                        let value = if l.is_negative() { -value } else { value };
                        (Lit::Float(value.to_bits()), self.infer.fresh(VarKind::Float))
                    }
                    Lit::Bool(b) => (Lit::Bool(b), Ty::Bool),
                    Lit::Char(c) => (Lit::Char(c), Ty::Char),
                    Lit::Str(s) => (Lit::Str(s), Ty::Str),
                    other => (other, Ty::Error),
                };
                // byte literals are integers but must match `u8`
                if !self.infer.unify(expected, &ty) {
                    let msg = format!(
                        "mismatched pattern: expected `{}`, found a literal of type `{}`",
                        self.show(expected),
                        self.show(&ty)
                    );
                    self.error(span, msg);
                }
                self.alloc_pat(PatKind::Lit(lit), expected.clone(), span)
            }
            ast::Pat::Ident(_) => match ident_res {
                Some(Res::Variant(adt, idx)) => {
                    self.add_ref(span, Symbol::Variant(adt, idx));
                    self.adt_pat(adt, Some(idx), Vec::new(), None, false, expected, by_ref, span)
                }
                Some(Res::Adt(adt)) => {
                    self.add_ref(span, Symbol::Def(adt));
                    self.adt_pat(adt, None, Vec::new(), None, false, expected, by_ref, span)
                }
                Some(Res::Value(id)) => {
                    let c = env.const_sig(id).expect("checked above");
                    self.add_ref(span, Symbol::Def(id));
                    if c.aggregate.is_some() || matches!(c.ty, Ty::Adt(..) | Ty::Array(..)) {
                        self.error(span, "a constant of a struct, enum, tuple or array type cannot be a pattern; compare with `==` in a guard");
                        return self.alloc_pat(PatKind::Error, expected.clone(), span);
                    }
                    if !self.infer.unify(expected, &c.ty) {
                        let msg = format!(
                            "mismatched pattern: expected `{}`, found constant of type `{}`",
                            self.show(expected),
                            self.show(&c.ty)
                        );
                        self.error(span, msg);
                    }
                    let Some(value) = c.value.clone() else {
                        self.unknown_in_pattern(c, span);
                        return self.alloc_pat(PatKind::Error, expected.clone(), span);
                    };
                    self.alloc_pat(PatKind::Lit(value), expected.clone(), span)
                }
                _ => self.alloc_pat(PatKind::Error, expected.clone(), span),
            },
            ast::Pat::Path(pp) => {
                let res = pp.path().map(|path| self.resolve_path(&path));
                match res {
                    Some(PathRes::Variant(adt, idx, _)) => self.adt_pat(
                        adt,
                        Some(idx),
                        Vec::new(),
                        None,
                        false,
                        expected,
                        by_ref,
                        span,
                    ),
                    Some(PathRes::Adt(adt, _))
                        if env.adt(adt).is_some_and(|a| a.is_unit_struct()) =>
                    {
                        self.adt_pat(adt, None, Vec::new(), None, false, expected, by_ref, span)
                    }
                    Some(PathRes::Lit(lit, ty)) => {
                        if !self.infer.unify(expected, &ty) {
                            self.error(span, "mismatched constant pattern");
                        }
                        self.alloc_pat(PatKind::Lit(lit), expected.clone(), span)
                    }
                    Some(PathRes::Const(id, _)) => {
                        let c = env.const_sig(id).expect("constant");
                        if c.of_trait.is_some()
                            && (c.aggregate.is_some()
                                || matches!(c.ty, Ty::Adt(..) | Ty::Array(..)))
                        {
                            self.error(span, "a constant of a struct, enum, tuple or array type cannot be a pattern; compare with `==` in a guard");
                            return self.alloc_pat(PatKind::Error, expected.clone(), span);
                        }
                        if !self.infer.unify(expected, &c.ty) {
                            self.error(span, "mismatched constant pattern");
                        }
                        let Some(value) = c.value.clone() else {
                            self.unknown_in_pattern(c, span);
                            return self.alloc_pat(PatKind::Error, expected.clone(), span);
                        };
                        self.alloc_pat(PatKind::Lit(value), expected.clone(), span)
                    }
                    Some(PathRes::Err) | None => {
                        self.alloc_pat(PatKind::Error, expected.clone(), span)
                    }
                    _ => {
                        self.error(span, "expected an enum variant or constant in pattern");
                        self.alloc_pat(PatKind::Error, expected.clone(), span)
                    }
                }
            }
            ast::Pat::TupleStruct(tp) => {
                let res = tp.path().map(|path| self.resolve_path(&path));
                let subs: Vec<ast::Pat> = tp.pats().collect();
                match res {
                    Some(PathRes::Variant(adt, idx, _)) => {
                        self.adt_pat(adt, Some(idx), subs, None, false, expected, by_ref, span)
                    }
                    Some(PathRes::Adt(adt, _)) if env.adt(adt).is_some_and(|a| a.tuple) => {
                        self.adt_pat(adt, None, subs, None, false, expected, by_ref, span)
                    }
                    Some(PathRes::Err) | None => {
                        for s in subs {
                            self.pat(Some(s), &Ty::Error, by_ref);
                        }
                        self.alloc_pat(PatKind::Error, expected.clone(), span)
                    }
                    _ => {
                        self.error(span, "expected a tuple-like enum variant in pattern");
                        for s in subs {
                            self.pat(Some(s), &Ty::Error, by_ref);
                        }
                        self.alloc_pat(PatKind::Error, expected.clone(), span)
                    }
                }
            }
            ast::Pat::Record(rp) => {
                let res = rp.path().map(|path| self.resolve_path(&path));
                let fields: Vec<ast::RecordPatField> = rp.fields().collect();
                let (adt, variant) = match res {
                    Some(PathRes::Variant(adt, idx, _)) => (adt, Some(idx)),
                    Some(PathRes::Adt(adt, _)) => (adt, None),
                    Some(PathRes::Err) | None => {
                        for f in fields {
                            self.pat(f.pat(), &Ty::Error, by_ref);
                        }
                        return self.alloc_pat(PatKind::Error, expected.clone(), span);
                    }
                    _ => {
                        self.error(span, "expected a struct or variant in pattern");
                        return self.alloc_pat(PatKind::Error, expected.clone(), span);
                    }
                };
                self.adt_pat(
                    adt,
                    variant,
                    Vec::new(),
                    Some(fields),
                    rp.has_rest(),
                    expected,
                    by_ref,
                    span,
                )
            }
            ast::Pat::Range(rp) => {
                let bound = |this: &mut Self, end: Option<ast::Pat>| -> Option<(Lit, Ty)> {
                    match end? {
                        ast::Pat::Literal(lit) => match lit_value(lit.kind().ok()?) {
                            Lit::Int(v) => {
                                let v = if lit.is_negative() { -v } else { v };
                                let ty = this.infer.fresh(VarKind::Int);
                                this.obligations.push(Obligation::LitRange(v, ty.clone(), span));
                                Some((Lit::Int(v), ty))
                            }
                            Lit::Char(c) => Some((Lit::Char(c), Ty::Char)),
                            _ => None,
                        },
                        ast::Pat::Ident(ip) => {
                            let name = ip.name()?.text();
                            if let Some((ty, lit)) = this.lookup_local_const(&name).cloned() {
                                return matches!(lit, Lit::Int(_) | Lit::Char(_))
                                    .then_some((lit, ty));
                            }
                            if let Some(Res::Value(id)) = this.resolver.value_named(&name)
                                && let Some(c) = env.const_sig(id)
                                && c.aggregate.is_none()
                            {
                                this.add_ref(sp(ip.syntax()), Symbol::Def(id));
                                let value = c.value.clone()?;
                                return matches!(value, Lit::Int(_) | Lit::Char(_))
                                    .then(|| (value, c.ty.clone()));
                            }
                            None
                        }
                        ast::Pat::Path(pp) => match pp.path().map(|p| this.resolve_path(&p)) {
                            Some(PathRes::Lit(lit, ty)) => {
                                matches!(lit, Lit::Int(_) | Lit::Char(_)).then_some((lit, ty))
                            }
                            Some(PathRes::Const(id, _)) => {
                                let c = env.const_sig(id)?;
                                let value = c.value.clone()?;
                                (c.aggregate.is_none()
                                    && matches!(value, Lit::Int(_) | Lit::Char(_)))
                                .then(|| (value, c.ty.clone()))
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                };
                let (low, high) = (bound(self, rp.start()), bound(self, rp.end()));
                let (Some((low, low_ty)), Some((high, high_ty))) = (low, high) else {
                    self.error(span, "a range pattern needs integer or character literals or constants at both ends");
                    return self.alloc_pat(PatKind::Error, expected.clone(), span);
                };
                if !self.infer.unify(expected, &low_ty) || !self.infer.unify(expected, &high_ty) {
                    let msg = format!(
                        "mismatched pattern: expected `{}`, found a range of `{}`",
                        self.show(expected),
                        self.show(&low_ty)
                    );
                    self.error(span, msg);
                }
                let inclusive = rp.is_inclusive();
                let empty = match (&low, &high) {
                    (Lit::Int(a), Lit::Int(b)) => a > b || (!inclusive && a == b),
                    (Lit::Char(a), Lit::Char(b)) => a > b || (!inclusive && a == b),
                    _ => false,
                };
                if empty {
                    self.error(span, "this range pattern is empty: its start is not below its end");
                }
                self.alloc_pat(PatKind::Range { low, high, inclusive }, expected.clone(), span)
            }
            ast::Pat::Tuple(tp) => {
                let subs: Vec<ast::Pat> = tp.pats().collect();
                let Some(adt) = self.resolver.tuple_type(subs.len()) else {
                    let most = crate::scope::MAX_TUPLE;
                    self.error(span, format!("a tuple has between 2 and {most} elements"));
                    for sub in subs {
                        self.pat(Some(sub), &Ty::Error, by_ref);
                    }
                    return self.alloc_pat(PatKind::Error, expected.clone(), span);
                };
                let mut targs: Vec<Ty> = subs.iter().map(|_| self.fresh()).collect();
                if !self.infer.unify(expected, &Ty::Adt(adt, targs.clone())) {
                    let msg = format!(
                        "mismatched pattern: expected `{}`, found a tuple of {} elements",
                        self.show(expected),
                        subs.len()
                    );
                    self.error(span, msg);
                    targs = subs.iter().map(|_| Ty::Error).collect();
                }
                let fields = subs
                    .into_iter()
                    .enumerate()
                    .map(|(i, sub)| (i as u32, self.pat(Some(sub), &targs[i], by_ref)))
                    .collect();
                self.alloc_pat(PatKind::Adt { adt, variant: None, fields }, expected.clone(), span)
            }
            ast::Pat::Or(_) => unreachable!("handled above"),
            ast::Pat::Wildcard(_) => unreachable!("handled above"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn adt_pat(
        &mut self,
        adt: DefId,
        variant: Option<u32>,
        tuple_subs: Vec<ast::Pat>,
        record: Option<Vec<ast::RecordPatField>>,
        has_rest: bool,
        expected: &Ty,
        by_ref: Option<bool>,
        span: Span,
    ) -> PatId {
        let env = self.env;
        let Some(def) = env.adt(adt) else {
            return self.alloc_pat(PatKind::Error, expected.clone(), span);
        };
        if variant.is_none() && def.is_enum() {
            self.error(span, format!("`{}` is an enum; match on one of its variants", def.name));
            return self.alloc_pat(PatKind::Error, expected.clone(), span);
        }
        let targs: Vec<Ty> = (0..def.generics.len()).map(|_| self.fresh()).collect();
        let adt_ty = Ty::Adt(adt, targs.clone());
        if !self.infer.unify(expected, &adt_ty) {
            let msg = format!(
                "mismatched pattern: expected `{}`, found `{}`",
                self.show(expected),
                def.name
            );
            self.error(span, msg);
        }
        let decl = def.fields(variant);
        let label = match variant {
            Some(v) => def.variants()[v as usize].name.clone(),
            None => def.name.clone(),
        };
        let mut fields = Vec::new();
        match record {
            None => {
                let is_tuple = match variant {
                    Some(v) => def.variants()[v as usize].kind == VariantKind::Tuple,
                    None => def.tuple,
                };
                if !tuple_subs.is_empty() && !is_tuple {
                    self.error(span, format!("`{label}` is not a tuple-like variant"));
                } else if tuple_subs.len() != decl.len() && (is_tuple || !tuple_subs.is_empty()) {
                    self.error(
                        span,
                        format!(
                            "`{label}` has {} field(s) but the pattern has {}",
                            decl.len(),
                            tuple_subs.len()
                        ),
                    );
                } else if is_tuple && tuple_subs.is_empty() && !decl.is_empty() {
                    self.error(
                        span,
                        format!("`{label}` has fields; write `{label}(..)` patterns for them"),
                    );
                }
                if variant.is_none() && def.package != self.scope.path {
                    // a field that is not `pub` can only be passed over
                    for (i, sub) in tuple_subs.iter().enumerate() {
                        if !matches!(sub, ast::Pat::Wildcard(_))
                            && decl.get(i).is_some_and(|f| !f.is_pub)
                        {
                            let message = format!("field `{i}` of `{}` is private", def.name);
                            self.coded(span, message, Code::Private, &def.name);
                        }
                    }
                }
                for (i, sub) in tuple_subs.into_iter().enumerate() {
                    let fty = decl.get(i).map_or(Ty::Error, |f| f.ty.subst(&targs));
                    let id = self.pat(Some(sub), &fty, by_ref);
                    if i < decl.len() {
                        fields.push((i as u32, id));
                    }
                }
            }
            Some(record_fields) => {
                let mut seen = HashSet::new();
                for f in record_fields {
                    let Some(name_ref) = f.name_ref() else { continue };
                    let name = name_ref.text();
                    let fspan = sp(name_ref.syntax());
                    let Some(index) = decl.iter().position(|d| d.name == name) else {
                        self.error(fspan, format!("`{label}` has no field named `{name}`"));
                        self.pat(f.pat(), &Ty::Error, by_ref);
                        continue;
                    };
                    if !seen.insert(index) {
                        self.error(fspan, format!("field `{name}` is bound more than once"));
                    }
                    if !decl[index].is_pub && def.package != self.scope.path {
                        self.coded(
                            fspan,
                            format!("field `{name}` of `{}` is private", def.name),
                            Code::Private,
                            &name,
                        );
                    }
                    let fty = decl[index].ty.subst(&targs);
                    let id = match f.pat() {
                        Some(sub) => {
                            self.refs.push(PendingRef {
                                span: fspan,
                                target: RefTarget::Field(adt, variant, index as u32, fty.clone()),
                                decl: false,
                            });
                            self.pat(Some(sub), &fty, by_ref)
                        }
                        None => {
                            // shorthand `Point { x, y }` binds the field to a local of that name
                            let ty = match by_ref {
                                Some(m) => Ty::reference(fty.clone(), m),
                                None => fty.clone(),
                            };
                            let local = self.declare(&name, ty, false, fspan);
                            self.refs.push(PendingRef {
                                span: fspan,
                                target: RefTarget::Field(adt, variant, index as u32, fty.clone()),
                                decl: false,
                            });
                            self.shorthands.insert(fspan);
                            self.alloc_pat(PatKind::Bind { local, by_ref }, fty, fspan)
                        }
                    };
                    fields.push((index as u32, id));
                }
                if !has_rest && seen.len() != decl.len() {
                    let missing: Vec<&str> = decl
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !seen.contains(i))
                        .map(|(_, d)| d.name.as_str())
                        .collect();
                    self.error(
                        span,
                        format!(
                            "pattern does not mention field(s) `{}`; add them or `..`",
                            missing.join("`, `")
                        ),
                    );
                }
            }
        }
        self.alloc_pat(PatKind::Adt { adt, variant, fields }, expected.clone(), span)
    }

    /// Say why a constant without a value cannot be a pattern, where nothing else does.
    fn unknown_in_pattern(&mut self, c: &crate::scope::ConstSig, span: Span) {
        if c.eval_in_mir || !c.generics.is_empty() {
            let msg = format!(
                "the value of `{}` is not known here, so it cannot be a pattern; compare with `==` in a guard",
                c.name
            );
            self.error(span, msg);
        }
    }
}
