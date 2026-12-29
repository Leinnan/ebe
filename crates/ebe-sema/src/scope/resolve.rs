use super::build::is_maybe_sized;
use super::*;

/// Result of resolving the head of a path.
#[derive(Debug, Clone, PartialEq)]
pub enum Res {
    Package(String),
    Adt(DefId),
    /// A function or constant.
    Value(DefId),
    Variant(DefId, u32),
}

thread_local! {
    /// What [Resolver::const_value] was asked for and could not give, while a package is
    /// built on this thread.
    static WANTED: std::cell::RefCell<BTreeSet<DefId>> = const { std::cell::RefCell::new(BTreeSet::new()) };
}

fn want(id: DefId) {
    WANTED.with_borrow_mut(|wanted| wanted.insert(id));
}

/// The constants asked for on this thread since the last call.
pub(super) fn take_wanted() -> BTreeSet<DefId> {
    WANTED.with_borrow_mut(std::mem::take)
}

/// Name lookup for one file. Used both while building a package scope (where the package's
/// own tables are still local) and by the type checker.
#[derive(Clone, Copy)]
pub struct Resolver<'a> {
    pub env: &'a Env,
    pub pkg: &'a str,
    /// Present when resolving within a finished scope.
    pub(super) file: Option<FileId>,
    pub types: &'a BTreeMap<String, DefId>,
    pub values: &'a BTreeMap<String, DefId>,
    pub imports: Option<&'a BTreeMap<String, Import>>,
    /// Generic arity of ADTs of the package under construction.
    pub own_arity: Option<&'a HashMap<DefId, usize>>,
    /// Constants of the package being built; a finished package's are in its scope.
    pub own_consts: Option<&'a BTreeMap<DefId, ConstSig>>,
    /// Traits of the package under construction, with how many type parameters each takes.
    pub own_traits: Option<&'a BTreeMap<DefId, usize>>,
    /// The same traits once they are resolved: later than their names.
    pub own_trait_defs: Option<&'a BTreeMap<DefId, TraitDef>>,
    /// The `?Sized` type parameters of the structs and enums of the package under
    /// construction.
    pub own_unsized: Option<&'a HashMap<DefId, Vec<u32>>>,
    /// The constants of the impls of the package under construction, by type and name;
    /// a finished package has them among its types' methods.
    pub own_assoc_consts: Option<&'a AssocConsts>,
    /// The type aliases of the package under construction, once they are resolved.
    pub own_aliases: Option<&'a BTreeMap<DefId, AliasSig>>,
}

pub struct TyCx<'a> {
    pub generics: &'a [String],
    pub self_ty: Option<&'a Ty>,
    /// The bounds in scope with what they imply: they say what `T::Item` is.
    pub bounds: &'a [Bound],
    /// The associated types of the trait or impl around, which can be named as they are
    /// and as `Self::Name`.
    pub assoc: &'a [(String, Ty)],
    /// `_` may stand for a type to be worked out: in a body, not in a signature.
    pub holes: bool,
    /// Where `impl Trait` may be written, what was found of it: the result of a function.
    pub opaques: Option<&'a OpaqueSlots>,
}

/// The `impl Trait` types found while the result of a function is resolved.
pub struct OpaqueSlots {
    /// The function, and its type parameters as they are in its own signature.
    pub def: DefId,
    pub args: Vec<Ty>,
    pub found: std::cell::RefCell<Vec<(Vec<TraitBoundRef>, Span)>>,
}

/// What `_` resolves to where a body allows it: the checker puts a fresh inference variable
/// in its place.
pub const HOLE: Ty = Ty::Infer(u32::MAX);

impl<'a> TyCx<'a> {
    pub fn new(generics: &'a [String], self_ty: Option<&'a Ty>) -> TyCx<'a> {
        TyCx { generics, self_ty, bounds: &[], assoc: &[], holes: false, opaques: None }
    }
}

impl<'a> Resolver<'a> {
    pub fn for_file(env: &'a Env, scope: &'a PackageScope, file: FileId) -> Resolver<'a> {
        Resolver {
            env,
            pkg: &scope.path,
            file: Some(file),
            types: &scope.types,
            values: &scope.values,
            imports: scope.imports.get(&file),
            own_arity: None,
            own_consts: None,
            own_traits: None,
            own_trait_defs: None,
            own_unsized: None,
            own_assoc_consts: None,
            own_aliases: None,
        }
    }

    fn import(&self, name: &str) -> Option<&'a Import> {
        match self.file {
            Some(file) => self.env.import(file, name),
            None => self.imports.and_then(|i| i.get(name)),
        }
    }

    fn local_named(&self, name: &str, ty: bool) -> Option<DefId> {
        if self.file.is_some() {
            return self.env.named(self.pkg, name, ty);
        }
        (if ty { self.types } else { self.values }).get(name).copied()
    }

    pub fn package(&self, name: &str) -> Option<String> {
        if let Some(p) = self.import(name).and_then(|i| i.package.clone()) {
            return Some(p);
        }
        (name == CORE && self.env.has_package(CORE)).then(|| CORE.to_string())
    }

    pub fn type_named(&self, name: &str) -> Option<DefId> {
        if let Some(id) = self.local_named(name, true) {
            return Some(id);
        }
        if let Some(id) = self.import(name).and_then(|i| i.ty) {
            return Some(id);
        }
        if (PRELUDE_TYPES.contains(&name) || PRELUDE_TRAITS.contains(&name)) && self.pkg != CORE {
            return self.env.core_type(name);
        }
        None
    }

    pub fn value_named(&self, name: &str) -> Option<Res> {
        if let Some(id) = self.local_named(name, false) {
            return Some(Res::Value(id));
        }
        if let Some(id) = self.import(name).and_then(|i| i.value) {
            return Some(Res::Value(id));
        }
        // prelude variants
        let (ty, variant) = match name {
            "Some" => ("Option", 0),
            "None" => ("Option", 1),
            "Ok" => ("Result", 0),
            "Err" => ("Result", 1),
            _ => return None,
        };
        let id = if self.pkg == CORE { self.local_named(ty, true) } else { self.env.core_type(ty) };
        id.map(|id| Res::Variant(id, variant))
    }

    /// Look up `name` inside another package, honouring visibility.
    pub fn in_package(
        &self,
        pkg: &str,
        name: &str,
        want_type: bool,
    ) -> Result<Option<DefId>, String> {
        if pkg == self.pkg {
            return Ok(self.local_named(name, want_type));
        }
        if !self.env.has_scope(pkg) {
            if self.env.in_cycle(pkg) {
                return Err(crate::ty::CUT_BY_CYCLE.to_string());
            }
            return Err(format!("package `{}` is not imported", pkg.replace('/', "::")));
        }
        let Some(id) = self.env.named(pkg, name, want_type) else { return Ok(None) };
        let is_pub = self.env.adt(id).is_some_and(|a| a.is_pub)
            || self.env.fn_sig(id).is_some_and(|f| f.is_pub)
            || self.env.const_sig(id).is_some_and(|c| c.is_pub)
            || self.env.trait_def(id).is_some_and(|t| t.is_pub)
            || self.env.alias(id).is_some_and(|a| a.is_pub)
            || self.env.api(id).is_some_and(|a| a.is_pub);
        if !is_pub {
            return Err(format!("`{name}` is private to package `{}`", pkg.replace('/', "::")));
        }
        Ok(Some(id))
    }

    /// Resolve the leading package segments of a path. Returns the package and the number of
    /// segments consumed (0 when the path does not start with a package).
    pub fn package_prefix(&self, segments: &[String]) -> (Option<String>, usize) {
        let Some(first) = segments.first() else { return (None, 0) };
        let Some(mut pkg) = self.package(first) else { return (None, 0) };
        let mut used = 1;
        while used < segments.len() {
            // the project's root package, through its name (`use imgui;` inside imgui): its
            // packages are `sys`, not `/sys`; core and the examples are none of them
            let next = if pkg.is_empty() {
                segments[used].clone()
            } else {
                format!("{pkg}/{}", segments[used])
            };
            if pkg.is_empty() && (is_core_package(&next) || next == EXAMPLES) {
                break;
            }
            if self.env.has_scope(&next) {
                pkg = next;
                used += 1;
            } else {
                break;
            }
        }
        (Some(pkg), used)
    }

    fn arity(&self, id: DefId) -> usize {
        if let Some(n) = self.own_arity.and_then(|m| m.get(&id)) {
            return *n;
        }
        self.env.adt(id).map_or(0, |a| a.generics.len())
    }

    /// The type alias `id` names, if it is one.
    pub fn alias(&self, id: DefId) -> Option<&'a AliasSig> {
        if let Some(alias) = self.own_aliases.and_then(|own| own.get(&id)) {
            return Some(alias);
        }
        // a struct or enum of the package being built
        if self.own_arity.is_some_and(|own| own.contains_key(&id)) {
            return None;
        }
        self.env.alias(id)
    }

    /// The struct or enum an alias stands for, with the type arguments it gives it, which
    /// may be the alias's own parameters as `Ty::Param`s. `None` when `id` is no alias or
    /// stands for another kind of type.
    pub fn alias_target(&self, id: DefId) -> Option<(DefId, Vec<Ty>)> {
        match self.alias(id).map(|a| &a.ty) {
            Some(Ty::Adt(adt, args)) => Some((*adt, args.clone())),
            _ => None,
        }
    }

    /// The struct or enum a type path names, directly or through an alias.
    pub fn resolve_adt_path(&self, segments: &[String]) -> Option<DefId> {
        let id = self.resolve_type_path(segments).ok()?;
        Some(self.alias_target(id).map_or(id, |(adt, _)| adt))
    }

    /// How many type parameters a trait takes, or `None` when `id` is not a trait.
    pub fn trait_arity(&self, id: DefId) -> Option<usize> {
        if let Some(n) = self.own_traits.and_then(|m| m.get(&id)) {
            return Some(*n);
        }
        self.env.trait_def(id).map(|t| t.generics.len() - 1)
    }

    /// The trait a bound or the head of an impl names.
    pub fn resolve_trait_ref(
        &self,
        bound: &TraitBoundRef,
        cx: &TyCx,
        diags: &mut Vec<Diagnostic>,
    ) -> Option<TraitRef> {
        if bound.path.is_empty() {
            diags.push(Diagnostic::error(bound.span, "expected the name of a trait"));
            return None;
        }
        let shown = bound.path.join("::");
        let id = match self.resolve_type_path(&bound.path) {
            Ok(id) => id,
            Err(msg) => {
                // the lookup speaks of types; a trait was asked for
                let msg = msg.replacen("cannot find type", "cannot find trait", 1);
                diags.push(Diagnostic::error(bound.span, msg));
                return None;
            }
        };
        let Some(arity) = self.trait_arity(id) else {
            diags.push(Diagnostic::error(bound.span, format!("`{shown}` is a type, not a trait")));
            return None;
        };
        if bound.args.len() != arity {
            diags.push(Diagnostic::error(
                bound.span,
                format!(
                    "trait `{shown}` takes {arity} type argument{} but {} {} supplied",
                    if arity == 1 { "" } else { "s" },
                    bound.args.len(),
                    if bound.args.len() == 1 { "was" } else { "were" },
                ),
            ));
            return None;
        }
        let args = bound.args.iter().map(|a| self.resolve_type(a, cx, diags)).collect();
        Some(TraitRef { trait_id: id, args })
    }

    /// `dyn Trait<Item = X>`: the trait as a type. Every associated type of the trait has
    /// to be said, since nothing else says what it is.
    pub(super) fn resolve_dyn(
        &self,
        bound: &TraitBoundRef,
        cx: &TyCx,
        diags: &mut Vec<Diagnostic>,
    ) -> Ty {
        if bound.maybe {
            diags.push(Diagnostic::error(bound.span, "expected the name of a trait"));
            return Ty::Error;
        }
        let Some(trait_ref) = self.resolve_trait_ref(bound, cx, diags) else { return Ty::Error };
        let names: Vec<String> =
            self.trait_info(trait_ref.trait_id).map(|t| t.assoc_types.clone()).unwrap_or_default();
        let shown = bound.path.join("::");
        let mut assoc = vec![None; names.len()];
        for (name, value) in &bound.assoc {
            match names.iter().position(|n| n == name) {
                Some(i) => assoc[i] = Some(self.resolve_type(value, cx, diags)),
                None => {
                    let hint = crate::ty::did_you_mean(name, names.iter().map(String::as_str));
                    diags.push(Diagnostic::error(
                        bound.span,
                        format!("trait `{shown}` has no associated type `{name}`{hint}"),
                    ));
                }
            }
        }
        if let Some(missing) = assoc.iter().position(Option::is_none) {
            let name = &names[missing];
            diags.push(Diagnostic::error(
                bound.span,
                format!("`dyn {shown}` has to say what `{name}` is: `dyn {shown}<{name} = ..>`"),
            ));
            return Ty::Error;
        }
        Ty::Dyn(Box::new(DynTy { trait_ref, assoc: assoc.into_iter().flatten().collect() }))
    }

    /// The associated type `subject::name`, which a bound on `subject` gives it.
    fn projection(
        &self,
        subject: &Ty,
        name: &str,
        cx: &TyCx,
        span: Span,
        diags: &mut Vec<Diagnostic>,
    ) -> Ty {
        let mut found: Vec<Ty> = Vec::new();
        for bound in cx.bounds.iter().filter(|b| b.ty == *subject) {
            let Some(tr) = self.trait_info(bound.trait_ref.trait_id) else { continue };
            let Some(index) = tr.assoc_types.iter().position(|a| a == name) else { continue };
            // a bound that says what the type is settles it; otherwise it is whatever the
            // impl for the type says, once the type is known
            let ty = match bound.assoc_eq.iter().find(|(i, _)| *i == index as u32) {
                Some((_, ty)) => ty.clone(),
                None => Ty::Proj(Box::new(Proj {
                    self_ty: subject.clone(),
                    trait_ref: bound.trait_ref.clone(),
                    assoc: index as u32,
                })),
            };
            if !found.contains(&ty) {
                found.push(ty);
            }
        }
        let shown = self.env.display(subject, cx.generics);
        match found.len() {
            1 => found.remove(0),
            0 => {
                diags.push(Diagnostic::error(
                    span,
                    format!(
                        "`{shown}` has no associated type `{name}`: no bound on `{shown}` names a \
                         trait that declares one"
                    ),
                ));
                Ty::Error
            }
            _ => {
                diags.push(Diagnostic::error(
                    span,
                    format!(
                        "`{shown}::{name}` could be the associated type of more than one of the \
                         traits `{shown}` is bound by"
                    ),
                ));
                Ty::Error
            }
        }
    }

    /// A trait, also one of the package under construction once it is resolved.
    pub fn trait_info(&self, id: DefId) -> Option<&'a TraitDef> {
        self.own_trait_defs.and_then(|m| m.get(&id)).or_else(|| self.env.trait_def(id))
    }

    /// Bounds with the supertraits they bring with them.
    pub fn elaborate(&self, bounds: &[Bound]) -> Vec<Bound> {
        crate::traits::elaborate_with(|id| self.trait_info(id), bounds)
    }

    /// One bound of `ty`: the trait, and what it says the trait's associated types are.
    pub(super) fn resolve_bound(
        &self,
        ty: &Ty,
        bound: &TraitBoundRef,
        cx: &TyCx,
        diags: &mut Vec<Diagnostic>,
    ) -> Option<Bound> {
        if bound.maybe {
            if !is_maybe_sized(bound) || !matches!(ty, Ty::Param(_)) {
                diags.push(Diagnostic::error(
                    bound.span,
                    "`?` is only written in `T: ?Sized`, which lets a type parameter stand for a \
                     `dyn` type",
                ));
            }
            return None;
        }
        let trait_ref = self.resolve_trait_ref(bound, cx, diags)?;
        let mut assoc_eq: Vec<(u32, Ty)> = Vec::new();
        for (name, value) in &bound.assoc {
            let names = self.trait_info(trait_ref.trait_id).map(|t| t.assoc_types.as_slice());
            let Some(index) = names.and_then(|n| n.iter().position(|a| a == name)) else {
                let hint =
                    crate::ty::did_you_mean(name, names.unwrap_or(&[]).iter().map(String::as_str));
                diags.push(Diagnostic::error(
                    bound.span,
                    format!(
                        "trait `{}` has no associated type `{name}`{hint}",
                        bound.path.join("::")
                    ),
                ));
                continue;
            };
            let value = self.resolve_type(value, cx, diags);
            if assoc_eq.iter().any(|(i, _)| *i == index as u32) {
                diags.push(Diagnostic::error(
                    bound.span,
                    format!("`{name}` is given more than once"),
                ));
            } else {
                assoc_eq.push((index as u32, value));
            }
        }
        assoc_eq.sort();
        Some(Bound { ty: ty.clone(), trait_ref, assoc_eq })
    }

    /// What a generic parameter list and a `where` clause ask for, in the order they are
    /// written: a bound can speak of what the ones before it bring, as in
    /// `where I: Iterator, I::Item: Shape`. `outer` are the bounds already in scope.
    pub fn resolve_bounds(
        &self,
        preds: &[WherePred],
        cx: &TyCx,
        outer: &[Bound],
        diags: &mut Vec<Diagnostic>,
    ) -> Vec<Bound> {
        let mut out: Vec<Bound> = Vec::new();
        let mut known: Vec<Bound> = self.elaborate(outer);
        for pred in preds {
            let cx = TyCx { bounds: &known, ..*cx };
            let ty = self.resolve_type(&pred.subject, &cx, diags);
            if !matches!(ty, Ty::Param(_) | Ty::Proj(_) | Ty::Error) {
                diags.push(Diagnostic::error(
                    pred.span,
                    "a bound is written on a type parameter, as in `T: Shape`, or on an \
                     associated type of one, as in `T::Item: Shape`",
                ));
                continue;
            }
            let mut added = false;
            for bound in &pred.bounds {
                if let Some(bound) = self.resolve_bound(&ty, bound, &cx, diags)
                    && ty != Ty::Error
                    && !out.contains(&bound)
                {
                    out.push(bound);
                    added = true;
                }
            }
            if added {
                let all: Vec<Bound> = outer.iter().chain(&out).cloned().collect();
                known = self.elaborate(&all);
            }
        }
        out
    }

    /// The constant a path names.
    pub fn const_id(&self, path: &[String]) -> Result<DefId, String> {
        let shown = path.join("::");
        let (pkg, used) = self.package_prefix(path);
        let id = match (pkg, &path[used..]) {
            (None, [name]) => match self.value_named(name) {
                Some(Res::Value(id)) => Some(id),
                _ => None,
            },
            (Some(pkg), [name]) => self.in_package(&pkg, name, false)?,
            (_, [_, name]) => self.assoc_const(&path[..path.len() - 1], name)?,
            _ => None,
        };
        id.ok_or_else(|| format!("cannot find constant `{shown}`"))
    }

    /// The constant `name` of the type `ty_path` names, `Vec3::ZERO`: of its own impl, or
    /// of an impl of a trait for it.
    pub fn assoc_const(&self, ty_path: &[String], name: &str) -> Result<Option<DefId>, String> {
        let head = match self.resolve_type_path(ty_path) {
            Ok(adt) => {
                let adt = self.alias_target(adt).map_or(adt, |(adt, _)| adt);
                if let Some(id) = self.assoc_const_of(adt, name) {
                    return Ok(Some(id));
                }
                HeadKey::Adt(adt)
            }
            Err(_) => match ty_path {
                [prim] if primitive_type(prim).is_some() => HeadKey::Prim(prim.clone()),
                _ => return Ok(None),
            },
        };
        self.trait_const_of(&head, &ty_path.join("::"), name)
    }

    /// The constant `name` that a trait gives the type with head `head`, which is named
    /// without type arguments here.
    pub fn trait_const_of(
        &self,
        head: &HeadKey,
        shown: &str,
        name: &str,
    ) -> Result<Option<DefId>, String> {
        let mut found: Vec<(DefId, DefId)> = self
            .own_assoc_consts
            .and_then(|m| m.traits.get(head))
            .and_then(|m| m.get(name))
            .cloned()
            .unwrap_or_default();
        // those of other packages, of the traits this file has in scope
        let imported = self.imports.into_iter().flat_map(|i| i.values()).filter_map(|i| i.ty);
        let prelude = PRELUDE_TRAITS.iter().filter_map(|t| self.core_type(t));
        let own: Vec<DefId> = self.types.values().copied().collect();
        for tr in imported.chain(prelude).chain(own) {
            let Some(declared) =
                self.env.trait_def(tr).and_then(|t| t.consts.iter().find(|c| c.name == name))
            else {
                continue;
            };
            for imp in self.env.impls_for(tr, head, self.pkg) {
                if !imp.generics.is_empty()
                    || matches!(&imp.self_ty, Ty::Adt(_, args) if !args.is_empty())
                {
                    continue;
                }
                // a default that takes running code to work out has only the trait's entry,
                // which says that its value is not known here
                let id = imp
                    .consts
                    .get(name)
                    .copied()
                    .or_else(|| declared.has_default.then_some(declared.id));
                if let Some(id) = id
                    && !found.contains(&(tr, id))
                {
                    found.push((tr, id));
                }
            }
        }
        match found.as_slice() {
            [] => Ok(None),
            [(_, id)] => Ok(Some(*id)),
            [(a, _), (b, _), ..] => {
                let trait_name = |id: &DefId| self.trait_name(*id);
                Err(format!(
                    "`{name}` is a constant of both `{}` and `{}` here; say which one, as in \
                     `{}::{name}::<{shown}>`",
                    trait_name(a),
                    trait_name(b),
                    trait_name(a),
                ))
            }
        }
    }

    fn trait_name(&self, id: DefId) -> String {
        if let Some(tr) = self.trait_info(id) {
            return tr.name.clone();
        }
        self.types
            .iter()
            .find(|(_, t)| **t == id)
            .map_or_else(|| "?".to_string(), |(name, _)| name.clone())
    }

    /// The constant `name` of the impl of the struct or enum `adt`.
    pub fn assoc_const_of(&self, adt: DefId, name: &str) -> Option<DefId> {
        if let Some(id) =
            self.own_assoc_consts.and_then(|m| m.inherent.get(&adt)).and_then(|m| m.get(name))
        {
            return Some(*id);
        }
        self.env.method(adt, name).filter(|id| self.env.const_sig(*id).is_some())
    }

    /// The value of a constant that has been evaluated already.
    pub fn const_value(&self, path: &[String]) -> Result<Lit, String> {
        let id = self.const_id(path)?;
        self.value_of(id, &path.join("::"))
    }

    fn value_of(&self, id: DefId, shown: &str) -> Result<Lit, String> {
        let unknown = || {
            format!(
                "the value of `{shown}` is not known here: it takes a call, `size_of` or a type \
                 parameter to work it out"
            )
        };
        let sig =
            self.own_consts.and_then(|consts| consts.get(&id)).or_else(|| self.env.const_sig(id));
        // the trait's own entry for one is made after the values are
        let sig = sig.ok_or_else(|| match shown.contains("::") {
            true => unknown(),
            false => format!("`{shown}` is not a constant"),
        })?;
        match &sig.value {
            Some(value) => Ok(value.clone()),
            None => {
                want(id);
                match sig.eval_in_mir || !sig.generics.is_empty() {
                    true => Err(unknown()),
                    // the constant is in error, and said so
                    // (the message is one that is never shown)
                    false => Err(crate::ty::CUT_BY_CYCLE.to_string()),
                }
            }
        }
    }

    /// The value of a constant expression that only refers to finished constants.
    pub fn eval_const(&self, expr: &ConstExpr) -> Result<Lit, String> {
        consteval::eval(expr, &mut |path| self.const_value(path))
    }

    /// The length an array type or `[value; N]` expression gives.
    pub fn array_len(&self, expr: &ConstExpr) -> Result<u64, String> {
        self.array_len_in(expr, None)
    }

    /// The length an array type gives, inside an impl of `self_ty`, whose constants it may
    /// name as `Self::NAME`.
    pub fn array_len_in(&self, expr: &ConstExpr, self_ty: Option<&Ty>) -> Result<u64, String> {
        let value = consteval::eval(expr, &mut |path| match (path, self_ty) {
            ([first, name], Some(Ty::Adt(adt, _))) if first == "Self" => {
                let id = match self.assoc_const_of(*adt, name) {
                    Some(id) => id,
                    None => self
                        .trait_const_of(&HeadKey::Adt(*adt), "Self", name)?
                        .ok_or_else(|| format!("cannot find constant `Self::{name}`"))?,
                };
                self.value_of(id, &format!("Self::{name}"))
            }
            _ => self.const_value(path),
        })?;
        match value {
            Lit::Int(n) => {
                u64::try_from(n).map_err(|_| "an array length cannot be negative".to_string())
            }
            _ => Err("an array length must be an integer".to_string()),
        }
    }

    /// Resolve a type path to an ADT id.
    pub fn resolve_type_path(&self, segments: &[String]) -> Result<DefId, String> {
        let (pkg, used) = self.package_prefix(segments);
        let rest = &segments[used..];
        if pkg.is_none()
            && segments.len() > 1
            && matches!(segments[0].as_str(), "std" | "alloc")
            && let Some(advice) = crate::std_paths::advice(segments, false)
        {
            return Err(advice.message);
        }
        match (pkg, rest) {
            (None, [name]) => self.type_named(name).ok_or_else(|| {
                self.env.read_interface(self.pkg);
                let prelude = ["Option", "Result", "Vec", "String", "Map", "str", "bool", "char"];
                let known = self.types.keys().map(String::as_str).chain(prelude);
                format!("cannot find type `{name}`{}", crate::ty::did_you_mean(name, known))
            }),
            (Some(pkg), [name]) => self.in_package(&pkg, name, true)?.ok_or_else(|| {
                format!("cannot find type `{name}` in `{}`", pkg.replace('/', "::"))
            }),
            (Some(pkg), [next, ..]) => Err(self
                .not_imported(&pkg, next)
                .unwrap_or_else(|| format!("cannot find type `{}`", segments.join("::")))),
            // `Pairs<i32>::Item`, where only a type parameter can stand before the `::`
            (None, [head, name]) if self.type_named(head).is_some() => Err(format!(
                "cannot find type `{head}::{name}`: an associated type is named through a type parameter, \
                 as in `I::{name}`; write the type that the impl gives for `{name}`"
            )),
            _ => Err(format!("cannot find type `{}`", segments.join("::"))),
        }
    }

    /// What to say of a path that goes on after the package `pkg` with `next`, which is
    /// written as a package is and is not one this build knows: a full path such as
    /// `core::sync::Arc` names what a `use` of its package brought in.
    pub fn not_imported(&self, pkg: &str, next: &str) -> Option<String> {
        let named_as_package = next.chars().next().is_some_and(|c| c.is_lowercase());
        if pkg.is_empty() || !named_as_package || self.env.has_scope(&format!("{pkg}/{next}")) {
            return None;
        }
        let shown = format!("{}::{next}", pkg.replace('/', "::"));
        Some(format!("package `{shown}` is not imported; add `use {shown};`"))
    }

    pub fn resolve_type(&self, tr: &TypeRef, cx: &TyCx, diags: &mut Vec<Diagnostic>) -> Ty {
        match tr {
            TypeRef::Path { segments, args, span } => {
                if let [name] = segments.as_slice() {
                    if let Some(i) = cx.generics.iter().position(|g| g == name) {
                        return Ty::Param(i as u32);
                    }
                    if name == "Self" {
                        return match cx.self_ty {
                            Some(t) => t.clone(),
                            None => {
                                diags.push(Diagnostic::error(
                                    *span,
                                    "`Self` is only available inside an `impl` block",
                                ));
                                Ty::Error
                            }
                        };
                    }
                    if args.is_empty()
                        && let Some((_, ty)) = cx.assoc.iter().find(|(n, _)| n == name)
                    {
                        return ty.clone();
                    }
                    if let Some(prim) = primitive_type(name)
                        && self.type_named(name).is_none()
                    {
                        return prim;
                    }
                }
                // `T::Item`, `Self::Item`: an associated type
                if let [first, name] = segments.as_slice()
                    && args.is_empty()
                {
                    let subject = match cx.generics.iter().position(|g| g == first) {
                        Some(i) => Some(Ty::Param(i as u32)),
                        None if first == "Self" => cx.self_ty.cloned(),
                        None => None,
                    };
                    if let Some(subject) = subject {
                        if first == "Self"
                            && let Some((_, ty)) = cx.assoc.iter().find(|(n, _)| n == name)
                        {
                            return ty.clone();
                        }
                        return self.projection(&subject, name, cx, *span, diags);
                    }
                }
                let id = match self.resolve_type_path(segments) {
                    Ok(id) => id,
                    Err(msg) => {
                        diags.push(Diagnostic::error(*span, msg));
                        return Ty::Error;
                    }
                };
                if self.trait_arity(id).is_some() {
                    diags.push(Diagnostic::error(
                        *span,
                        format!(
                            "`{}` is a trait, not a type; a trait says what a type can do and is \
                             used as a bound",
                            segments.join("::")
                        ),
                    ));
                    return Ty::Error;
                }
                if let Some(alias) = self.alias(id) {
                    let arity = alias.generics.len();
                    if args.len() != arity {
                        diags.push(Diagnostic::error(
                            *span,
                            format!(
                                "type alias `{}` takes {arity} generic argument{} but {} {} supplied",
                                segments.join("::"),
                                if arity == 1 { "" } else { "s" },
                                args.len(),
                                if args.len() == 1 { "was" } else { "were" },
                            ),
                        ));
                        return Ty::Error;
                    }
                    let args: Vec<Ty> =
                        args.iter().map(|a| self.resolve_type(a, cx, diags)).collect();
                    return alias.ty.subst(&args);
                }
                let arity = self.arity(id);
                if args.len() != arity {
                    diags.push(Diagnostic::error(
                        *span,
                        format!(
                            "type `{}` takes {arity} generic argument{} but {} {} supplied",
                            segments.join("::"),
                            if arity == 1 { "" } else { "s" },
                            args.len(),
                            if args.len() == 1 { "was" } else { "were" },
                        ),
                    ));
                    return Ty::Error;
                }
                // a `dyn` type can be the argument of a `?Sized` type parameter: `Box<dyn Shape>`
                let unsized_params = self
                    .own_unsized
                    .and_then(|m| m.get(&id))
                    .or_else(|| self.env.adt(id).map(|a| &a.maybe_unsized));
                let resolved = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| match a {
                        TypeRef::Dyn(bound)
                            if unsized_params.is_some_and(|u| u.contains(&(i as u32))) =>
                        {
                            self.resolve_dyn(bound, cx, diags)
                        }
                        other => self.resolve_type(other, cx, diags),
                    })
                    .collect();
                Ty::Adt(id, resolved)
            }
            // behind a pointer is where a `dyn` value lives
            TypeRef::Ref(t, m) => match &**t {
                TypeRef::Dyn(bound) => Ty::Ref(Box::new(self.resolve_dyn(bound, cx, diags)), *m),
                other => Ty::Ref(Box::new(self.resolve_type(other, cx, diags)), *m),
            },
            TypeRef::Ptr(t) => match &**t {
                TypeRef::Dyn(bound) => Ty::Ptr(Box::new(self.resolve_dyn(bound, cx, diags))),
                other => Ty::Ptr(Box::new(self.resolve_type(other, cx, diags))),
            },
            TypeRef::Array(t, len, span) => {
                let elem = self.resolve_type(t, cx, diags);
                let len = match len {
                    Some(expr) if let Some(path) = names_param(expr, cx) => Err(format!(
                        "an array length cannot depend on a type parameter: `{}` is known only for \
                         a given type",
                        path.join("::")
                    )),
                    Some(expr) => self.array_len_in(expr, cx.self_ty),
                    None => Err("an array length must be a constant expression".to_string()),
                };
                match len {
                    Ok(n) => Ty::Array(Box::new(elem), n),
                    Err(message) => {
                        diags.push(Diagnostic::error(*span, message));
                        Ty::Error
                    }
                }
            }
            TypeRef::Slice(t) => Ty::Slice(Box::new(self.resolve_type(t, cx, diags)), false),
            TypeRef::SliceMut(t) => Ty::Slice(Box::new(self.resolve_type(t, cx, diags)), true),
            TypeRef::FnPtr(ps, r) => Ty::FnPtr(
                ps.iter()
                    .map(|p| self.resolve_type(p, &TyCx { opaques: None, ..*cx }, diags))
                    .collect(),
                Box::new(self.resolve_type(r, cx, diags)),
            ),
            TypeRef::Tuple(elems, span) => {
                let elems: Vec<Ty> =
                    elems.iter().map(|t| self.resolve_type(t, cx, diags)).collect();
                match self.tuple_type(elems.len()) {
                    Some(tuple) => Ty::Adt(tuple, elems),
                    None => {
                        diags.push(Diagnostic::error(
                            *span,
                            format!("a tuple has between 2 and {MAX_TUPLE} elements"),
                        ));
                        Ty::Error
                    }
                }
            }
            TypeRef::Closure(kind, ps, r) => {
                let sig = Ty::FnPtr(
                    ps.iter()
                        .map(|p| self.resolve_type(p, &TyCx { opaques: None, ..*cx }, diags))
                        .collect(),
                    Box::new(self.resolve_type(r, cx, diags)),
                );
                match self.core_type(kind.type_name()) {
                    Some(closure) => Ty::Adt(closure, vec![sig]),
                    None => Ty::Error,
                }
            }
            TypeRef::Dyn(bound) => {
                // resolved all the same, so that what is wrong with it is said as well
                self.resolve_dyn(bound, cx, diags);
                diags.push(Diagnostic::error(
                    bound.span,
                    format!(
                        "a `dyn` value has no size of its own: it lives behind a pointer, as in \
                         `&dyn {0}` or `Box<dyn {0}>`",
                        bound.path.join("::")
                    ),
                ));
                Ty::Error
            }
            TypeRef::Impl(bounds, span) => {
                let Some(slots) = cx.opaques else {
                    diags.push(Diagnostic::error(
                        *span,
                        "`impl Trait` is only supported in the result of a function: write the type, \
                         a type parameter, or `Box<dyn Trait>`",
                    ));
                    return Ty::Error;
                };
                let mut found = slots.found.borrow_mut();
                found.push((bounds.clone(), *span));
                let index = found.len() as u32 - 1;
                Ty::Opaque(Box::new(OpaqueTy { def: slots.def, index, args: slots.args.clone() }))
            }
            TypeRef::Unit => Ty::Unit,
            TypeRef::Never => Ty::Never,
            TypeRef::Infer(_) if cx.holes => HOLE,
            TypeRef::Infer(span) => {
                diags.push(Diagnostic::error(
                    *span,
                    "`_` is a type to be worked out, which a signature cannot leave open; write the type",
                ));
                Ty::Error
            }
            TypeRef::Error => Ty::Error,
        }
    }

    /// A type of the core library, also while the core library itself is being built.
    pub fn core_type(&self, name: &str) -> Option<DefId> {
        if self.pkg == CORE { self.local_named(name, true) } else { self.env.core_type(name) }
    }

    /// The type behind a tuple of `len` elements written `(a, b, ..)`.
    pub fn tuple_type(&self, len: usize) -> Option<DefId> {
        if !(2..=MAX_TUPLE).contains(&len) {
            return None;
        }
        self.core_type(&format!("Tuple{len}"))
    }
}

/// The most elements a tuple, and the most variables a closure's captures, can have.
pub const MAX_TUPLE: usize = 8;

/// The path in `expr` that starts with a type parameter, or with `Self` where that is one:
/// a value that each instance of the code has its own of.
pub fn names_param<'e>(expr: &'e ConstExpr, cx: &TyCx) -> Option<&'e [String]> {
    let param = |path: &[String]| {
        let Some(first) = path.first().filter(|_| path.len() == 2) else { return false };
        cx.generics.iter().any(|g| g == first)
            || (first == "Self" && matches!(cx.self_ty, Some(Ty::Param(_))))
    };
    match expr {
        ConstExpr::Path(path) => param(path).then_some(path.as_slice()),
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) | ConstExpr::Field(e, _) => {
            names_param(e, cx)
        }
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b)
        | ConstExpr::Index(a, b) => names_param(a, cx).or_else(|| names_param(b, cx)),
        ConstExpr::If { cond, then_br, else_br } => names_param(cond, cx)
            .or_else(|| names_param(then_br, cx))
            .or_else(|| names_param(else_br, cx)),
        _ => None,
    }
}
