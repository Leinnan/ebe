use super::*;
use super::extern_abi::reflect_blocker;

/// Cached `DefId`s for the well-known types and traits declared in `core`, populated once
/// when the `core` package is inserted into `Env`.
#[derive(Debug, Clone, Default)]
pub struct CoreItems {
    pub string: Option<DefId>,
    pub vec: Option<DefId>,
    pub map: Option<DefId>,
    pub option: Option<DefId>,
    pub result: Option<DefId>,
    pub box_ty: Option<DefId>,
    pub range: Option<DefId>,
    pub range_inclusive: Option<DefId>,
    pub deref: Option<DefId>,
    pub deref_mut: Option<DefId>,
    pub index: Option<DefId>,
    pub index_mut: Option<DefId>,
    pub iterator: Option<DefId>,
    pub closure: Option<DefId>,
    pub send_closure: Option<DefId>,
    pub sync_closure: Option<DefId>,
    pub tuples: [Option<DefId>; 8],
}

impl CoreItems {
    fn from_scope(scope: &PackageScope) -> Self {
        let get = |name: &str| scope.types.get(name).copied();
        Self {
            string: get("String"),
            vec: get("Vec"),
            map: get("Map"),
            option: get("Option"),
            result: get("Result"),
            box_ty: get("Box"),
            range: get("Range"),
            range_inclusive: get("RangeInclusive"),
            deref: get("Deref"),
            deref_mut: get("DerefMut"),
            index: get("Index"),
            index_mut: get("IndexMut"),
            iterator: get("Iterator"),
            closure: get("Closure"),
            send_closure: get("SendClosure"),
            sync_closure: get("SyncClosure"),
            tuples: [
                get("Tuple1"),
                get("Tuple2"),
                get("Tuple3"),
                get("Tuple4"),
                get("Tuple5"),
                get("Tuple6"),
                get("Tuple7"),
                get("Tuple8"),
            ],
        }
    }

    fn lookup(&self, name: &str) -> Option<Option<DefId>> {
        Some(match name {
            "String" => self.string,
            "Vec" => self.vec,
            "Map" => self.map,
            "Option" => self.option,
            "Result" => self.result,
            "Box" => self.box_ty,
            "Range" => self.range,
            "RangeInclusive" => self.range_inclusive,
            "Deref" => self.deref,
            "DerefMut" => self.deref_mut,
            "Index" => self.index,
            "IndexMut" => self.index_mut,
            "Iterator" => self.iterator,
            "Closure" => self.closure,
            "SendClosure" => self.send_closure,
            "SyncClosure" => self.sync_closure,
            "Tuple1" => self.tuples[0],
            "Tuple2" => self.tuples[1],
            "Tuple3" => self.tuples[2],
            "Tuple4" => self.tuples[3],
            "Tuple5" => self.tuples[4],
            "Tuple6" => self.tuples[5],
            "Tuple7" => self.tuples[6],
            "Tuple8" => self.tuples[7],
            _ => return None,
        })
    }
}

/// Everything name resolution and type checking can see: the scopes of all packages resolved
/// so far.
#[derive(Debug, Clone)]
pub struct Env {
    pub(super) scopes: HashMap<String, Arc<PackageScope>>,
    pub(super) file_pkg: HashMap<FileId, String>,
    /// All package paths that exist in the workspace (resolved or not).
    pub(super) packages: BTreeSet<String>,
    /// The impls of each trait, by the head of the type they are for.
    impl_index: HashMap<(DefId, HeadKey), Vec<ImplId>>,
    /// For each owner, the owners whose impls its code sees: itself, what it depends on
    /// and `core`. An owner that is not listed sees every impl.
    owners: HashMap<String, BTreeSet<String>>,
    /// The import cycles among the packages, each as the packages along it, and whether an
    /// import in a test file closes it.
    cycles: Vec<(Vec<String>, bool)>,
    core_items: CoreItems,
    revision: u64,
}

impl Default for Env {
    fn default() -> Self {
        Self::new(BTreeSet::new())
    }
}

fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Env {
    pub fn new(packages: BTreeSet<String>) -> Self {
        Self {
            scopes: HashMap::new(),
            file_pkg: HashMap::new(),
            packages,
            impl_index: HashMap::new(),
            owners: HashMap::new(),
            cycles: Vec::new(),
            core_items: CoreItems::default(),
            revision: next_revision(),
        }
    }

    /// Cached well-known `core` type and trait `DefId`s.
    pub fn core_items(&self) -> &CoreItems {
        &self.core_items
    }

    /// Say which owners' impls the code of each owner sees.
    pub fn set_owners(&mut self, owners: HashMap<String, BTreeSet<String>>) {
        self.revision = next_revision();
        self.owners = owners;
    }

    /// Say which import cycles there are: each a list of packages, every one importing the
    /// next and the last the first.
    pub fn set_cycles(&mut self, cycles: Vec<(Vec<String>, bool)>) {
        self.revision = next_revision();
        self.cycles = cycles;
    }

    /// The cycle that `from` importing `to` is part of, written from `from` round to it again
    /// (`a` → `b` → `a`), and whether an import in a test file closes it.
    pub fn cycle_through(&self, from: &str, to: &str) -> Option<(String, bool)> {
        self.cycles.iter().find_map(|(cycle, through_tests)| {
            let n = cycle.len();
            let at = (0..n).find(|&i| cycle[i] == from && cycle[(i + 1) % n] == to)?;
            let names: Vec<String> =
                (0..=n).map(|k| format!("`{}`", cycle[(at + k) % n].replace('/', "::"))).collect();
            Some((names.join(" → "), *through_tests))
        })
    }

    /// Whether a package is on an import cycle.
    pub fn in_cycle(&self, pkg: &str) -> bool {
        self.cycles.iter().any(|(cycle, _)| cycle.iter().any(|p| p == pkg))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub fn insert(&mut self, scope: Arc<PackageScope>) {
        self.revision = next_revision();
        for f in &scope.files {
            self.file_pkg.insert(*f, scope.path.clone());
        }
        if let Some(old) = self.scopes.get(&scope.path) {
            let gone: BTreeSet<ImplId> = old.impls.keys().copied().collect();
            if !gone.is_empty() {
                self.impl_index.retain(|_, ids| {
                    ids.retain(|id| !gone.contains(id));
                    !ids.is_empty()
                });
            }
        }
        for imp in scope.impls.values() {
            if let Some(head) = head_key(&imp.self_ty) {
                let ids = self.impl_index.entry((imp.trait_ref.trait_id, head)).or_default();
                ids.push(imp.id);
                ids.sort_unstable();
            }
        }
        if scope.path == CORE {
            self.core_items = CoreItems::from_scope(&scope);
        }
        self.scopes.insert(scope.path.clone(), scope);
    }
    pub fn scope_of(&self, file: FileId) -> Option<&PackageScope> {
        let scope = self.scope_for_file(file)?;
        read(|| Read::Scope(scope.path.clone()));
        Some(scope)
    }

    // Callers that read an individual part of a scope record it through its accessor.
    pub(crate) fn scope_for_file(&self, file: FileId) -> Option<&PackageScope> {
        read(|| Read::FilePackage(file));
        self.file_scope(file)
    }

    pub fn package_scope(&self, name: &str) -> Option<&PackageScope> {
        read(|| Read::Scope(name.to_string()));
        self.scopes.get(name).map(Arc::as_ref)
    }

    pub fn scopes(&self) -> impl Iterator<Item = &PackageScope> {
        read(|| Read::Scopes);
        self.scopes.values().map(Arc::as_ref)
    }
    fn file_scope(&self, file: FileId) -> Option<&PackageScope> {
        self.file_pkg.get(&file).and_then(|p| self.scopes.get(p)).map(|s| &**s)
    }
    pub fn adt(&self, id: DefId) -> Option<&AdtDef> {
        read(|| Read::Adt(id));
        self.file_scope(id.file)?.adts.get(&id)
    }
    /// The signature of a function, or of the function that makes the value a static
    /// starts as, which is compiled like any other.
    pub fn fn_sig(&self, id: DefId) -> Option<&FnSig> {
        read(|| Read::Function(id));
        let scope = self.file_scope(id.file)?;
        scope.fns.get(&id).or_else(|| scope.statics.get(&id).map(|s| &s.init))
    }
    pub fn static_sig(&self, id: DefId) -> Option<&StaticSig> {
        read(|| Read::Static(id));
        self.file_scope(id.file)?.statics.get(&id)
    }
    pub fn const_sig(&self, id: DefId) -> Option<&ConstSig> {
        read(|| Read::Constant(id));
        self.file_scope(id.file)?.consts.get(&id)
    }
    pub fn trait_def(&self, id: DefId) -> Option<&TraitDef> {
        read(|| Read::Trait(id));
        self.file_scope(id.file)?.traits.get(&id)
    }
    pub fn impl_def(&self, id: ImplId) -> Option<&ImplDef> {
        read(|| Read::Impl(id));
        self.file_scope(id.file)?.impls.get(&id)
    }

    /// Where an impl is written: its file and the span of its header.
    pub fn impl_span(&self, id: ImplId) -> Option<Span> {
        self.file_scope(id.file)?.impl_spans.get(&id).copied()
    }

    /// Whether a file holds tests only (`*_test.ebe`).
    pub fn is_test_file(&self, file: FileId) -> bool {
        read(|| Read::FilePackage(file));
        self.file_scope(file).is_some_and(|s| s.test_files.contains(&file))
    }

    /// Whether an item exists for tests only: it is written in a test file, or it is a
    /// `#[test]` function or a closure in one. Nothing else may use it, as programs are built
    /// without it.
    pub fn is_test_code(&self, def: DefId) -> bool {
        let def = crate::hir::closure_owner(def).unwrap_or(def);
        self.is_test_file(def.file) || self.fn_sig(def).is_some_and(|sig| sig.test.is_some())
    }

    /// The owner of the package a file is in.
    pub fn owner_of(&self, file: FileId) -> &str {
        self.file_scope(file).map_or("", |s| s.owner.as_str())
    }

    fn sees(&self, viewer: &str, owner: &str) -> bool {
        self.owners.get(viewer).is_none_or(|seen| seen.contains(owner))
    }

    fn visible_impls(&self, trait_id: DefId, head: &HeadKey, viewer: &str) -> Vec<&ImplDef> {
        let Some(ids) = self.impl_index.get(&(trait_id, head.clone())) else { return Vec::new() };
        ids.iter()
            .filter_map(|id| self.file_scope(id.file)?.impls.get(id))
            .filter(|imp| self.sees(viewer, &imp.owner))
            .collect()
    }

    /// Every impl of a trait for types with the given head, whoever wrote it. This is what
    /// the program as a whole is made from; what code may rely on is `impls_for`.
    pub fn all_impls_for(&self, trait_id: DefId, head: &HeadKey) -> Vec<&ImplDef> {
        let Some(ids) = self.impl_index.get(&(trait_id, head.clone())) else { return Vec::new() };
        ids.iter().filter_map(|id| self.file_scope(id.file)?.impls.get(id)).collect()
    }

    /// The impls of a trait for types with the given head that code of `viewer` sees.
    pub fn impls_for(&self, trait_id: DefId, head: &HeadKey, viewer: &str) -> Vec<&ImplDef> {
        read(|| Read::Impls(trait_id, head.clone(), viewer.to_string()));
        self.visible_impls(trait_id, head, viewer)
    }

    /// Every impl of a trait in the program, grouped by trait and head.
    pub fn impl_groups(&self) -> impl Iterator<Item = Vec<&ImplDef>> {
        let mut keys: Vec<&(DefId, HeadKey)> = self.impl_index.keys().collect();
        keys.sort();
        keys.into_iter().map(|key| {
            self.impl_index[key]
                .iter()
                .filter_map(|id| self.file_scope(id.file)?.impls.get(id))
                .collect()
        })
    }

    fn impls_in(&self, file: FileId) -> Vec<&ImplDef> {
        let Some(scope) = self.file_scope(file) else { return Vec::new() };
        scope
            .impls
            .range(ImplId { file, index: 0 }..=ImplId { file, index: u32::MAX })
            .map(|(_, imp)| imp)
            .collect()
    }

    /// The impls of traits written in a file.
    pub fn file_impls(&self, file: FileId) -> Vec<&ImplDef> {
        read(|| Read::FileImpls(file));
        self.impls_in(file)
    }

    fn traits_with_method(&self, file: FileId, name: &str) -> Vec<DefId> {
        let Some(scope) = self.file_scope(file) else { return Vec::new() };
        let declares = |id: &DefId| {
            self.file_scope(id.file)
                .and_then(|s| s.traits.get(id))
                .is_some_and(|t| t.methods.contains_key(name))
        };
        let own = scope.traits.keys().copied();
        let imported = scope.imports.get(&file).into_iter().flat_map(|i| i.values()).filter_map(|i| i.ty);
        // the traits every file has in scope
        let core = self.scopes.get(CORE).filter(|_| scope.path != CORE);
        let prelude = PRELUDE_TRAITS.iter().filter_map(|name| core?.types.get(*name).copied());
        let mut out: Vec<DefId> = own.chain(imported).chain(prelude).filter(declares).collect();
        out.sort_unstable_by_key(|id| self.def_order(*id));
        out.dedup();
        out
    }

    /// Where a definition is written, which orders definitions as they are written: by
    /// file, then by place in the file. (The index of a `DefId` says nothing about it.)
    pub fn def_order(&self, id: DefId) -> (FileId, Span, u32) {
        let span = self.file_scope(id.file).and_then(|s| s.def_info.get(&id)).map_or((0, 0), |d| d.name_span);
        (id.file, span, id.index)
    }

    /// The traits whose methods a file can call with a dot, among those that declare a
    /// method named `name`: the traits of its own package and the ones it imports.
    pub fn method_traits(&self, file: FileId, name: &str) -> Vec<DefId> {
        read(|| Read::MethodTraits(file, name.to_string()));
        self.traits_with_method(file, name)
    }
    pub fn core(&self) -> Option<&PackageScope> {
        self.package_scope(CORE)
    }
    pub fn core_type(&self, name: &str) -> Option<DefId> {
        if let Some(cached) = self.core_items.lookup(name) {
            read(|| Read::Type(CORE.to_string(), name.to_string()));
            return cached;
        }
        self.named(CORE, name, true)
    }
    pub fn core_fn(&self, name: &str) -> Option<DefId> {
        let id = self.named(CORE, name, false)?;
        self.fn_sig(id).map(|_| id)
    }
    /// A type declared in the core package at `pkg`, such as `core/process`.
    pub fn core_package_type(&self, pkg: &str, name: &str) -> Option<DefId> {
        self.named(pkg, name, true)
    }
    /// A function declared in the core package at `pkg`, such as `core/process`.
    pub fn core_package_fn(&self, pkg: &str, name: &str) -> Option<DefId> {
        let id = self.named(pkg, name, false)?;
        self.fn_sig(id).map(|_| id)
    }
    /// A type of `core::reflect`, the package the compiler's type descriptions are declared in.
    pub fn reflect_type(&self, name: &str) -> Option<DefId> {
        self.named(REFLECT, name, true)
    }
    /// A function of `core::reflect`.
    pub fn reflect_fn(&self, name: &str) -> Option<DefId> {
        let id = self.named(REFLECT, name, false)?;
        self.fn_sig(id).map(|_| id)
    }
    pub fn method(&self, adt: DefId, name: &str) -> Option<DefId> {
        read(|| Read::Method(adt, name.to_string()));
        self.file_scope(adt.file)?.methods.get(&adt)?.get(name).copied()
    }

    /// A method `core` defines on a built-in type such as `str`.
    pub fn prim_method(&self, ty: &Ty, name: &str) -> Option<DefId> {
        let key = inherent_key(ty)?;
        read(|| Read::PrimitiveMethod(key.to_string(), name.to_string()));
        let tables = &self.scopes.get(CORE)?.prim_methods;
        let found = tables.get(key).and_then(|table| table.get(name)).copied();
        // a mutable view has the methods of a view as well
        match (found, key) {
            (None, "[mut]") => {
                read(|| Read::PrimitiveMethod("[]".to_string(), name.to_string()));
                tables.get("[]")?.get(name).copied()
            }
            (found, _) => found,
        }
    }

    pub(super) fn named(&self, pkg: &str, name: &str, ty: bool) -> Option<DefId> {
        read(|| {
            let pkg = pkg.to_string();
            let name = name.to_string();
            if ty { Read::Type(pkg, name) } else { Read::Value(pkg, name) }
        });
        let scope = self.scopes.get(pkg)?;
        let table = if ty { &scope.types } else { &scope.values };
        table.get(name).copied()
    }

    pub(crate) fn import(&self, file: FileId, name: &str) -> Option<&Import> {
        read(|| Read::Import(file, name.to_string()));
        self.file_scope(file)?.imports.get(&file)?.get(name)
    }

    pub(super) fn has_package(&self, pkg: &str) -> bool {
        read(|| Read::PackageExists(pkg.to_string()));
        self.packages.contains(pkg)
    }

    pub(super) fn has_scope(&self, pkg: &str) -> bool {
        read(|| Read::ScopeExists(pkg.to_string()));
        self.scopes.contains_key(pkg)
    }

    /// Diagnostics that search every candidate depend on the scope as a whole.
    pub(crate) fn read_interface(&self, pkg: &str) {
        read(|| Read::Interface(pkg.to_string()));
    }

    pub(crate) fn file_definitions(
        &self,
        file: FileId,
    ) -> impl Iterator<Item = (&DefId, &DefInfo)> {
        read(|| Read::Definitions(file));
        // in the order they are written
        let mut defs: Vec<(&DefId, &DefInfo)> = self.file_scope(file).into_iter().flat_map(move |scope| {
            scope.def_info.range(DefId { file, index: 0 }..=DefId { file, index: u32::MAX })
        }).collect();
        defs.sort_by_key(|(_, info)| info.name_span);
        defs.into_iter()
    }

    pub(crate) fn interface(&self, key: &Interface) -> Option<[u8; 32]> {
        let scope = match key {
            Interface::File(file) => self.file_scope(*file)?,
            Interface::Package(name) => self.scopes.get(name)?,
        };
        Some(scope.interface_hash)
    }

    pub(crate) fn hash_read(&self, key: &Read, hash: &mut blake3::Hasher) {
        fn add<T: Serialize>(hash: &mut blake3::Hasher, value: T) {
            postcard::to_io(&value, hash).expect("environment read serializes");
        }
        add(hash, key);
        match key {
            Read::FilePackage(file) => add(hash, self.file_scope(*file).map(|s| &s.path)),
            Read::Definitions(file) => {
                for entry in self.file_definitions(*file) {
                    add(hash, Some(entry));
                }
                add(hash, None::<()>);
            }
            Read::Import(file, name) => add(hash, self.import(*file, name)),
            Read::Type(pkg, name) => add(hash, self.named(pkg, name, true)),
            Read::Value(pkg, name) => add(hash, self.named(pkg, name, false)),
            Read::PackageExists(pkg) => add(hash, self.has_package(pkg)),
            Read::ScopeExists(pkg) => add(hash, self.has_scope(pkg)),
            Read::Scope(pkg) => add(hash, self.scopes.get(pkg).map(Arc::as_ref)),
            Read::Scopes => add(hash, self.scopes.iter().map(|(k, v)| (k, v.as_ref())).collect::<BTreeMap<_, _>>()),
            Read::Interface(pkg) => add(hash, self.scopes.get(pkg).map(|s| s.interface_hash)),
            Read::Adt(id) => add(hash, self.adt(*id)),
            Read::Function(id) => add(hash, self.fn_sig(*id)),
            Read::Constant(id) => add(hash, self.const_sig(*id)),
            Read::Static(id) => add(hash, self.static_sig(*id)),
            Read::Method(id, name) => add(hash, self.method(*id, name)),
            Read::PrimitiveMethod(key, name) => {
                add(hash, self.scopes.get(CORE).and_then(|s| s.prim_methods.get(key)).and_then(|m| m.get(name)));
            }
            Read::Trait(id) => add(hash, self.trait_def(*id)),
            Read::Impl(id) => add(hash, self.impl_def(*id)),
            Read::Impls(trait_id, head, viewer) => add(hash, self.visible_impls(*trait_id, head, viewer)),
            Read::FileImpls(file) => add(hash, self.impls_in(*file)),
            Read::MethodTraits(file, name) => add(hash, self.traits_with_method(*file, name)),
        }
    }

    /// Which of the traits the compiler turns to this is, if any.
    pub fn lang_trait(&self, trait_id: DefId) -> Option<LangTrait> {
        LangTrait::ALL.into_iter().find(|t| self.core_type(t.name()) == Some(trait_id))
    }

    /// Which of `Send` and `Sync` a trait is, if it is one of them.
    pub fn marker(&self, trait_id: DefId) -> Option<Marker> {
        Marker::ALL.into_iter().find(|m| self.core_type(m.name()) == Some(trait_id))
    }

    /// `Send` or `Sync` as a bound.
    pub fn marker_ref(&self, which: Marker) -> Option<TraitRef> {
        let trait_id = self.core_type(which.name()).filter(|id| self.trait_def(*id).is_some())?;
        Some(TraitRef { trait_id, args: Vec::new() })
    }

    /// The trait of the core library the compiler knows by this name.
    pub fn lang_trait_id(&self, which: LangTrait) -> Option<DefId> {
        self.core_type(which.name()).filter(|id| self.trait_def(*id).is_some())
    }

    /// The method of a type's `impl AsStr`, which lends it the methods of `str`.
    pub fn as_str_method(&self, adt: DefId) -> Option<DefId> {
        self.adt(adt)?.hooks.as_str
    }

    /// The type whose destructor `f` is.
    pub fn destructor_owner(&self, f: DefId) -> Option<&AdtDef> {
        let imp = self.impl_def(self.fn_sig(f)?.trait_impl?)?;
        let Ty::Adt(id, _) = &imp.self_ty else { return None };
        let adt = self.adt(*id)?;
        (adt.drop_fn == Some(f)).then_some(adt)
    }

    /// The method of a type's `impl Clone`, which replaces the structural clone.
    ///
    /// A type with a destructor owns something its fields do not describe, so copying it
    /// field by field would release that thing twice: it can only be cloned by an impl of
    /// its own.
    pub fn clone_fn(&self, adt: &AdtDef) -> Option<DefId> {
        adt.hooks.clone
    }

    /// The type parameters of a type that its own `clone` cannot be cloning: those its
    /// `impl Clone` declares `?Sized`, as `impl<T: ?Sized> Clone for Arc<T>` does. A value
    /// that may have no size of its own cannot be made a copy of, so such a clone makes
    /// another owner of the value it has, whatever that value is.
    pub fn clone_shares(&self, adt: &AdtDef) -> Vec<u32> {
        self.clone_fn(adt).and_then(|f| self.fn_sig(f)).map(|sig| sig.maybe_unsized.clone()).unwrap_or_default()
    }

    /// The type that makes `ty` impossible to clone: one with a destructor and no `clone`
    /// method, stored somewhere inside `ty`. Type parameters are judged once they are known.
    pub fn clone_blocker(&self, ty: &Ty) -> Option<DefId> {
        fn go(env: &Env, ty: &Ty, seen: &mut BTreeSet<Ty>) -> Option<DefId> {
            match ty {
                Ty::Array(t, _) => go(env, t, seen),
                Ty::Adt(id, args) => {
                    if !seen.insert(ty.clone()) {
                        return None;
                    }
                    let adt = env.adt(*id)?;
                    if env.clone_fn(adt).is_some() {
                        // a hand-written clone clones the values of its type arguments,
                        // but for those it only makes another owner of
                        let shared = env.clone_shares(adt);
                        return args
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| !shared.contains(&(*i as u32)))
                            .find_map(|(_, a)| go(env, a, seen));
                    }
                    if adt.drop_fn.is_some() {
                        return Some(*id);
                    }
                    adt.all_fields().find_map(|f| go(env, &f.ty.subst(args), seen))
                }
                _ => None,
            }
        }
        go(self, ty, &mut BTreeSet::new())
    }

    /// The type that makes `ty` impossible to hash: one with an `Eq` of its own and no
    /// `Hash` to go with it, stored somewhere inside `ty`. What is derived for it would hash
    /// values apart that its `==` calls equal.
    pub fn hash_blocker(&self, ty: &Ty) -> Option<DefId> {
        fn go(env: &Env, ty: &Ty, seen: &mut BTreeSet<Ty>) -> Option<DefId> {
            match ty {
                Ty::Array(t, _) | Ty::Slice(t, _) | Ty::Ref(t, _) => go(env, t, seen),
                Ty::Adt(id, args) => {
                    if !seen.insert(ty.clone()) {
                        return None;
                    }
                    let adt = env.adt(*id)?;
                    if adt.hooks.hash.is_some() {
                        // its own hash hashes what it sees fit; that is looked at in turn
                        return None;
                    }
                    if adt.hooks.eq.is_some() {
                        return Some(*id);
                    }
                    adt.all_fields().find_map(|f| go(env, &f.ty.subst(args), seen))
                }
                _ => None,
            }
        }
        go(self, ty, &mut BTreeSet::new())
    }

    /// The pointer type that prevents `ty` from being ordered structurally: a raw pointer or
    /// function pointer directly, or stored inside a field/element of a type without its own
    /// `Ord` impl.
    pub fn ord_blocker(&self, ty: &Ty) -> Option<Ty> {
        fn go(env: &Env, ty: &Ty, seen: &mut BTreeSet<Ty>) -> Option<Ty> {
            match ty {
                Ty::Ptr(_) | Ty::FnPtr(..) => Some(ty.clone()),
                Ty::Array(t, _) | Ty::Slice(t, _) | Ty::Ref(t, _) => go(env, t, seen),
                Ty::Adt(id, args) => {
                    if !seen.insert(ty.clone()) {
                        return None;
                    }
                    let adt = env.adt(*id)?;
                    if adt.hooks.cmp.is_some() {
                        // its own `Ord` impl defines its order (bounds checked separately)
                        return None;
                    }
                    adt.all_fields().find_map(|f| go(env, &f.ty.subst(args), seen))
                }
                _ => None,
            }
        }
        go(self, ty, &mut BTreeSet::new())
    }

    /// The `dyn` type held somewhere inside a value of type `ty`, also in a field or behind
    /// a pointer. Nothing can be derived for such a value from what it is made of, since
    /// that is only known when the program runs.
    ///
    /// With `owned` only a `dyn` value the type owns counts, as a `Box<dyn Shape>` does:
    /// a pointer to one is copied like any pointer.
    pub fn dyn_inside(&self, ty: &Ty, owned: bool) -> Option<Ty> {
        fn go(env: &Env, ty: &Ty, owned: bool, seen: &mut BTreeSet<Ty>) -> Option<Ty> {
            match ty {
                Ty::Dyn(_) => Some(ty.clone()),
                Ty::Ref(t, _) | Ty::Ptr(t) | Ty::Slice(t, _) if !owned => go(env, t, owned, seen),
                Ty::Array(t, _) => go(env, t, owned, seen),
                Ty::Adt(id, args) => {
                    if !seen.insert(ty.clone()) {
                        return None;
                    }
                    let adt = env.adt(*id)?;
                    if owned {
                        // Asked for a clone. A type with a `clone` of its own clones
                        // the values of its type arguments, but for those it only makes
                        // another owner of; any other type is cloned field by field.
                        if env.clone_fn(adt).is_some() {
                            let shared = env.clone_shares(adt);
                            return args
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| !shared.contains(&(*i as u32)))
                                .find_map(|(_, a)| go(env, a, owned, seen));
                        }
                        return adt.all_fields().find_map(|f| go(env, &f.ty.subst(args), owned, seen));
                    }
                    if let Some(found) = args.iter().find_map(|a| go(env, a, owned, seen)) {
                        return Some(found);
                    }
                    adt.all_fields().find_map(|f| go(env, &f.ty.subst(args), owned, seen))
                }
                _ => None,
            }
        }
        go(self, ty, owned, &mut BTreeSet::new())
    }

    pub fn is_copy(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Adt(id, args) => {
                self.adt(*id).is_some_and(|a| a.copy) && args.iter().all(|a| self.is_copy(a))
            }
            Ty::Array(t, _) => self.is_copy(t),
            Ty::Param(_) | Ty::Infer(_) | Ty::Proj(_) | Ty::Dyn(_) => false,
            _ => true,
        }
    }

    /// The type that makes `ty` impossible to describe with `type_info`: a struct or enum
    /// that is not marked `#[reflect]`, named by `ty` itself or among its type arguments.
    /// Pointers and functions are described without looking at what they refer to. Type
    /// parameters are judged once they are known. The fields of a `#[reflect]` type were
    /// checked where it is declared.
    pub fn reflect_blocker(&self, ty: &Ty) -> Option<DefId> {
        reflect_blocker(ty, &|id| self.adt(id).map(|a| a.reflect))
    }

    /// The elements of a tuple type written `(a, b, ..)`.
    pub fn tuple_elems<'t>(&self, ty: &'t Ty) -> Option<&'t [Ty]> {
        let Ty::Adt(id, args) = ty else { return None };
        let adt = self.adt(*id)?;
        let tuple = adt.in_core()
            && args.len() >= 2
            && adt.name.strip_prefix("Tuple").is_some_and(|n| n.parse() == Ok(args.len()));
        tuple.then_some(args.as_slice())
    }

    /// What kind of closure a type is, if it is the type of a closure.
    pub fn closure_kind(&self, ty: &Ty) -> Option<ClosureKind> {
        let Ty::Adt(id, _) = ty else { return None };
        ClosureKind::ALL.into_iter().find(|kind| self.core_type(kind.type_name()) == Some(*id))
    }

    /// Parameter and result types of a closure type `|A, B| -> R`.
    pub fn closure_sig<'t>(&self, ty: &'t Ty) -> Option<(&'t [Ty], &'t Ty)> {
        let Ty::Adt(_, args) = ty else { return None };
        self.closure_kind(ty)?;
        match args.as_slice() {
            [Ty::FnPtr(params, ret)] => Some((params.as_slice(), ret)),
            _ => None,
        }
    }

}
