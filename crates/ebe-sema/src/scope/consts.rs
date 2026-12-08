use super::*;

/// Evaluates the constants of a package, in whatever order they refer to each other.
pub(super) struct ConstCx<'a> {
    pub(super) input: &'a PackageInput<'a>,
    pub(super) env: &'a Env,
    pub(super) types: &'a BTreeMap<String, DefId>,
    pub(super) values: &'a BTreeMap<String, DefId>,
    pub(super) imports: &'a BTreeMap<FileId, BTreeMap<String, Import>>,
    pub(super) own_arity: &'a HashMap<DefId, usize>,
    pub(super) own_traits: &'a BTreeMap<DefId, usize>,
    pub(super) assoc_consts: &'a BTreeMap<DefId, BTreeMap<String, DefId>>,
    pub(super) aliases: &'a BTreeMap<DefId, AliasSig>,
    pub(super) done: BTreeMap<DefId, ConstSig>,
    pub(super) visiting: Vec<DefId>,
    pub(super) diags: Vec<(FileId, Diagnostic)>,
    /// The constants of struct, enum, tuple and array types, left for `define_aggregates`,
    /// which runs once the types are known.
    pub(super) pending: Vec<DefId>,
}

impl ConstCx<'_> {
    /// Evaluate one constant and record it. Problems are reported on the constant.
    pub(super) fn define(&mut self, id: DefId) -> Option<Lit> {
        if let Some(sig) = self.done.get(&id) {
            return Some(sig.value.clone());
        }
        let tree = self.input.files.iter().find(|(file, _)| *file == id.file)?.1;
        let def = tree.def(id.index)?;
        let DefKind::Const(decl) = &def.kind else { return None };
        if self.visiting.contains(&id) {
            return None;
        }
        self.visiting.push(id);
        let resolver = Resolver {
            env: self.env,
            pkg: &self.input.path,
            file: None,
            types: self.types,
            values: self.values,
            imports: self.imports.get(&id.file),
            own_arity: Some(self.own_arity),
            own_consts: None,
            own_traits: Some(self.own_traits),
            own_trait_defs: None,
            own_unsized: None,
            own_assoc_consts: Some(self.assoc_consts),
            own_aliases: Some(self.aliases),
        };
        let mut local = Vec::new();
        let cx = TyCx::new(&[], None);
        let ty = resolver.resolve_type(&decl.ty, &cx, &mut local);
        if matches!(ty, Ty::Adt(..) | Ty::Array(..)) {
            // a value made of parts: worked out once the types are known
            self.visiting.pop();
            self.diags.extend(local.into_iter().map(|d| (id.file, d)));
            self.done.insert(
                id,
                ConstSig { id, name: def.name.clone(), ty, value: Lit::Int(0), is_pub: def.is_pub, aggregate: None },
            );
            self.pending.push(id);
            return None;
        }
        if !matches!(ty, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Error) {
            local.push(Diagnostic::error(
                def.name_span,
                "constants must have a number, `bool`, `char` or `str` type, or a struct, enum, tuple or array type made of them",
            ));
        }
        let own_files: Vec<FileId> = self.input.files.iter().map(|f| f.0).collect();
        let evaluated = match &decl.value {
            // not a constant expression: the item tree said so already
            None => None,
            Some(expr) => {
                let result = consteval::eval(expr, &mut |path| {
                    let other = resolver.const_id(path)?;
                    let shown = path.join("::");
                    if own_files.contains(&other.file) {
                        if self.visiting.contains(&other) {
                            return Err(format!("constant `{shown}` depends on itself"));
                        }
                        self.define(other).ok_or_else(|| format!("`{shown}` is not a usable constant"))
                    } else {
                        self.env
                            .const_sig(other)
                            .map(|c| c.value.clone())
                            .ok_or_else(|| format!("`{shown}` is not a constant"))
                    }
                });
                match result {
                    Ok(value) => Some(value),
                    Err(message) => {
                        local.push(Diagnostic::error(def.name_span, message));
                        None
                    }
                }
            }
        };
        self.visiting.pop();
        let usable = evaluated.is_some();
        let value = evaluated.unwrap_or(Lit::Int(0));
        let fits = matches!(
            (&ty, &value),
            (Ty::Int(_), Lit::Int(_))
                | (Ty::Float(_), Lit::Float(_) | Lit::Int(_))
                | (Ty::Bool, Lit::Bool(_))
                | (Ty::Char, Lit::Char(_))
                | (Ty::Str, Lit::Str(_))
                | (Ty::Error, _)
        );
        if !fits && usable {
            local.push(Diagnostic::error(
                def.name_span,
                format!("the value of constant `{}` does not match its type", def.name),
            ));
        }
        if let (Ty::Int(int), Lit::Int(v)) = (&ty, &value) {
            let (min, max) = int.range();
            if *v < min || *v > max {
                local.push(Diagnostic::error(
                    def.name_span,
                    format!("constant out of range for `{}`", int.name()),
                ));
            }
        }
        let value = match (&ty, value) {
            (Ty::Float(_), Lit::Int(v)) => Lit::Float((v as f64).to_bits()),
            (_, v) => v,
        };
        self.diags.extend(local.into_iter().map(|d| (id.file, d)));
        self.done.insert(
            id,
            ConstSig { id, name: def.name.clone(), ty, value: value.clone(), is_pub: def.is_pub, aggregate: None },
        );
        usable.then_some(value)
    }
}

/// The values of the constants of struct, enum, tuple and array types of a package.
pub(super) struct AggCx<'a> {
    pub(super) input: &'a PackageInput<'a>,
    pub(super) env: &'a Env,
    pub(super) types: &'a BTreeMap<String, DefId>,
    pub(super) values: &'a BTreeMap<String, DefId>,
    pub(super) imports: &'a BTreeMap<FileId, BTreeMap<String, Import>>,
    pub(super) own_arity: &'a HashMap<DefId, usize>,
    pub(super) own_traits: &'a BTreeMap<DefId, usize>,
    pub(super) assoc_consts: &'a BTreeMap<DefId, BTreeMap<String, DefId>>,
    pub(super) aliases: &'a BTreeMap<DefId, AliasSig>,
    pub(super) adts: &'a BTreeMap<DefId, AdtDef>,
    pub(super) consts: &'a mut BTreeMap<DefId, ConstSig>,
    pub(super) visiting: Vec<DefId>,
    pub(super) diags: Vec<(FileId, Diagnostic)>,
}

impl AggCx<'_> {
    fn adt(&self, id: DefId) -> Option<AdtDef> {
        self.adts.get(&id).cloned().or_else(|| self.env.adt(id).cloned())
    }

    /// A type as a message shows it, also one of the package being built.
    fn show(&self, ty: &Ty) -> String {
        match ty {
            Ty::Adt(id, args) if self.adts.contains_key(id) => {
                let name = self.adts[id].name.clone();
                if args.is_empty() {
                    name
                } else {
                    format!("{name}<{}>", args.iter().map(|a| self.show(a)).collect::<Vec<_>>().join(", "))
                }
            }
            Ty::Array(elem, n) => format!("[{}; {n}]", self.show(elem)),
            other => self.env.display(other, &[]),
        }
    }

    /// Work out one constant, or say why it cannot be.
    pub(super) fn define(&mut self, id: DefId) -> Option<ConstVal> {
        if let Some(value) = self.consts.get(&id).and_then(|c| c.aggregate.clone()) {
            return Some(value);
        }
        if self.visiting.contains(&id) {
            return None;
        }
        let tree = self.input.files.iter().find(|(file, _)| *file == id.file)?.1;
        let def = tree.def(id.index)?;
        let DefKind::Const(decl) = &def.kind else { return None };
        let ty = self.consts.get(&id)?.ty.clone();
        if let Err(why) = self.allowed(&ty, &mut Vec::new()) {
            self.diags.push((id.file, Diagnostic::error(def.name_span, why)));
            return None;
        }
        let expr = decl.value.clone()?;
        self.visiting.push(id);
        let result = self.value(id.file, &expr, &ty);
        self.visiting.pop();
        match result {
            Ok(value) => {
                if let Some(sig) = self.consts.get_mut(&id) {
                    sig.aggregate = Some(value.clone());
                }
                Some(value)
            }
            Err(why) => {
                self.diags.push((id.file, Diagnostic::error(def.name_span, why)));
                None
            }
        }
    }

    /// Whether a constant can be of type `ty`: made of numbers, `bool`, `char` and `str`,
    /// with nothing that cleans up after itself or points elsewhere.
    fn allowed(&self, ty: &Ty, seen: &mut Vec<Ty>) -> Result<(), String> {
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit | Ty::Error => Ok(()),
            Ty::Array(elem, _) => self.allowed(elem, seen),
            Ty::Adt(id, args) => {
                if seen.contains(ty) {
                    return Ok(());
                }
                seen.push(ty.clone());
                let def = self.adt(*id).ok_or("an unknown type")?;
                let shown = self.show(ty);
                if def.drop_fn.is_some() {
                    return Err(format!("a constant cannot be a `{shown}`, which cleans up after itself; make it a `static`"));
                }
                let fields: Vec<Ty> = match &def.kind {
                    AdtKind::Struct(fields) => fields.iter().map(|f| f.ty.subst(args)).collect(),
                    AdtKind::Enum(variants) => variants.iter().flat_map(|v| v.fields.iter().map(|f| f.ty.subst(args))).collect(),
                };
                fields.iter().try_for_each(|f| self.allowed(f, seen))
            }
            other => Err(format!(
                "a constant cannot hold a `{}`: only numbers, `bool`, `char`, `str`, and structs, enums, tuples and arrays of them; make it a `static`",
                self.show(other)
            )),
        }
    }

    fn resolver(&self, file: FileId) -> Resolver<'_> {
        Resolver {
            env: self.env,
            pkg: &self.input.path,
            file: None,
            types: self.types,
            values: self.values,
            imports: self.imports.get(&file),
            own_arity: Some(self.own_arity),
            own_consts: None,
            own_traits: Some(self.own_traits),
            own_trait_defs: None,
            own_unsized: None,
            own_assoc_consts: Some(self.assoc_consts),
            own_aliases: Some(self.aliases),
        }
    }

    /// Another constant `path` names, of type `ty`.
    fn named(&mut self, file: FileId, path: &[String], ty: &Ty) -> Result<ConstVal, String> {
        let shown = path.join("::");
        let id = self.resolver(file).const_id(path)?;
        let sig_ty = match self.consts.get(&id) {
            Some(sig) => sig.ty.clone(),
            None => self.env.const_sig(id).ok_or_else(|| format!("`{shown}` is not a constant"))?.ty.clone(),
        };
        if &sig_ty != ty {
            return Err(format!(
                "`{shown}` is a `{}`, where a `{}` is wanted",
                self.show(&sig_ty),
                self.show(ty)
            ));
        }
        if self.visiting.contains(&id) {
            return Err(format!("constant `{shown}` depends on itself"));
        }
        let value = if self.consts.contains_key(&id) {
            match self.consts.get(&id).and_then(|c| c.aggregate.clone()) {
                Some(value) => Some(value),
                None => self.define(id),
            }
        } else {
            self.env.const_sig(id).and_then(|c| c.aggregate.clone())
        };
        value.ok_or_else(|| format!("`{shown}` is not a usable constant"))
    }

    /// The value of `expr` as a value of type `ty`.
    fn value(&mut self, file: FileId, expr: &ConstExpr, ty: &Ty) -> Result<ConstVal, String> {
        let shown = self.show(ty);
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str => {
                let consts = &*self.consts;
                let env = self.env;
                let resolver = self.resolver(file);
                let lit = consteval::eval(expr, &mut |path| {
                    let id = resolver.const_id(path)?;
                    consts
                        .get(&id)
                        .or_else(|| env.const_sig(id))
                        .filter(|c| c.aggregate.is_none())
                        .map(|c| c.value.clone())
                        .ok_or_else(|| format!("`{}` is not a constant of a number, `bool`, `char` or `str`", path.join("::")))
                })?;
                let lit = match (ty, lit) {
                    (Ty::Int(int), Lit::Int(v)) => {
                        let (min, max) = int.range();
                        if v < min || v > max {
                            return Err(format!("{v} is out of range for `{}`", int.name()));
                        }
                        Lit::Int(v)
                    }
                    (Ty::Float(_), Lit::Int(v)) => Lit::Float((v as f64).to_bits()),
                    (Ty::Float(_), lit @ Lit::Float(_)) | (Ty::Bool, lit @ Lit::Bool(_)) | (Ty::Char, lit @ Lit::Char(_)) | (Ty::Str, lit @ Lit::Str(_)) => lit,
                    (_, _) => return Err(format!("this is not a `{shown}`")),
                };
                Ok(ConstVal::Lit(lit))
            }
            Ty::Unit => Ok(ConstVal::Fields { variant: None, fields: Vec::new() }),
            Ty::Array(elem, n) => match expr {
                ConstExpr::Array(items) => {
                    if items.len() as u64 != *n {
                        return Err(format!("{} elements, where a `{shown}` has {n}", items.len()));
                    }
                    let elems: Result<Vec<ConstVal>, String> = items.iter().map(|item| self.value(file, item, elem)).collect();
                    Ok(ConstVal::Elems(elems?))
                }
                ConstExpr::Repeat(item, len) => {
                    let len = match self.value(file, len, &Ty::USIZE)? {
                        ConstVal::Lit(Lit::Int(len)) => len as u64,
                        _ => return Err("the length of `[value; length]` must be a number".into()),
                    };
                    if len != *n {
                        return Err(format!("{len} elements, where a `{shown}` has {n}"));
                    }
                    let one = self.value(file, item, elem)?;
                    Ok(ConstVal::Elems(vec![one; len as usize]))
                }
                ConstExpr::Path(path) => self.named(file, path, ty),
                _ => Err(format!("this is not a `{shown}`")),
            },
            Ty::Adt(id, args) => {
                let def = self.adt(*id).ok_or("an unknown type")?;
                let field_tys = |variant: Option<usize>| -> Vec<(String, Ty)> {
                    def.fields(variant.map(|v| v as u32)).iter().map(|f| (f.name.clone(), f.ty.subst(args))).collect()
                };
                // the variant a path names, when the type is an enum: `Color::Red`, `Some`
                let variant_of = |this: &Self, path: &[String]| -> Option<usize> {
                    let AdtKind::Enum(variants) = &def.kind else { return None };
                    let (last, head) = path.split_last()?;
                    let index = variants.iter().position(|v| &v.name == last)?;
                    let named_here = head.is_empty() && matches!(last.as_str(), "Some" | "None" | "Ok" | "Err");
                    let same = !head.is_empty() && this.resolver(file).resolve_adt_path(head) == Some(*id);
                    (named_here || same).then_some(index)
                };
                let is_this_struct = |this: &Self, path: &[String]| {
                    matches!(def.kind, AdtKind::Struct(_)) && this.resolver(file).resolve_adt_path(path) == Some(*id)
                };
                match expr {
                    ConstExpr::Struct { path, fields } => {
                        let variant = if is_this_struct(self, path) {
                            None
                        } else {
                            Some(variant_of(self, path).ok_or_else(|| format!("this is not a `{shown}`"))?)
                        };
                        let wanted = field_tys(variant);
                        let mut out = Vec::with_capacity(wanted.len());
                        for (name, field_ty) in &wanted {
                            let given = fields.iter().find(|(n, _)| n == name).ok_or_else(|| format!("field `{name}` is missing"))?;
                            out.push(self.value(file, &given.1, field_ty)?);
                        }
                        if let Some((extra, _)) = fields.iter().find(|(n, _)| !wanted.iter().any(|(w, _)| w == n)) {
                            return Err(format!("`{shown}` has no field `{extra}`"));
                        }
                        Ok(ConstVal::Fields { variant: variant.map(|v| v as u32), fields: out })
                    }
                    ConstExpr::Call { path, args: given } => {
                        let variant = if is_this_struct(self, path) {
                            None
                        } else {
                            Some(variant_of(self, path).ok_or_else(|| format!("this is not a `{shown}`"))?)
                        };
                        let wanted = field_tys(variant);
                        if wanted.len() != given.len() {
                            return Err(format!("{} values, where {} are wanted", given.len(), wanted.len()));
                        }
                        let fields: Result<Vec<ConstVal>, String> =
                            wanted.iter().zip(given).map(|((_, field_ty), e)| self.value(file, e, field_ty)).collect();
                        Ok(ConstVal::Fields { variant: variant.map(|v| v as u32), fields: fields? })
                    }
                    ConstExpr::Tuple(items) => {
                        let wanted = field_tys(None);
                        if !matches!(def.kind, AdtKind::Struct(_)) || wanted.len() != items.len() || self.resolver(file).tuple_type(items.len()) != Some(*id) {
                            return Err(format!("this is not a `{shown}`"));
                        }
                        let fields: Result<Vec<ConstVal>, String> =
                            wanted.iter().zip(items).map(|((_, field_ty), e)| self.value(file, e, field_ty)).collect();
                        Ok(ConstVal::Fields { variant: None, fields: fields? })
                    }
                    ConstExpr::Path(path) => match variant_of(self, path) {
                        Some(index) if field_tys(Some(index)).is_empty() => {
                            Ok(ConstVal::Fields { variant: Some(index as u32), fields: Vec::new() })
                        }
                        Some(_) => Err(format!("variant `{}` has fields", path.join("::"))),
                        None => self.named(file, path, ty),
                    },
                    _ => Err(format!("this is not a `{shown}`")),
                }
            }
            _ => Err(format!("a constant cannot be a `{shown}`")),
        }
    }
}


/// Resolves the type aliases of a package, each after the aliases it names.
pub(super) struct AliasCx<'a> {
    pub(super) input: &'a PackageInput<'a>,
    pub(super) env: &'a Env,
    pub(super) types: &'a BTreeMap<String, DefId>,
    pub(super) values: &'a BTreeMap<String, DefId>,
    pub(super) imports: &'a BTreeMap<FileId, BTreeMap<String, Import>>,
    pub(super) own_arity: &'a HashMap<DefId, usize>,
    pub(super) own_traits: &'a BTreeMap<DefId, usize>,
    pub(super) own_unsized: &'a HashMap<DefId, Vec<u32>>,
    pub(super) own_consts: Option<&'a BTreeMap<DefId, ConstSig>>,
    pub(super) assoc_consts: &'a BTreeMap<DefId, BTreeMap<String, DefId>>,
    pub(super) done: BTreeMap<DefId, AliasSig>,
    pub(super) visiting: Vec<DefId>,
    pub(super) diags: Vec<(FileId, Diagnostic)>,
}

impl AliasCx<'_> {
    fn resolver(&self, file: FileId) -> Resolver<'_> {
        Resolver {
            env: self.env,
            pkg: &self.input.path,
            file: None,
            types: self.types,
            values: self.values,
            imports: self.imports.get(&file),
            own_arity: Some(self.own_arity),
            own_consts: self.own_consts,
            own_traits: Some(self.own_traits),
            own_trait_defs: None,
            own_unsized: Some(self.own_unsized),
            own_assoc_consts: Some(self.assoc_consts),
            own_aliases: Some(&self.done),
        }
    }

    /// Every alias of the package.
    pub(super) fn define_all(&mut self) {
        for (file, tree) in &self.input.files {
            for (index, def) in tree.defs.iter().enumerate() {
                if matches!(def.kind, DefKind::TypeAlias(_)) {
                    self.define(DefId { file: *file, index: tree.def_index(index) });
                }
            }
        }
    }

    fn define(&mut self, id: DefId) {
        if self.done.contains_key(&id) || self.visiting.contains(&id) {
            return;
        }
        let Some(tree) = self.input.files.iter().find(|(file, _)| *file == id.file).map(|f| f.1) else { return };
        let Some(def) = tree.def(id.index) else { return };
        let DefKind::TypeAlias(target) = &def.kind else { return };
        self.visiting.push(id);
        // the aliases this one names come first
        let mut named = Vec::new();
        type_paths(target, &mut named);
        let mut cycle = false;
        for segments in named {
            if segments.len() == 1 && def.generics.contains(&segments[0]) {
                continue;
            }
            let Ok(other) = self.resolver(id.file).resolve_type_path(&segments) else { continue };
            if other == id || self.visiting.contains(&other) {
                cycle = true;
            } else if self.input.files.iter().any(|(file, _)| *file == other.file) {
                self.define(other);
            }
        }
        self.visiting.pop();
        let mut local = Vec::new();
        let ty = if cycle {
            local.push(Diagnostic::error(
                def.name_span,
                format!("type alias `{}` stands for a type that names it again; a type alias cannot refer to itself", def.name),
            ));
            Ty::Error
        } else {
            let cx = TyCx::new(&def.generics, None);
            self.resolver(id.file).resolve_type(target, &cx, &mut local)
        };
        self.diags.extend(local.into_iter().map(|d| (id.file, d)));
        self.done.insert(id, AliasSig { id, name: def.name.clone(), generics: def.generics.clone(), ty, is_pub: def.is_pub });
    }
}

/// The paths of the named types in `ty`, at any depth.
fn type_paths(ty: &TypeRef, out: &mut Vec<Vec<String>>) {
    match ty {
        TypeRef::Path { segments, args, .. } => {
            out.push(segments.clone());
            args.iter().for_each(|a| type_paths(a, out));
        }
        TypeRef::Ref(t, _) | TypeRef::Ptr(t) | TypeRef::Array(t, _, _) | TypeRef::SliceMut(t) | TypeRef::Slice(t) => {
            type_paths(t, out)
        }
        TypeRef::FnPtr(params, ret) | TypeRef::Closure(_, params, ret) => {
            params.iter().for_each(|p| type_paths(p, out));
            type_paths(ret, out);
        }
        TypeRef::Tuple(items, _) => items.iter().for_each(|t| type_paths(t, out)),
        TypeRef::Dyn(bound) => bound.args.iter().chain(bound.assoc.iter().map(|(_, t)| t)).for_each(|t| type_paths(t, out)),
        TypeRef::Unit | TypeRef::Never | TypeRef::Infer(_) | TypeRef::Error => {}
    }
}
