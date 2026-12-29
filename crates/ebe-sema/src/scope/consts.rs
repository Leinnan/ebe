use super::trait_consts::{DeclaredTy, DefaultConst, TraitConsts};
use super::*;
use crate::ty::IntTy;

/// Evaluates the constants of a package, in whatever order they refer to each other.
pub(super) struct ConstCx<'a> {
    pub(super) input: &'a PackageInput<'a>,
    pub(super) env: &'a Env,
    pub(super) types: &'a BTreeMap<String, DefId>,
    pub(super) values: &'a BTreeMap<String, DefId>,
    pub(super) imports: &'a BTreeMap<FileId, BTreeMap<String, Import>>,
    pub(super) own_arity: &'a HashMap<DefId, usize>,
    pub(super) own_traits: &'a BTreeMap<DefId, usize>,
    pub(super) assoc_consts: &'a AssocConsts,
    /// The aliases as they are without the constants; one that the type of a constant
    /// names is worked out again here once the constants of its array lengths are known.
    pub(super) aliases: BTreeMap<DefId, AliasSig>,
    pub(super) own_unsized: &'a HashMap<DefId, Vec<u32>>,
    pub(super) trait_consts: &'a TraitConsts,
    pub(super) done: BTreeMap<DefId, ConstSig>,
    pub(super) visiting: Vec<DefId>,
    pub(super) diags: Vec<(FileId, Diagnostic)>,
    /// The constants of struct, enum, tuple and array types, left for `define_aggregates`,
    /// which runs once the types are known.
    pub(super) pending: Vec<DefId>,
}

impl ConstCx<'_> {
    fn resolver(&self, file: FileId) -> Resolver<'_> {
        let resolver = Resolver {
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
            own_aliases: Some(&self.aliases),
        };
        elsewhere(resolver, self.input, file)
    }

    /// Evaluate the constants that the array lengths in `ty` name, so that the type can be
    /// resolved, and work out again the aliases in it whose lengths name constants.
    /// `seen` holds the aliases being looked through.
    fn lengths_of(
        &mut self,
        file: FileId,
        ty: &TypeRef,
        seen: &mut Vec<DefId>,
    ) -> Result<(), String> {
        let mut lengths = Vec::new();
        let mut named = Vec::new();
        array_lengths(ty, &mut lengths);
        type_paths(ty, &mut named);
        for path in lengths {
            let Ok(other) = self.resolver(file).const_id(&path) else { continue };
            if !self.input.files.iter().any(|(f, _)| *f == other.file) {
                continue;
            }
            if self.visiting.contains(&other) {
                return Err(format!("constant `{}` depends on itself", path.join("::")));
            }
            self.define(other);
        }
        for segments in named {
            let Ok(alias) = self.resolver(file).resolve_type_path(&segments) else { continue };
            if seen.contains(&alias) {
                continue;
            }
            let Some(tree) = self.input.files.iter().find(|(f, _)| *f == alias.file).map(|f| f.1)
            else {
                continue;
            };
            let Some(def) = tree.def(alias.index) else { continue };
            let DefKind::TypeAlias(target) = &def.kind else { continue };
            let mut lengths = Vec::new();
            array_lengths(target, &mut lengths);
            seen.push(alias);
            let inner = self.lengths_of(alias.file, target, seen);
            seen.pop();
            inner?;
            // only an alias that the constants change: the others are right as they are
            if lengths.is_empty() && self.aliases.get(&alias).is_some_and(|a| a.ty != Ty::Error) {
                continue;
            }
            let ty = {
                let mut resolver = self.resolver(alias.file);
                resolver.own_consts = Some(&self.done);
                resolver.own_unsized = Some(self.own_unsized);
                // what is wrong with the alias is reported when the aliases are worked out
                resolver.resolve_type(target, &TyCx::new(&def.generics, None), &mut Vec::new())
            };
            if let Some(sig) = self.aliases.get_mut(&alias) {
                sig.ty = ty;
            }
        }
        Ok(())
    }

    /// Evaluate one constant and record it. Problems are reported on the constant.
    pub(super) fn define(&mut self, id: DefId) -> Option<Lit> {
        if let Some(sig) = self.done.get(&id) {
            return sig.value.clone();
        }
        let source = source(self.input, self.trait_consts, id)?;
        if self.visiting.contains(&id) {
            return None;
        }
        self.visiting.push(id);
        let unusable = |ty: Ty| ConstSig {
            id,
            name: source.name.clone(),
            ty,
            value: match self.input.known.get(&id) {
                Some(KnownConst::Value(value)) => Some(value.clone()),
                _ => None,
            },
            is_pub: source.is_pub,
            aggregate: None,
            eval_in_mir: false,
            init: None,
            generics: Vec::new(),
            of_trait: source.of_trait,
        };
        if !source.generics.is_empty() {
            // Generic impl constant: resolved and given an `eval_in_mir` `FnSig` in step 4
            // once the enclosing impl's `self_ty` is known.
            self.visiting.pop();
            let generics = source.generics.clone();
            self.done.insert(id, ConstSig { eval_in_mir: true, generics, ..unusable(Ty::Error) });
            return None;
        }
        let mut local = Vec::new();
        let ty = match &source.ty {
            SourceTy::Written(written) => {
                // the constants that array lengths in the type name come first: `[i32; LEN]`
                if let Err(message) = self.lengths_of(source.file, written, &mut Vec::new()) {
                    self.visiting.pop();
                    self.diags.push(source.problem(message));
                    self.done.insert(id, unusable(Ty::Error));
                    return None;
                }
                let mut resolver = self.resolver(source.file);
                resolver.own_consts = Some(&self.done);
                // `Self`, in a constant of an impl of a trait for a type with arguments
                let self_ty =
                    source.self_of.and_then(|at| self.trait_consts.impls[at].targs.first());
                resolver.resolve_type(written, &TyCx::new(&[], self_ty), &mut local)
            }
            SourceTy::Default(default) => self.default_ty(default),
        };
        // what is wrong with the type is said for it, and nothing about the value would help
        if matches!(ty, Ty::Error) && !local.is_empty() {
            self.visiting.pop();
            self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
            self.done.insert(id, unusable(ty));
            return None;
        }
        if matches!(ty, Ty::Adt(..) | Ty::Array(..) | Ty::Slice(_, false))
            || source.value.is_none()
            || source.value.as_ref().is_some_and(consteval::needs_agg_phase)
        {
            // a value made of parts, or one that reads aggregate fields/indices, type layouts,
            // or needs MIR CTFE (`const fn` / block): worked out once the types are known
            self.visiting.pop();
            self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
            self.done.insert(id, unusable(ty));
            self.pending.push(id);
            return None;
        }
        if !matches!(ty, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Error) {
            local.push(Diagnostic::error(
                source.at.1,
                "constants must have a number, `bool`, `char` or `str` type, or a struct, enum, tuple, array or slice type made of them",
            ));
        }
        let own_files: Vec<FileId> = self.input.files.iter().map(|f| f.0).collect();
        let expected_int = match &ty {
            Ty::Int(int) => Some(*int),
            _ => None,
        };
        let mut deferred = false;
        // whether the value names a constant that only running code works out
        let mut needs_mir = false;
        let evaluated = match &source.value {
            // not a constant expression: the item tree said so already
            None => None,
            Some(expr) => {
                // found before the evaluation, which may work out other constants
                let mut named = Vec::new();
                const_paths(expr, &mut named);
                let ids: Vec<(Vec<String>, Result<DefId, String>)> = {
                    named
                        .into_iter()
                        .map(|path| {
                            let id = self.named_id(&source, &path);
                            (path, id)
                        })
                        .collect()
                };
                let result = consteval::eval_typed(expr, expected_int, &mut |path| {
                    let other = match ids.iter().find(|(p, _)| p == path) {
                        Some((_, found)) => found.clone()?,
                        None => self.named_id(&source, path)?,
                    };
                    let shown = path.join("::");
                    if own_files.contains(&other.file) {
                        if self.visiting.contains(&other) {
                            return Err(format!("constant `{shown}` depends on itself"));
                        }
                        if self.pending.contains(&other) {
                            deferred = true;
                            return Err(String::new());
                        }
                        match self.define(other) {
                            Some(v) => Ok(v),
                            None if self.pending.contains(&other) => {
                                deferred = true;
                                Err(String::new())
                            }
                            None => match self.done.get(&other) {
                                Some(sig) => {
                                    needs_mir |= sig.eval_in_mir;
                                    Err(String::new())
                                }
                                // as a trait declares it, with a default that only running
                                // code works out
                                None if self::source(self.input, self.trait_consts, other)
                                    .is_none() =>
                                {
                                    needs_mir = true;
                                    Err(String::new())
                                }
                                None => Err(format!("`{shown}` is not a usable constant")),
                            },
                        }
                    } else {
                        let sig = self
                            .env
                            .const_sig(other)
                            .ok_or_else(|| format!("`{shown}` is not a constant"))?;
                        sig.value.clone().ok_or_else(|| {
                            needs_mir |= sig.eval_in_mir || !sig.generics.is_empty();
                            String::new()
                        })
                    }
                });
                if deferred {
                    self.visiting.pop();
                    self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
                    self.done.insert(id, unusable(ty));
                    self.pending.push(id);
                    return None;
                }
                match result {
                    Ok(value) => Some(value),
                    Err(_message) if needs_mir || expr_has_non_include_call(expr) => {
                        self.visiting.pop();
                        self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
                        let failure = match self.input.known.get(&id) {
                            Some(KnownConst::Unusable(failure)) => failure.as_ref(),
                            _ => None,
                        };
                        // once said, it is in error like any other
                        self.diags.extend(failure.map(|failure| source.failure(failure)));
                        self.done.insert(
                            id,
                            ConstSig { eval_in_mir: failure.is_none(), ..unusable(ty) },
                        );
                        return None;
                    }
                    // nothing to add to what was said of the impl already
                    Err(message) if message.is_empty() => None,
                    Err(message) => {
                        local.push(source.problem(message).1);
                        None
                    }
                }
            }
        };
        self.visiting.pop();
        let Some(value) = evaluated else {
            self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
            self.done.insert(id, unusable(ty));
            return None;
        };
        let fits = matches!(
            (&ty, &value),
            (Ty::Int(_), Lit::Int(_))
                | (Ty::Float(_), Lit::Float(_) | Lit::Int(_))
                | (Ty::Bool, Lit::Bool(_))
                | (Ty::Char, Lit::Char(_))
                | (Ty::Str, Lit::Str(_))
                | (Ty::Error, _)
        );
        // a default of the wrong type is reported where the trait declares it
        if !fits && !matches!(source.ty, SourceTy::Default(_)) {
            local.push(
                source
                    .problem(format!(
                        "the value of constant `{}` does not match its type",
                        source.name
                    ))
                    .1,
            );
        }
        if let (Ty::Int(int), Lit::Int(v)) = (&ty, &value) {
            let (min, max) = int.range();
            if *v < min || *v > max {
                local.push(source.problem(format!("constant out of range for `{}`", int.name())).1);
            }
        }
        let value = match (&ty, value) {
            (Ty::Float(_), Lit::Int(v)) => Lit::Float((v as f64).to_bits()),
            (_, v) => v,
        };
        if let (Ty::Float(crate::ty::FloatTy::F32), Lit::Float(bits)) = (&ty, &value) {
            let v = f64::from_bits(*bits);
            if v.is_finite() && (v as f32).is_infinite() {
                local.push(source.problem("constant out of range for `f32`".into()).1);
            }
        }
        self.diags.extend(local.into_iter().map(|d| (source.at.0, d)));
        self.done.insert(id, ConstSig { value: Some(value.clone()), ..unusable(ty) });
        Some(value)
    }

    /// The type of a constant an impl takes from a default.
    fn default_ty(&self, default: &DefaultConst) -> Ty {
        let targs = &self.trait_consts.impls[default.imp].targs;
        match &default.ty {
            DeclaredTy::Known(ty) => ty.subst(targs),
            DeclaredTy::Written { ty, generics } => {
                let mut resolver = self.resolver(default.trait_id.file);
                resolver.own_consts = Some(&self.done);
                let cx = TyCx::new(generics, Some(&Ty::Param(0)));
                // what is wrong with it is reported where the trait declares it
                resolver.resolve_type(ty, &cx, &mut Vec::new()).subst(targs)
            }
        }
    }

    /// The constant a path in the value of `source` names.
    fn named_id(&self, source: &Source, path: &[String]) -> Result<DefId, String> {
        if let ([first, name], Some(at)) = (path, source.self_of)
            && first == "Self"
        {
            return self.trait_consts.named(self.env, &self.input.path, at, name);
        }
        self.resolver(source.file).const_id(path)
    }
}

/// What a constant is worked out from: its definition, or the default of a trait that an
/// impl takes.
pub(super) struct Source {
    name: String,
    /// Where the names in the value are looked up.
    file: FileId,
    /// Where problems are reported.
    at: (FileId, Span),
    /// What is said before a problem with a default: which impl it is a problem of.
    prefix: String,
    generics: Vec<String>,
    is_pub: bool,
    ty: SourceTy,
    value: Option<ConstExpr>,
    of_trait: Option<DefId>,
    /// The impl of a trait whose constants `Self::NAME` names.
    self_of: Option<usize>,
}

enum SourceTy {
    Written(TypeRef),
    Default(Box<DefaultConst>),
}

impl Source {
    fn problem(&self, message: String) -> (FileId, Diagnostic) {
        (self.at.0, Diagnostic::error(self.at.1, format!("{}{message}", self.prefix)))
    }

    /// What the compile-time interpreter said of the constant.
    fn failure(&self, failure: &ConstFailure) -> (FileId, Diagnostic) {
        let (file, mut diagnostic) = self.problem(failure.message.clone());
        match failure.at {
            Some((at, span)) if at == file => {
                diagnostic.notes.push((span, "the operation that fails".to_string()))
            }
            // a note cannot point into another file
            _ if !failure.within.is_empty() => {
                diagnostic
                    .message
                    .push_str(&format!("\n  the operation that fails is in `{}`", failure.within));
            }
            _ => {}
        }
        (file, diagnostic)
    }
}

/// `None` for what is not a constant with a value of its own: a trait's declaration of one.
fn source(input: &PackageInput, trait_consts: &TraitConsts, id: DefId) -> Option<Source> {
    let self_of = trait_consts.of.get(&id).copied();
    let of_trait = self_of.map(|at| trait_consts.impls[at].trait_id);
    if let Some(default) = trait_consts.defaults.get(&id) {
        return Some(Source {
            name: default.name.clone(),
            file: default.trait_id.file,
            at: (id.file, default.at),
            prefix: format!(
                "`{}::{}`, from the default in `{}`: ",
                default.shown, default.name, default.trait_name
            ),
            generics: Vec::new(),
            is_pub: default.is_pub,
            ty: SourceTy::Default(Box::new(default.clone())),
            value: Some(default.value.clone()),
            of_trait,
            self_of,
        });
    }
    let tree = input.files.iter().find(|(file, _)| *file == id.file)?.1;
    let def = tree.def(id.index)?;
    let DefKind::Const(decl) = &def.kind else { return None };
    if def.parent_trait.is_some() {
        return None;
    }
    Some(Source {
        name: def.name.clone(),
        file: id.file,
        at: (id.file, def.name_span),
        prefix: String::new(),
        generics: def.generics.clone(),
        is_pub: def.is_pub,
        ty: SourceTy::Written(decl.ty.clone()),
        value: decl.value.clone(),
        of_trait,
        self_of,
    })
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
    pub(super) assoc_consts: &'a AssocConsts,
    pub(super) aliases: &'a BTreeMap<DefId, AliasSig>,
    pub(super) adts: &'a BTreeMap<DefId, AdtDef>,
    pub(super) trait_consts: &'a TraitConsts,
    pub(super) consts: &'a mut BTreeMap<DefId, ConstSig>,
    pub(super) visiting: Vec<DefId>,
    pub(super) diags: Vec<(FileId, Diagnostic)>,
    /// The impl of a trait whose constants `Self::NAME` names in the value worked out.
    pub(super) self_of: Option<usize>,
    /// Set where the value worked out names a constant that only running code works out.
    pub(super) needs_mir: bool,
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
                    format!(
                        "{name}<{}>",
                        args.iter().map(|a| self.show(a)).collect::<Vec<_>>().join(", ")
                    )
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
        let source = source(self.input, self.trait_consts, id)?;
        let ty = self.consts.get(&id)?.ty.clone();
        // what is wrong with the type has been said, or will be once more is known
        if crate::layout::has_error(self.env, self.adts, &ty) {
            return None;
        }
        if let Err(why) = self.allowed(&ty, &mut Vec::new()) {
            self.diags.push(source.problem(why));
            return None;
        }
        let Some(expr) = source.value.clone() else {
            if let Some(sig) = self.consts.get_mut(&id) {
                sig.eval_in_mir = true;
            }
            return None;
        };
        self.visiting.push(id);
        let outer = std::mem::replace(&mut self.self_of, source.self_of);
        let outer_needs_mir = std::mem::replace(&mut self.needs_mir, false);
        let result = self.value(source.file, &expr, &ty);
        let needs_mir = std::mem::replace(&mut self.needs_mir, outer_needs_mir);
        self.self_of = outer;
        self.visiting.pop();
        match result {
            Ok(value) => {
                if let Some(sig) = self.consts.get_mut(&id) {
                    if matches!(ty, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str) {
                        if let ConstVal::Lit(lit) = &value {
                            sig.value = Some(lit.clone());
                        }
                    } else {
                        sig.aggregate = Some(value.clone());
                    }
                }
                Some(value)
            }
            Err(_) if needs_mir || expr_has_non_include_call(&expr) => {
                let failure = match self.input.known.get(&id) {
                    Some(KnownConst::Unusable(failure)) => failure.as_ref(),
                    _ => None,
                };
                self.diags.extend(failure.map(|failure| source.failure(failure)));
                if let Some(sig) = self.consts.get_mut(&id) {
                    sig.eval_in_mir = failure.is_none();
                }
                None
            }
            Err(why) => {
                if !why.is_empty() {
                    self.diags.push(source.problem(why));
                }
                None
            }
        }
    }

    /// The constant a path names, in the value being worked out.
    fn const_id(&self, file: FileId, path: &[String]) -> Result<DefId, String> {
        if let ([first, name], Some(at)) = (path, self.self_of)
            && first == "Self"
        {
            return self.trait_consts.named(self.env, &self.input.path, at, name);
        }
        self.resolver(file).const_id(path)
    }

    /// Whether a constant can be of type `ty`: made of numbers, `bool`, `char` and `str`,
    /// with nothing that cleans up after itself or points elsewhere.
    fn allowed(&self, ty: &Ty, seen: &mut Vec<Ty>) -> Result<(), String> {
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit | Ty::Error => {
                Ok(())
            }
            Ty::Array(elem, _) | Ty::Slice(elem, false) => self.allowed(elem, seen),
            Ty::Adt(id, args) => {
                if seen.contains(ty) {
                    return Ok(());
                }
                seen.push(ty.clone());
                let def = self.adt(*id).ok_or("an unknown type")?;
                let shown = self.show(ty);
                if def.drop_fn.is_some() {
                    return Err(format!(
                        "a constant cannot be a `{shown}`, which cleans up after itself; make it a `static`"
                    ));
                }
                let fields: Vec<Ty> = match &def.kind {
                    AdtKind::Struct(fields) => fields.iter().map(|f| f.ty.subst(args)).collect(),
                    AdtKind::Enum(variants) => variants
                        .iter()
                        .flat_map(|v| v.fields.iter().map(|f| f.ty.subst(args)))
                        .collect(),
                };
                fields.iter().try_for_each(|f| self.allowed(f, seen))
            }
            other => Err(format!(
                "a constant cannot hold a `{}`: only numbers, `bool`, `char`, `str`, and structs, enums, tuples, arrays and slices of them; make it a `static`",
                self.show(other)
            )),
        }
    }

    fn resolver(&self, file: FileId) -> Resolver<'_> {
        let resolver = Resolver {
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
        };
        elsewhere(resolver, self.input, file)
    }

    /// Another constant `path` names, of type `ty`.
    fn named(&mut self, file: FileId, path: &[String], ty: &Ty) -> Result<ConstVal, String> {
        let shown = path.join("::");
        let id = self.const_id(file, path)?;
        let sig_ty = match self.consts.get(&id) {
            Some(sig) => sig.ty.clone(),
            None => self
                .env
                .const_sig(id)
                .ok_or_else(|| format!("`{shown}` is not a constant"))?
                .ty
                .clone(),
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
        value.ok_or_else(|| self.broken(id, &shown))
    }

    /// The value of a constant of a number, `bool`, `char` or `str`.
    fn scalar(&mut self, id: DefId, shown: &str) -> Result<Lit, String> {
        if let Some(sig) = self.consts.get(&id) {
            // Ensure a deferred scalar constant is evaluated before reading.
            let deferred = source(self.input, self.trait_consts, id)
                .and_then(|s| s.value)
                .is_some_and(|v| consteval::needs_agg_phase(&v));
            if sig.value.is_none() && !sig.eval_in_mir && deferred {
                self.define(id);
            }
        }
        match self.consts.get(&id).or_else(|| self.env.const_sig(id)) {
            Some(sig) => sig.value.clone().ok_or_else(|| self.broken(id, shown)),
            None => Err(format!("`{shown}` is not a constant")),
        }
    }

    /// What to say of a constant that was asked for and has no value.
    fn broken(&mut self, id: DefId, shown: &str) -> String {
        match self.consts.get(&id).or_else(|| self.env.const_sig(id)) {
            // running code works it out, and so it does this one
            Some(sig) if sig.eval_in_mir || !sig.generics.is_empty() => self.needs_mir = true,
            // in error, and said so
            Some(_) => {}
            None => return format!("`{shown}` is not a usable constant"),
        }
        String::new()
    }

    /// Evaluate `size_of::<T>()` or `align_of::<T>()` for a `TypeRef`.
    fn layout_of(&self, file: FileId, ty_ref: &TypeRef, size: bool) -> Result<u64, String> {
        let mut local = Vec::new();
        let ty = {
            let mut resolver = self.resolver(file);
            resolver.own_consts = Some(self.consts);
            resolver.resolve_type(ty_ref, &TyCx::new(&[], None), &mut local)
        };
        if !local.is_empty() || crate::layout::has_error(self.env, self.adts, &ty) {
            return Err("cannot determine the type for `size_of`/`align_of` in a constant".into());
        }
        let mut layouts = crate::layout::Layouts::with_own_adts(self.env, self.adts);
        let l = layouts.of(&ty);
        Ok(if size { l.size } else { l.align })
    }

    /// Evaluate an expression whose type comes from the expression itself (used as the receiver
    /// of `.field` or `[index]`).
    fn eval_any(&mut self, file: FileId, expr: &ConstExpr) -> Result<(ConstVal, Ty), String> {
        match expr {
            ConstExpr::Path(path) => {
                let shown = path.join("::");
                let id = self.const_id(file, path)?;
                let sig_ty = match self.consts.get(&id) {
                    Some(sig) => sig.ty.clone(),
                    None => self
                        .env
                        .const_sig(id)
                        .ok_or_else(|| format!("`{shown}` is not a constant"))?
                        .ty
                        .clone(),
                };
                if self.visiting.contains(&id) {
                    return Err(format!("constant `{shown}` depends on itself"));
                }
                let val = if matches!(
                    sig_ty,
                    Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str
                ) {
                    ConstVal::Lit(self.scalar(id, &shown)?)
                } else {
                    let agg = if self.consts.contains_key(&id) {
                        match self.consts.get(&id).and_then(|c| c.aggregate.clone()) {
                            Some(v) => Some(v),
                            None => self.define(id),
                        }
                    } else {
                        self.env.const_sig(id).and_then(|c| c.aggregate.clone())
                    };
                    agg.ok_or_else(|| self.broken(id, &shown))?
                };
                Ok((val, sig_ty))
            }
            ConstExpr::Field(base, name) => {
                let (val, base_ty) = self.eval_any(file, base)?;
                let Ty::Adt(id, args) = &base_ty else {
                    return Err(format!(
                        "cannot access field `{name}` of `{}` in a constant",
                        self.show(&base_ty)
                    ));
                };
                let def = self.adt(*id).ok_or("an unknown type")?;
                let AdtKind::Struct(fields) = &def.kind else {
                    return Err(format!(
                        "cannot access field `{name}` of enum `{}` in a constant",
                        self.show(&base_ty)
                    ));
                };
                let ConstVal::Fields { variant: None, fields: vals } = val else {
                    return Err(format!("cannot access field `{name}` in a constant"));
                };
                let idx = fields
                    .iter()
                    .position(|f| f.name == *name)
                    .or_else(|| name.parse::<usize>().ok().filter(|&i| i < fields.len()))
                    .ok_or_else(|| format!("`{}` has no field `{name}`", self.show(&base_ty)))?;
                let field_ty = fields[idx].ty.subst(args);
                Ok((vals[idx].clone(), field_ty))
            }
            ConstExpr::Index(base, idx_expr) => {
                let (val, base_ty) = self.eval_any(file, base)?;
                let elem_ty = match &base_ty {
                    Ty::Array(e, _) | Ty::Slice(e, _) => (**e).clone(),
                    _ => {
                        return Err(format!(
                            "cannot index `{}` in a constant",
                            self.show(&base_ty)
                        ));
                    }
                };
                let ConstVal::Elems(elems) = val else {
                    return Err(format!("cannot index `{}` in a constant", self.show(&base_ty)));
                };
                let idx = match self.value(file, idx_expr, &Ty::USIZE)? {
                    ConstVal::Lit(Lit::Int(i)) if i >= 0 => i as usize,
                    _ => return Err("an index in a constant must be a non-negative integer".into()),
                };
                let item = elems.get(idx).cloned().ok_or_else(|| {
                    format!("index {idx} out of bounds for constant of length {}", elems.len())
                })?;
                Ok((item, elem_ty))
            }
            ConstExpr::If { cond, then_br, else_br } => match self.value(file, cond, &Ty::Bool)? {
                ConstVal::Lit(Lit::Bool(true)) => self.eval_any(file, then_br),
                ConstVal::Lit(Lit::Bool(false)) => self.eval_any(file, else_br),
                _ => Err("`if` condition in a constant must be a `bool`".into()),
            },
            _ => Err("cannot determine the type of this constant expression".into()),
        }
    }

    /// Evaluate a scalar constant expression in `AggCx` (supporting `Field`, `Index`, `SizeOf`,
    /// `AlignOf`, `If`, and deferred scalar constants).
    fn eval_scalar(
        &mut self,
        file: FileId,
        expr: &ConstExpr,
        expected_int: Option<IntTy>,
    ) -> Result<Lit, String> {
        match expr {
            ConstExpr::If { cond, then_br, else_br } => match self.value(file, cond, &Ty::Bool)? {
                ConstVal::Lit(Lit::Bool(true)) => self.eval_scalar(file, then_br, expected_int),
                ConstVal::Lit(Lit::Bool(false)) => self.eval_scalar(file, else_br, expected_int),
                _ => Err("`if` condition in a constant must be a `bool`".into()),
            },
            ConstExpr::Field(..) | ConstExpr::Index(..) => {
                let (val, _) = self.eval_any(file, expr)?;
                match val {
                    ConstVal::Lit(lit) => Ok(lit),
                    _ => Err("expected a scalar value in a constant".into()),
                }
            }
            ConstExpr::SizeOf(ty) => Ok(Lit::Int(self.layout_of(file, ty, true)? as i128)),
            ConstExpr::AlignOf(ty) => Ok(Lit::Int(self.layout_of(file, ty, false)? as i128)),
            ConstExpr::Neg(inner) => {
                let v = self.eval_scalar(file, inner, expected_int)?;
                consteval::eval_typed(
                    &ConstExpr::Neg(Box::new(ConstExpr::Lit(v))),
                    expected_int,
                    &mut |_| unreachable!(),
                )
            }
            ConstExpr::Not(inner) => {
                let v = self.eval_scalar(file, inner, expected_int)?;
                consteval::eval_typed(
                    &ConstExpr::Not(Box::new(ConstExpr::Lit(v))),
                    expected_int,
                    &mut |_| unreachable!(),
                )
            }
            ConstExpr::Binary(op, lhs, rhs) => {
                let a = self.eval_scalar(file, lhs, expected_int)?;
                let b = self.eval_scalar(file, rhs, expected_int)?;
                consteval::eval_typed(
                    &ConstExpr::Binary(
                        *op,
                        Box::new(ConstExpr::Lit(a)),
                        Box::new(ConstExpr::Lit(b)),
                    ),
                    expected_int,
                    &mut |_| unreachable!(),
                )
            }
            ConstExpr::Logic { and, lhs, rhs } => match self.eval_scalar(file, lhs, None)? {
                Lit::Bool(false) if *and => Ok(Lit::Bool(false)),
                Lit::Bool(true) if !*and => Ok(Lit::Bool(true)),
                Lit::Bool(_) => match self.eval_scalar(file, rhs, None)? {
                    Lit::Bool(b) => Ok(Lit::Bool(b)),
                    _ => Err("`&&` and `||` need `bool` operands".into()),
                },
                _ => Err("`&&` and `||` need `bool` operands".into()),
            },
            ConstExpr::Cast(inner, to) => {
                let cast_int = match to.as_ref() {
                    TypeRef::Path { segments, args, .. }
                        if segments.len() == 1 && args.is_empty() =>
                    {
                        match crate::ty::primitive_type(&segments[0]) {
                            Some(Ty::Int(int)) => Some(int),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let v = self.eval_scalar(file, inner, cast_int.or(expected_int))?;
                consteval::eval_typed(
                    &ConstExpr::Cast(Box::new(ConstExpr::Lit(v)), to.clone()),
                    expected_int,
                    &mut |_| unreachable!(),
                )
            }
            ConstExpr::Path(path) => {
                if let [ty, name] = path.as_slice()
                    && crate::ty::primitive_type(ty).is_some()
                    && let Some(c) = consteval::primitive_const(ty, name)
                {
                    return Ok(c.0);
                }
                let (val, _) = self.eval_any(file, expr)?;
                match val {
                    ConstVal::Lit(lit) => Ok(lit),
                    _ => Err(format!(
                        "`{}` is not a constant of a number, `bool`, `char` or `str`",
                        path.join("::")
                    )),
                }
            }
            other => consteval::eval_typed(other, expected_int, &mut |path| {
                let id = self.const_id(file, path)?;
                self.scalar(id, &path.join("::"))
            }),
        }
    }

    /// The value of `expr` as a value of type `ty`.
    fn value(&mut self, file: FileId, expr: &ConstExpr, ty: &Ty) -> Result<ConstVal, String> {
        let shown = self.show(ty);
        if let ConstExpr::If { cond, then_br, else_br } = expr {
            return match self.value(file, cond, &Ty::Bool)? {
                ConstVal::Lit(Lit::Bool(true)) => self.value(file, then_br, ty),
                ConstVal::Lit(Lit::Bool(false)) => self.value(file, else_br, ty),
                _ => Err("`if` condition in a constant must be a `bool`".into()),
            };
        }
        if matches!(expr, ConstExpr::Field(..) | ConstExpr::Index(..))
            && !matches!(ty, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str)
        {
            let (val, got_ty) = self.eval_any(file, expr)?;
            if &got_ty != ty {
                return Err(format!("expected `{shown}`, found `{}`", self.show(&got_ty)));
            }
            return Ok(val);
        }
        match ty {
            Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str => {
                let expected_int = match ty {
                    Ty::Int(int) => Some(*int),
                    _ => None,
                };
                let lit = self.eval_scalar(file, expr, expected_int)?;
                let lit = match (ty, lit) {
                    (Ty::Int(int), Lit::Int(v)) => {
                        let (min, max) = int.range();
                        if v < min || v > max {
                            return Err(format!("{v} is out of range for `{}`", int.name()));
                        }
                        Lit::Int(v)
                    }
                    (Ty::Float(_), Lit::Int(v)) => Lit::Float((v as f64).to_bits()),
                    (Ty::Float(_), lit @ Lit::Float(_))
                    | (Ty::Bool, lit @ Lit::Bool(_))
                    | (Ty::Char, lit @ Lit::Char(_))
                    | (Ty::Str, lit @ Lit::Str(_)) => lit,
                    (_, _) => return Err(format!("this is not a `{shown}`")),
                };
                Ok(ConstVal::Lit(lit))
            }
            Ty::Unit => Ok(ConstVal::Fields { variant: None, fields: Vec::new() }),
            Ty::Slice(elem, false) => match expr {
                ConstExpr::Array(items) => {
                    let elems: Result<Vec<ConstVal>, String> =
                        items.iter().map(|item| self.value(file, item, elem)).collect();
                    Ok(ConstVal::Elems(elems?))
                }
                ConstExpr::Repeat(item, len) => {
                    let len = match self.value(file, len, &Ty::USIZE)? {
                        ConstVal::Lit(Lit::Int(len)) => len as u64,
                        _ => return Err("the length of `[value; length]` must be a number".into()),
                    };
                    let one = self.value(file, item, elem)?;
                    Ok(ConstVal::Elems(vec![one; len as usize]))
                }
                ConstExpr::Path(path) => self.named(file, path, ty),
                _ => Err(format!("this is not a `{shown}`")),
            },
            Ty::Array(elem, n) => match expr {
                ConstExpr::Array(items) => {
                    if items.len() as u64 != *n {
                        return Err(format!("{} elements, where a `{shown}` has {n}", items.len()));
                    }
                    let elems: Result<Vec<ConstVal>, String> =
                        items.iter().map(|item| self.value(file, item, elem)).collect();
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
                    def.fields(variant.map(|v| v as u32))
                        .iter()
                        .map(|f| (f.name.clone(), f.ty.subst(args)))
                        .collect()
                };
                // the variant a path names, when the type is an enum: `Color::Red`, `Some`
                let variant_of = |this: &Self, path: &[String]| -> Option<usize> {
                    let AdtKind::Enum(variants) = &def.kind else { return None };
                    let (last, head) = path.split_last()?;
                    let index = variants.iter().position(|v| &v.name == last)?;
                    let named_here =
                        head.is_empty() && matches!(last.as_str(), "Some" | "None" | "Ok" | "Err");
                    let same =
                        !head.is_empty() && this.resolver(file).resolve_adt_path(head) == Some(*id);
                    (named_here || same).then_some(index)
                };
                let is_this_struct = |this: &Self, path: &[String]| {
                    matches!(def.kind, AdtKind::Struct(_))
                        && this.resolver(file).resolve_adt_path(path) == Some(*id)
                };
                match expr {
                    ConstExpr::Struct { path, fields, base } => {
                        let variant = if is_this_struct(self, path) {
                            None
                        } else {
                            Some(
                                variant_of(self, path)
                                    .ok_or_else(|| format!("this is not a `{shown}`"))?,
                            )
                        };
                        let base_fields = match base {
                            Some(base_expr) => {
                                if variant.is_some() {
                                    return Err("`..base` is only supported on structs".into());
                                }
                                match self.value(file, base_expr, ty)? {
                                    ConstVal::Fields { variant: None, fields } => Some(fields),
                                    _ => return Err(format!("`..base` is not a `{shown}`")),
                                }
                            }
                            None => None,
                        };
                        let wanted = field_tys(variant);
                        let mut out = Vec::with_capacity(wanted.len());
                        for (idx, (name, field_ty)) in wanted.iter().enumerate() {
                            if let Some(given) = fields.iter().find(|(n, _)| n == name) {
                                out.push(self.value(file, &given.1, field_ty)?);
                            } else if let Some(base_vals) = &base_fields {
                                out.push(base_vals[idx].clone());
                            } else {
                                return Err(format!("field `{name}` is missing"));
                            }
                        }
                        if let Some((extra, _)) =
                            fields.iter().find(|(n, _)| !wanted.iter().any(|(w, _)| w == n))
                        {
                            return Err(format!("`{shown}` has no field `{extra}`"));
                        }
                        Ok(ConstVal::Fields { variant: variant.map(|v| v as u32), fields: out })
                    }
                    ConstExpr::Call { path, args: given } => {
                        let variant = if is_this_struct(self, path) {
                            None
                        } else {
                            Some(
                                variant_of(self, path)
                                    .ok_or_else(|| format!("this is not a `{shown}`"))?,
                            )
                        };
                        let wanted = field_tys(variant);
                        if wanted.len() != given.len() {
                            return Err(format!(
                                "{} values, where {} are wanted",
                                given.len(),
                                wanted.len()
                            ));
                        }
                        let fields: Result<Vec<ConstVal>, String> = wanted
                            .iter()
                            .zip(given)
                            .map(|((_, field_ty), e)| self.value(file, e, field_ty))
                            .collect();
                        Ok(ConstVal::Fields { variant: variant.map(|v| v as u32), fields: fields? })
                    }
                    ConstExpr::Tuple(items) => {
                        let wanted = field_tys(None);
                        if !matches!(def.kind, AdtKind::Struct(_))
                            || wanted.len() != items.len()
                            || self.resolver(file).tuple_type(items.len()) != Some(*id)
                        {
                            return Err(format!("this is not a `{shown}`"));
                        }
                        let fields: Result<Vec<ConstVal>, String> = wanted
                            .iter()
                            .zip(items)
                            .map(|((_, field_ty), e)| self.value(file, e, field_ty))
                            .collect();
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
    pub(super) assoc_consts: &'a AssocConsts,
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
        let Some(tree) = self.input.files.iter().find(|(file, _)| *file == id.file).map(|f| f.1)
        else {
            return;
        };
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
        self.done.insert(
            id,
            AliasSig {
                id,
                name: def.name.clone(),
                generics: def.generics.clone(),
                ty,
                is_pub: def.is_pub,
            },
        );
    }
}

/// The paths of the constants that the array lengths in `ty` name, at any depth.
fn array_lengths(ty: &TypeRef, out: &mut Vec<Vec<String>>) {
    match ty {
        TypeRef::Path { args, .. } => args.iter().for_each(|a| array_lengths(a, out)),
        TypeRef::Array(elem, len, _) => {
            if let Some(len) = len {
                const_paths(len, out);
            }
            array_lengths(elem, out);
        }
        TypeRef::Ref(t, _) | TypeRef::Ptr(t) | TypeRef::SliceMut(t) | TypeRef::Slice(t) => {
            array_lengths(t, out)
        }
        TypeRef::FnPtr(params, ret) | TypeRef::Closure(_, params, ret) => {
            params.iter().for_each(|p| array_lengths(p, out));
            array_lengths(ret, out);
        }
        TypeRef::Tuple(items, _) => items.iter().for_each(|t| array_lengths(t, out)),
        TypeRef::Dyn(bound) => bound
            .args
            .iter()
            .chain(bound.assoc.iter().map(|(_, t)| t))
            .for_each(|t| array_lengths(t, out)),
        TypeRef::Impl(bounds, _) => bounds
            .iter()
            .flat_map(|b| b.args.iter().chain(b.assoc.iter().map(|(_, t)| t)))
            .for_each(|t| array_lengths(t, out)),
        TypeRef::Unit | TypeRef::Never | TypeRef::Infer(_) | TypeRef::Error => {}
    }
}

/// The paths a constant expression names.
fn const_paths(expr: &ConstExpr, out: &mut Vec<Vec<String>>) {
    match expr {
        ConstExpr::Lit(_) | ConstExpr::SizeOf(_) | ConstExpr::AlignOf(_) => {}
        ConstExpr::Path(path) => out.push(path.clone()),
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) | ConstExpr::Field(e, _) => {
            const_paths(e, out)
        }
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b)
        | ConstExpr::Index(a, b) => {
            const_paths(a, out);
            const_paths(b, out);
        }
        ConstExpr::If { cond, then_br, else_br } => {
            const_paths(cond, out);
            const_paths(then_br, out);
            const_paths(else_br, out);
        }
        ConstExpr::Struct { fields, base, .. } => {
            fields.iter().for_each(|(_, e)| const_paths(e, out));
            if let Some(b) = base {
                const_paths(b, out);
            }
        }
        ConstExpr::Call { args: items, .. } | ConstExpr::Tuple(items) | ConstExpr::Array(items) => {
            items.iter().for_each(|e| const_paths(e, out))
        }
    }
}

/// Whether `expr` contains a function call other than `include_str`/`include_bytes`
/// (which may be a `const fn` call evaluated in MIR).
fn expr_has_non_include_call(expr: &ConstExpr) -> bool {
    match expr {
        ConstExpr::Lit(_) | ConstExpr::Path(_) | ConstExpr::SizeOf(_) | ConstExpr::AlignOf(_) => {
            false
        }
        ConstExpr::Call { path, args } => {
            let is_include = matches!(path.as_slice(), [name] if name == "include_str" || name == "include_bytes");
            !is_include || args.iter().any(expr_has_non_include_call)
        }
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) | ConstExpr::Field(e, _) => {
            expr_has_non_include_call(e)
        }
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b)
        | ConstExpr::Index(a, b) => expr_has_non_include_call(a) || expr_has_non_include_call(b),
        ConstExpr::If { cond, then_br, else_br } => {
            expr_has_non_include_call(cond)
                || expr_has_non_include_call(then_br)
                || expr_has_non_include_call(else_br)
        }
        ConstExpr::Struct { fields, base, .. } => {
            fields.iter().any(|(_, e)| expr_has_non_include_call(e))
                || base.as_deref().is_some_and(expr_has_non_include_call)
        }
        ConstExpr::Tuple(items) | ConstExpr::Array(items) => {
            items.iter().any(expr_has_non_include_call)
        }
    }
}

/// The paths of the named types in `ty`, at any depth.
fn type_paths(ty: &TypeRef, out: &mut Vec<Vec<String>>) {
    match ty {
        TypeRef::Path { segments, args, .. } => {
            out.push(segments.clone());
            args.iter().for_each(|a| type_paths(a, out));
        }
        TypeRef::Ref(t, _)
        | TypeRef::Ptr(t)
        | TypeRef::Array(t, _, _)
        | TypeRef::SliceMut(t)
        | TypeRef::Slice(t) => type_paths(t, out),
        TypeRef::FnPtr(params, ret) | TypeRef::Closure(_, params, ret) => {
            params.iter().for_each(|p| type_paths(p, out));
            type_paths(ret, out);
        }
        TypeRef::Tuple(items, _) => items.iter().for_each(|t| type_paths(t, out)),
        TypeRef::Dyn(bound) => bound
            .args
            .iter()
            .chain(bound.assoc.iter().map(|(_, t)| t))
            .for_each(|t| type_paths(t, out)),
        TypeRef::Impl(bounds, _) => bounds
            .iter()
            .flat_map(|b| b.args.iter().chain(b.assoc.iter().map(|(_, t)| t)))
            .for_each(|t| type_paths(t, out)),
        TypeRef::Unit | TypeRef::Never | TypeRef::Infer(_) | TypeRef::Error => {}
    }
}

/// `resolver`, looking names up as the package of `file` does when that is another one: a
/// default of a trait is written there.
fn elsewhere<'a>(resolver: Resolver<'a>, input: &PackageInput, file: FileId) -> Resolver<'a> {
    if input.files.iter().any(|(f, _)| *f == file) {
        return resolver;
    }
    let env = resolver.env;
    let Some(scope) = env.scope_of(file) else { return resolver };
    Resolver {
        env,
        pkg: &scope.path,
        types: &scope.types,
        values: &scope.values,
        imports: scope.imports.get(&file),
        own_arity: None,
        own_consts: None,
        own_traits: None,
        own_unsized: None,
        own_assoc_consts: None,
        own_aliases: None,
        ..resolver
    }
}
