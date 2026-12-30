use super::consts::{AggCx, AliasCx, ConstCx};
use super::extern_abi::{
    expanding_fields, extern_ty_problem, number_variants, reflect_blocker, stores_inline,
};
use super::resolve::OpaqueSlots;
use super::*;

/// Longest prefix of `path` that names an existing package.
fn package_prefix_len(path: &[String], packages: &BTreeSet<String>) -> usize {
    (1..=path.len()).rev().find(|k| packages.contains(&path[..*k].join("/"))).unwrap_or(0)
}

/// The path of a `use` in the project's own sources without the project's name in front
/// (`use imgui::sys;` inside imgui is `sys`): `None` when it does not start with that name.
/// What is left is empty for the root package itself.
pub fn without_self_name<'a>(
    path: &'a [String],
    self_name: Option<&str>,
    packages: &BTreeSet<String>,
) -> Option<&'a [String]> {
    let name = self_name?;
    (path.first().is_some_and(|first| first == name) && !packages.contains(name))
        .then(|| &path[1..])
}

/// The package a path of an example's own names, from the example's root package
/// (`use store::Item;` in `examples/inventory` is `examples/inventory/store`), and how many
/// of the path's segments that takes.
fn from_example_root(
    pkg: &str,
    path: &[String],
    has: impl Fn(&str) -> bool,
) -> Option<(String, usize)> {
    let root = example_root(pkg)?;
    let mut full: Vec<String> = root.split('/').map(str::to_string).collect();
    let skip = full.len();
    full.extend(path.iter().cloned());
    (skip + 1..=full.len())
        .rev()
        .find(|k| has(&full[..*k].join("/")))
        .map(|k| (full[..k].join("/"), k - skip))
}

/// The package a `use` path names and how many of its segments that takes, `self_name`
/// put before the project's own paths (see [without_self_name]), and an example's own
/// packages found from its root.
fn package_of_use(
    pkg: &str,
    path: &[String],
    self_name: Option<&str>,
    packages: &BTreeSet<String>,
) -> Option<(String, usize)> {
    if let Some(found) = from_example_root(pkg, path, |p| packages.contains(p)) {
        return Some(found);
    }
    match without_self_name(path, self_name, packages) {
        Some(rest) => match package_prefix_len(rest, packages) {
            0 => packages.contains("").then(|| (String::new(), 1)),
            k => Some((rest[..k].join("/"), k + 1)),
        },
        None => match package_prefix_len(path, packages) {
            0 => None,
            k => Some((path[..k].join("/"), k)),
        },
    }
}

/// Packages a package depends on, derived from its `use` declarations. Every package other
/// than `core` implicitly depends on `core`. `self_name` is the project's own name for a
/// package of the project's own sources (`None` for a dependency's), which they may put
/// before their paths.
pub fn package_deps(
    pkg: &str,
    trees: &[&ItemTree],
    packages: &BTreeSet<String>,
    self_name: Option<&str>,
) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    if pkg != CORE && packages.contains(CORE) {
        deps.insert(CORE.to_string());
    }
    for tree in trees {
        for u in &tree.uses {
            if let Some((dep, _)) = package_of_use(pkg, &u.path, self_name, packages)
                && dep != pkg
            {
                deps.insert(dep);
            }
        }
    }
    deps
}

pub struct PackageInput<'a> {
    pub path: String,
    pub files: Vec<(FileId, &'a ItemTree)>,
    /// The dependency this package belongs to; empty for the project's own packages.
    pub owner: String,
    /// First path segments this package may import: its own packages, `core` and the
    /// dependencies its manifest declares. `None` allows every package.
    pub visible_roots: Option<BTreeSet<String>>,
    /// The files of the package that hold tests only (`*_test.ebe`).
    pub test_files: BTreeSet<FileId>,
    /// Packages of the project that are programs of their own (`[bin]` in `ebe.toml`), with
    /// the name of each: no other package may import them.
    pub binaries: BTreeMap<String, String>,
    /// The features of the manifest the package belongs to, and which are turned on.
    pub features: crate::cfg::Features,
    /// First path segments only the package's test files may import (all of its files, in
    /// an example): the project's dev-dependencies.
    pub dev_roots: BTreeSet<String>,
    /// The package is a dependency's that depends on the project back (a dev-dependency's,
    /// such as `imgui_sdl3` for imgui): it names the project's packages by the project's
    /// name, as the project's own sources may.
    pub names_project: bool,
    /// Virtual package paths synthesized for `openapi <alias> from "<path>";` declarations,
    /// keyed by `(file, alias)`.
    pub openapi_imports: BTreeMap<(FileId, String), String>,
    /// What running code made of constants of this package, for those that need it.
    pub known: BTreeMap<DefId, KnownConst>,
}

/// The value of a constant that the compile-time interpreter worked out, or why it has none
/// (`None` where that says nothing that other messages do not).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KnownConst {
    Value(Lit),
    Unusable(Option<ConstFailure>),
}

/// Why a constant cannot be evaluated, and where the operation that fails is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstFailure {
    pub message: String,
    pub at: Option<(FileId, Span)>,
    /// The function the operation is in, when it is not the constant's own value.
    pub within: String,
}

/// The `use`s that brought nothing in. No warning says that what they name is unused, and
/// those of Rust's library are said what Ebe has instead, once for each `use` item.
fn failed_imports(
    input: &PackageInput,
    imports: &BTreeMap<FileId, BTreeMap<String, Import>>,
    diags: &mut Vec<(FileId, Diagnostic)>,
) -> Vec<(FileId, String, Span)> {
    let mut failed = Vec::new();
    for (file, tree) in &input.files {
        let table = imports.get(file);
        // the advice for each `use` item, and the path it is for
        let mut advised: BTreeMap<Span, Vec<(Span, crate::std_paths::Advice, Option<String>)>> =
            BTreeMap::new();
        for u in &tree.uses {
            if table.is_some_and(|t| t.contains_key(u.local_name())) {
                continue;
            }
            failed.push((*file, u.local_name().to_string(), u.span));
            diags.retain(|(f, d)| {
                !(f == file && d.span == u.span && d.code == Some(crate::ty::Code::UnusedImport))
            });
            if let Some(advice) = crate::std_paths::advice(&u.path, true) {
                advised.entry(u.item).or_default().push((u.span, advice, u.alias.clone()));
            }
        }
        for (item, uses) in advised {
            let spans: Vec<Span> = uses.iter().map(|(span, ..)| *span).collect();
            diags.retain(|(f, d)| !(f == file && spans.contains(&d.span)));
            let mut messages: Vec<&str> = uses.iter().map(|(_, a, _)| a.message.as_str()).collect();
            messages.dedup();
            // each after the first without the words they share
            let mut message = messages[0].to_string();
            for more in &messages[1..] {
                message.push_str("; ");
                message.push_str(more.split_once("; ").map_or(more, |(_, rest)| rest));
            }
            // the item is rewritten only when all of it can be
            let all = tree.uses.iter().filter(|u| u.item == item).count() == uses.len();
            let imports: Option<Vec<String>> = uses
                .iter()
                .map(|(_, a, alias)| match (&a.import, alias) {
                    (Some(import), None) => Some(import.clone()),
                    _ => None,
                })
                .collect();
            let edits = match imports {
                Some(imports) if all => {
                    let lines: Vec<String> =
                        imports.into_iter().filter(|i| !i.is_empty()).collect();
                    vec![(item, lines.join("\n"))]
                }
                _ => Vec::new(),
            };
            let data = crate::ty::DiagData { edits, ..Default::default() };
            let span = if spans.len() == 1 { spans[0] } else { item };
            diags.push((
                *file,
                Diagnostic::error(span, message)
                    .with_code(crate::ty::Code::Foreign)
                    .with_data(data),
            ));
        }
    }
    failed
}

pub fn build_package(input: &PackageInput, env: &Env) -> PackageScope {
    // nothing left over from what this thread did before
    super::resolve::take_wanted();
    let mut diags: Vec<(FileId, Diagnostic)> = Vec::new();
    let mut types = BTreeMap::new();
    let mut values = BTreeMap::new();
    let mut own_arity = HashMap::new();
    let mut own_traits: BTreeMap<DefId, usize> = BTreeMap::new();
    // `struct Box<T: ?Sized>`: the type parameters a `dyn` type can stand in for
    let mut own_unsized: HashMap<DefId, Vec<u32>> = HashMap::new();
    let mut def_info = BTreeMap::new();
    let mut deprecated = BTreeMap::new();

    // 1. names
    for (file, tree) in &input.files {
        for d in &tree.diagnostics {
            diags.push((*file, d.clone()));
        }
        for (index, def) in tree.defs.iter().enumerate() {
            let id = DefId { file: *file, index: tree.def_index(index) };
            def_info.insert(id, DefInfo { name_span: def.name_span, doc: def.doc.clone() });
            if let Some(note) = &def.deprecated {
                deprecated.insert(id, note.clone());
            }
            if def.parent_impl.is_some() || def.parent_trait.is_some() {
                continue;
            }
            let table = match def.kind {
                DefKind::Struct(_) | DefKind::Enum(_) | DefKind::SchemaNewtype(_) => {
                    own_arity.insert(id, def.generics.len());
                    let unsized_params = maybe_unsized(&def.bounds, &def.generics);
                    if !unsized_params.is_empty() {
                        own_unsized.insert(id, unsized_params);
                    }
                    &mut types
                }
                DefKind::Trait(_) | DefKind::TypeAlias(_) | DefKind::Api(_) => &mut types,
                DefKind::Fn(_) | DefKind::Const(_) | DefKind::Static(_) => &mut values,
                DefKind::OpenApiImport(_) => continue,
            };
            if table.contains_key(&def.name) {
                diags.push((
                    *file,
                    Diagnostic::error(
                        def.name_span,
                        format!("`{}` is defined more than once in this package", def.name),
                    ),
                ));
            } else {
                table.insert(def.name.clone(), id);
                if matches!(def.kind, DefKind::Trait(_)) {
                    own_traits.insert(id, def.generics.len());
                }
            }
        }
    }

    // 2. imports
    let mut imports: BTreeMap<FileId, BTreeMap<String, Import>> = BTreeMap::new();
    for (file, tree) in &input.files {
        let table = imports.entry(*file).or_default();
        for def in &tree.defs {
            if let DefKind::OpenApiImport(o) = &def.kind
                && let Some(pkg_path) = input.openapi_imports.get(&(*file, def.name.clone()))
            {
                table.insert(
                    def.name.clone(),
                    Import { package: Some(pkg_path.clone()), ty: None, value: None, span: o.span },
                );
            }
        }
        for u in &tree.uses {
            let mut import = Import { span: u.span, ..Import::default() };
            // the project's own sources may name themselves as code that uses them does
            let own = if input.owner.is_empty() || input.names_project {
                env.self_name()
                    .filter(|n| u.path.first().is_some_and(|f| f == n) && !env.has_package(n))
            } else {
                None
            };
            let rooted = if own.is_none() {
                from_example_root(&input.path, &u.path, |p| env.has_package(p))
            } else {
                None
            };
            let (pkg, k) = if let Some(found) = rooted.clone() {
                found
            } else if own.is_some() {
                let rest = &u.path[1..];
                match env.package_prefix_len(rest) {
                    0 => (String::new(), 1),
                    k => (rest[..k].join("/"), k + 1),
                }
            } else {
                let k = env.package_prefix_len(&u.path);
                if k == 0 {
                    diags.push((
                        *file,
                        Diagnostic::error(u.span, format!("unknown package `{}`", u.path[0])),
                    ));
                    continue;
                }
                (u.path[..k].join("/"), k)
            };
            // an example is a program that uses the package; nothing imports it
            if let Some(example) = example_root(&pkg)
                && example_root(&input.path) != Some(example)
            {
                diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        format!(
                            "`{}` is the example `{}`, and an example cannot be imported; move what is \
                             shared to the package's `src/`",
                            u.path.join("::"),
                            &example[EXAMPLES.len() + 1..]
                        ),
                    ),
                ));
                continue;
            }
            let dev_ok = input.test_files.contains(file) || example_root(&input.path).is_some();
            if own.is_none() && rooted.is_none() && input.dev_roots.contains(&u.path[0]) && !dev_ok
            {
                diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        format!(
                            "package `{}` is a dev-dependency of this project, which only its examples, \
                             tests (`_test.ebe` files) and doc examples may use; move it to \
                             `[dependencies]` in ebe.toml to use it here",
                            u.path[0]
                        ),
                    ),
                ));
                continue;
            }
            if own.is_none()
                && rooted.is_none()
                && !input.dev_roots.contains(&u.path[0])
                && let Some(visible) = &input.visible_roots
                && !visible.contains(&u.path[0])
            {
                let (whose, manifest) = if input.owner.is_empty() {
                    ("this project".to_string(), "ebe.toml".to_string())
                } else {
                    (format!("`{}`", input.owner), "its ebe.toml".to_string())
                };
                // an example sees the package's own code as its users do, by the package's name
                let mut message = format!(
                    "package `{}` is not a dependency of {whose}; add it to `[dependencies]` in {manifest}",
                    u.path[0]
                );
                if let Some(name) = env.self_name()
                    && example_root(&input.path).is_some()
                {
                    message.push_str(&format!(
                        ", or, for the package's own code, name it as its users do: `use {name}::{}`",
                        u.path.join("::")
                    ));
                }
                diags.push((*file, Diagnostic::error(u.span, message)));
                continue;
            }
            // through its own name a package may import itself as a user does (`use lua;`,
            // `use lua::State;` inside lua), so code written for its users builds in it
            if pkg == input.path && own.is_none() {
                diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        "a package cannot import itself; its items are already in scope",
                    ),
                ));
                continue;
            }
            if let Some(program) = input.binaries.get(&pkg) {
                diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        format!(
                            "package `{}` is the program `{program}` (`[bin.{program}]` in ebe.toml), \
                             and a program cannot be imported; move what is shared to another package",
                            pkg.replace('/', "::")
                        ),
                    ),
                ));
                continue;
            }
            match env.cycle_through(&input.path, &pkg) {
                // a test's import that closes a cycle is reported there alone
                Some((cycle, true)) if input.test_files.contains(file) => diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        format!(
                            "import cycle: {cycle}; a test of `{}` cannot use a package that uses \
                             `{}`; test it from that package, or from a program",
                            input.path.replace('/', "::"),
                            input.path.replace('/', "::")
                        ),
                    ),
                )),
                Some((cycle, false)) => diags.push((
                    *file,
                    Diagnostic::error(
                        u.span,
                        format!(
                            "import cycle: {cycle}; packages cannot import each other, so move \
                             what they share into a package of its own"
                        ),
                    ),
                )),
                _ => {}
            }
            // the package itself, through its own name: its scope is the one being built, so
            // what it names comes from its definitions collected above
            if pkg == input.path {
                if k == u.path.len() {
                    import.package = Some(pkg);
                } else if k + 1 == u.path.len() {
                    let name = &u.path[k];
                    import.ty = types.get(name).copied();
                    import.value = values.get(name).copied();
                    if import.ty.is_none() && import.value.is_none() {
                        diags.push((
                            *file,
                            Diagnostic::error(
                                u.span,
                                format!("cannot find `{name}` in package `{}`", u.path[0]),
                            ),
                        ));
                        continue;
                    }
                } else {
                    diags.push((
                        *file,
                        Diagnostic::error(
                            u.span,
                            format!("cannot resolve `{}`", u.path.join("::")),
                        ),
                    ));
                    continue;
                }
                match table.entry(u.local_name().to_string()) {
                    std::collections::btree_map::Entry::Occupied(e) => diags.push((
                        *file,
                        Diagnostic::error(
                            u.span,
                            format!("`{}` is imported more than once", e.key()),
                        ),
                    )),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(import);
                    }
                }
                continue;
            }
            // every question about the other package goes through `env`, which notes it: the
            // cached scope of this package must be rebuilt when an answer changes
            if !env.has_scope(&pkg) {
                // the import that closes a cycle: the package has no scope yet, and what is
                // reached through it fails without a word (see `CUT_BY_CYCLE`)
                if k == u.path.len() {
                    import.package = Some(pkg);
                    table.insert(u.path[k - 1].clone(), import);
                } else if !env.in_cycle(&pkg) {
                    diags.push((
                        *file,
                        Diagnostic::error(
                            u.span,
                            format!("package `{}` is not available here", pkg.replace('/', "::")),
                        ),
                    ));
                }
                continue;
            }
            if k == u.path.len() {
                import.package = Some(pkg);
            } else if k + 1 == u.path.len() {
                let name = &u.path[k];
                let ty = env.named(&pkg, name, true);
                let value = env.named(&pkg, name, false);
                let visible = |id: DefId| env.is_pub(id);
                if ty.is_none() && value.is_none() {
                    diags.push((
                        *file,
                        Diagnostic::error(
                            u.span,
                            format!("cannot find `{name}` in package `{}`", pkg.replace('/', "::")),
                        ),
                    ));
                    continue;
                }
                import.ty = ty.filter(|id| visible(*id));
                import.value = value.filter(|id| visible(*id));
                if import.ty.is_none() && import.value.is_none() {
                    diags.push((
                        *file,
                        Diagnostic::error(
                            u.span,
                            format!("`{name}` is private to package `{}`", pkg.replace('/', "::")),
                        ),
                    ));
                    continue;
                }
            } else {
                diags.push((
                    *file,
                    Diagnostic::error(u.span, format!("cannot resolve `{}`", u.path.join("::"))),
                ));
                continue;
            }
            // An imported trait is used by every method called through it, which the
            // item tree cannot see: it only looked for the name.
            if import.ty.is_some_and(|id| env.trait_def(id).is_some()) {
                diags.retain(|(f, d)| {
                    !(f == file
                        && d.span == u.span
                        && d.code == Some(crate::ty::Code::UnusedImport))
                });
            }
            let local = u.local_name().to_string();
            match table.entry(local) {
                std::collections::btree_map::Entry::Occupied(e) => diags.push((
                    *file,
                    Diagnostic::error(u.span, format!("`{}` is imported more than once", e.key())),
                )),
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(import);
                }
            }
        }
    }

    let failed_imports = failed_imports(input, &imports, &mut diags);

    // Type aliases, as far as they can be without the constants an array length in one may
    // name: the types of constants may be aliases. They are worked out again, fully, once
    // the constants are known.
    let no_assoc_consts = AssocConsts::default();
    let early_aliases = {
        let mut cx = AliasCx {
            input,
            env,
            types: &types,
            values: &values,
            imports: &imports,
            own_arity: &own_arity,
            own_traits: &own_traits,
            own_unsized: &own_unsized,
            own_consts: None,
            assoc_consts: &no_assoc_consts,
            done: BTreeMap::new(),
            visiting: Vec::new(),
            diags: Vec::new(),
        };
        cx.define_all();
        cx.done
    };

    // The constants of impls, by the type each impl is for: `Vec3::ZERO`. Found before the
    // constants are worked out, since one may name another this way.
    let mut assoc_consts = AssocConsts::default();
    for (file, tree) in &input.files {
        let resolver = Resolver {
            env,
            pkg: &input.path,
            file: None,
            types: &types,
            values: &values,
            imports: imports.get(file),
            own_arity: Some(&own_arity),
            own_consts: None,
            own_traits: Some(&own_traits),
            own_trait_defs: None,
            own_unsized: Some(&own_unsized),
            own_assoc_consts: None,
            own_aliases: Some(&early_aliases),
        };
        for (index, def) in tree.defs.iter().enumerate() {
            let (DefKind::Const(_), Some(imp)) = (&def.kind, def.parent_impl) else { continue };
            if tree.impls[imp as usize].trait_ref.is_some() {
                continue;
            }
            let TypeRef::Path { segments, .. } = &tree.impls[imp as usize].target else { continue };
            // a type of another package, or none, is reported with the impl itself
            let Ok(adt) = resolver.resolve_type_path(segments) else { continue };
            let adt = resolver.alias_target(adt).map_or(adt, |(adt, _)| adt);
            if !own_arity.contains_key(&adt) {
                continue;
            }
            let id = DefId { file: *file, index: tree.def_index(index) };
            let table = assoc_consts.inherent.entry(adt).or_default();
            if let std::collections::btree_map::Entry::Vacant(slot) = table.entry(def.name.clone())
            {
                slot.insert(id);
            } else {
                diags.push((
                    *file,
                    Diagnostic::error(
                        def.name_span,
                        format!("constant `{}` is defined more than once", def.name),
                    ),
                ));
            }
        }
    }

    let (trait_consts, named_by_traits) = trait_consts::collect(input, &|file| Resolver {
        env,
        pkg: &input.path,
        file: None,
        types: &types,
        values: &values,
        imports: imports.get(&file),
        own_arity: Some(&own_arity),
        own_consts: None,
        own_traits: Some(&own_traits),
        own_trait_defs: None,
        own_unsized: Some(&own_unsized),
        own_assoc_consts: None,
        own_aliases: Some(&early_aliases),
    });
    assoc_consts.traits = named_by_traits;

    // 3. type definitions
    // Constants come before types: an array length may be one.
    let consts = {
        let mut cx = ConstCx {
            input,
            env,
            types: &types,
            values: &values,
            imports: &imports,
            own_arity: &own_arity,
            own_traits: &own_traits,
            assoc_consts: &assoc_consts,
            aliases: early_aliases.clone(),
            own_unsized: &own_unsized,
            trait_consts: &trait_consts,
            done: BTreeMap::new(),
            visiting: Vec::new(),
            diags: Vec::new(),
            pending: Vec::new(),
        };
        for (file, tree) in &input.files {
            for (index, def) in tree.defs.iter().enumerate() {
                if matches!(def.kind, DefKind::Const(_)) {
                    cx.define(DefId { file: *file, index: tree.def_index(index) });
                }
            }
        }
        for id in trait_consts.defaults.keys() {
            cx.define(*id);
        }
        diags.append(&mut cx.diags);
        (cx.done, cx.pending)
    };
    let (mut consts, pending_consts) = consts;

    let aliases = {
        let mut cx = AliasCx {
            input,
            env,
            types: &types,
            values: &values,
            imports: &imports,
            own_arity: &own_arity,
            own_traits: &own_traits,
            own_unsized: &own_unsized,
            own_consts: Some(&consts),
            assoc_consts: &assoc_consts,
            done: BTreeMap::new(),
            visiting: Vec::new(),
            diags: Vec::new(),
        };
        cx.define_all();
        diags.append(&mut cx.diags);
        cx.done
    };

    let mut adts: BTreeMap<DefId, AdtDef> = BTreeMap::new();
    for (file, tree) in &input.files {
        let resolver = Resolver {
            env,
            pkg: &input.path,
            file: None,
            types: &types,
            values: &values,
            imports: imports.get(file),
            own_arity: Some(&own_arity),
            own_consts: Some(&consts),
            own_traits: Some(&own_traits),
            own_trait_defs: None,
            own_unsized: Some(&own_unsized),
            own_assoc_consts: Some(&assoc_consts),
            own_aliases: Some(&aliases),
        };
        for (index, def) in tree.defs.iter().enumerate() {
            let id = DefId { file: *file, index: tree.def_index(index) };
            let mut local = Vec::new();
            let cx = TyCx::new(&def.generics, None);
            let resolve_fields = |fields: &[crate::item_tree::FieldDecl],
                                  rename_all: Option<&str>,
                                  local: &mut Vec<Diagnostic>| {
                let mut seen = BTreeSet::new();
                fields
                    .iter()
                    .map(|f| {
                        if !seen.insert(f.name.clone()) {
                            local.push(Diagnostic::error(
                                f.span,
                                format!("field `{}` is declared more than once", f.name),
                            ));
                        }
                        let wire_name = f.rename.clone().unwrap_or_else(|| match rename_all {
                            Some(case) => crate::schema_check::recase(&f.name, case),
                            None => f.name.clone(),
                        });
                        FieldDef {
                            name: f.name.clone(),
                            ty: resolver.resolve_type(&f.ty, &cx, local),
                            is_pub: f.is_pub,
                            doc: f.doc.clone(),
                            attrs: f.attrs.clone(),
                            constraints: ebe_openapi::ConstraintIr::default(),
                            wire_name,
                            deprecated: f.deprecated.clone(),
                            read_only: f.read_only,
                            write_only: f.write_only,
                            flatten: f.flatten,
                            skip: f.skip,
                            alias: f.alias.clone(),
                        }
                    })
                    .collect::<Vec<_>>()
            };
            if matches!(def.kind, DefKind::Struct(_) | DefKind::Enum(_) | DefKind::SchemaNewtype(_))
                && let Some(pred) =
                    def.bounds.iter().find(|p| p.bounds.iter().any(|b| !is_maybe_sized(b)))
            {
                local.push(Diagnostic::error(
                    pred.span,
                    "a struct or an enum cannot ask anything of its type parameters; put the \
                     bound on the functions and impls that need it",
                ));
            }
            let mut simd = false;
            let (kind, copy, reflect, type_attrs, schema_meta) = match &def.kind {
                DefKind::Struct(s) => {
                    let fields = resolve_fields(&s.fields, s.rename_all.as_deref(), &mut local);
                    if s.simd {
                        match simd_problem(&input.path, s, &fields, &def.generics) {
                            Some(problem) => local.push(Diagnostic::error(def.name_span, problem)),
                            None => simd = true,
                        }
                    }
                    let meta = if s.is_schema || s.strict || s.rename_all.is_some() {
                        Some(SchemaAdtMeta {
                            is_schema: s.is_schema,
                            is_newtype: false,
                            strict: s.strict,
                            rename_all: s.rename_all.clone(),
                            tagging: crate::item_tree::SchemaTagging::External,
                            constraints: ebe_openapi::ConstraintIr::default(),
                        })
                    } else {
                        None
                    };
                    (AdtKind::Struct(fields), s.copy, s.reflect, s.attrs.clone(), meta)
                }
                DefKind::Enum(e) => {
                    let mut seen = BTreeSet::new();
                    let variants = e
                        .variants
                        .iter()
                        .map(|v| {
                            if !seen.insert(v.name.clone()) {
                                local.push(Diagnostic::error(
                                    v.span,
                                    format!("variant `{}` is declared more than once", v.name),
                                ));
                            }
                            let wire_name =
                                v.rename.clone().unwrap_or_else(|| match e.rename_all.as_deref() {
                                    Some(case) => crate::schema_check::recase(&v.name, case),
                                    None => v.name.clone(),
                                });
                            VariantDef {
                                name: v.name.clone(),
                                kind: v.kind,
                                fields: resolve_fields(&v.fields, None, &mut local),
                                value: 0,
                                doc: v.doc.clone(),
                                attrs: v.attrs.clone(),
                                wire_name,
                                deprecated: v.deprecated.clone(),
                            }
                        })
                        .collect();
                    let variants = number_variants(variants, &e.variants, &resolver, &mut local);
                    let meta = if e.is_schema
                        || !matches!(e.tagging, crate::item_tree::SchemaTagging::External)
                        || e.rename_all.is_some()
                    {
                        Some(SchemaAdtMeta {
                            is_schema: e.is_schema,
                            is_newtype: false,
                            strict: false,
                            rename_all: e.rename_all.clone(),
                            tagging: e.tagging.clone(),
                            constraints: ebe_openapi::ConstraintIr::default(),
                        })
                    } else {
                        None
                    };
                    (AdtKind::Enum(variants), e.copy, e.reflect, e.attrs.clone(), meta)
                }
                DefKind::SchemaNewtype(sn) => {
                    let base_ty = resolver.resolve_type(&sn.base, &cx, &mut local);
                    let inner_field = FieldDef {
                        name: "value".to_string(),
                        ty: base_ty,
                        is_pub: false,
                        doc: None,
                        attrs: Vec::new(),
                        constraints: ebe_openapi::ConstraintIr::default(),
                        wire_name: "value".to_string(),
                        deprecated: None,
                        read_only: false,
                        write_only: false,
                        flatten: false,
                        skip: false,
                        alias: None,
                    };
                    let meta = Some(SchemaAdtMeta {
                        is_schema: true,
                        is_newtype: true,
                        strict: false,
                        rename_all: None,
                        tagging: crate::item_tree::SchemaTagging::External,
                        constraints: ebe_openapi::ConstraintIr::default(),
                    });
                    (AdtKind::Struct(vec![inner_field]), sn.copy, true, sn.attrs.clone(), meta)
                }
                _ => continue,
            };
            // a field of a type that may be a `dyn` type would have no size
            let unsized_params = own_unsized.get(&id);
            let decls: Vec<&crate::item_tree::FieldDecl> = match &def.kind {
                DefKind::Struct(s) => s.fields.iter().collect(),
                DefKind::Enum(e) => e.variants.iter().flat_map(|v| v.fields.iter()).collect(),
                _ => Vec::new(),
            };
            let resolved: Vec<&FieldDef> = match &kind {
                AdtKind::Struct(fields) => fields.iter().collect(),
                AdtKind::Enum(variants) => variants.iter().flat_map(|v| v.fields.iter()).collect(),
            };
            for (decl, field) in decls.iter().zip(resolved) {
                let mut held = &field.ty;
                while let Ty::Array(elem, _) = held {
                    held = elem;
                }
                if let Ty::Param(i) = held
                    && unsized_params.is_some_and(|u| u.contains(i))
                {
                    local.push(Diagnostic::error(
                        decl.span,
                        format!(
                            "`{}` may be a `dyn` type, which has no size of its own: a field holds \
                             it behind a pointer, as in `*{0}`",
                            def.generics[*i as usize]
                        ),
                    ));
                }
            }
            diags.extend(local.into_iter().map(|d| (*file, d)));
            if types.get(&def.name) != Some(&id) {
                continue; // duplicate definition, already reported
            }
            adts.insert(
                id,
                AdtDef {
                    id,
                    name: def.name.clone(),
                    generics: def.generics.clone(),
                    kind,
                    copy,
                    reflect,
                    is_pub: def.is_pub,
                    drop_fn: None,
                    hooks: Hooks::default(),
                    maybe_unsized: own_unsized.get(&id).cloned().unwrap_or_default(),
                    package: input.path.clone(),
                    doc: def.doc.clone(),
                    attrs: type_attrs,
                    simd,
                    beside_unchecked: tree.unchecked,
                    keep_order: matches!(&def.kind, DefKind::Struct(s) if s.keep_order),
                    tuple: matches!(&def.kind, DefKind::Struct(s) if s.tuple),
                    must_use: match &def.kind {
                        DefKind::Struct(s) => s.must_use.clone(),
                        DefKind::Enum(e) => e.must_use.clone(),
                        DefKind::SchemaNewtype(sn) => sn.must_use.clone(),
                        _ => None,
                    },
                    schema: schema_meta,
                },
            );
        }
    }

    // 3b. traits; their methods are added with the other functions
    let mut traits: BTreeMap<DefId, TraitDef> = BTreeMap::new();
    for (file, tree) in &input.files {
        for (index, def) in tree.defs.iter().enumerate() {
            let DefKind::Trait(decl) = &def.kind else { continue };
            let id = DefId { file: *file, index: tree.def_index(index) };
            if types.get(&def.name) != Some(&id) {
                continue; // duplicate definition, already reported
            }
            let mut later = |span: Span, what: &str| {
                diags.push((
                    *file,
                    Diagnostic::error(span, format!("{what} are not supported yet")),
                ));
            };
            if let Some(pred) = def.bounds.first() {
                later(pred.span, "bounds on the type parameters of a trait");
            }
            let mut generics = vec!["Self".to_string()];
            generics.extend(def.generics.iter().cloned());
            let resolver = Resolver {
                env,
                pkg: &input.path,
                file: None,
                types: &types,
                values: &values,
                imports: imports.get(file),
                own_arity: Some(&own_arity),
                own_consts: Some(&consts),
                own_traits: Some(&own_traits),
                own_trait_defs: None,
                own_unsized: Some(&own_unsized),
                own_assoc_consts: Some(&assoc_consts),
                own_aliases: Some(&aliases),
            };
            let cx = TyCx::new(&generics, Some(&Ty::Param(0)));
            let mut local = Vec::new();
            let mut supertraits = Vec::new();
            for sup in &decl.supertraits {
                if sup.maybe || !sup.assoc.is_empty() {
                    local.push(Diagnostic::error(sup.span, "expected the name of a trait"));
                    continue;
                }
                if let Some(tr) = resolver.resolve_trait_ref(sup, &cx, &mut local)
                    && !supertraits.contains(&tr)
                {
                    supertraits.push(tr);
                }
            }
            let mut assoc_types: Vec<String> = Vec::new();
            for (name, span) in &decl.assoc_types {
                if assoc_types.contains(name) || generics.contains(name) {
                    local.push(Diagnostic::error(
                        *span,
                        format!("`{name}` is declared more than once"),
                    ));
                } else {
                    assoc_types.push(name.clone());
                }
            }
            let mut consts: Vec<TraitConst> = Vec::new();
            let assoc: Vec<(String, Ty)> = assoc_types
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let trait_ref = TraitRef {
                        trait_id: id,
                        args: (1..generics.len() as u32).map(Ty::Param).collect(),
                    };
                    let proj = Proj { self_ty: Ty::Param(0), trait_ref, assoc: i as u32 };
                    (name.clone(), Ty::Proj(Box::new(proj)))
                })
                .collect();
            for (at, member) in tree.defs.iter().enumerate() {
                if member.parent_trait != Some(index as u32) {
                    continue;
                }
                let DefKind::Const(decl) = &member.kind else { continue };
                if consts.iter().any(|c| c.name == member.name) {
                    continue; // reported with the item tree
                }
                let cx = TyCx { assoc: &assoc, ..TyCx::new(&generics, Some(&Ty::Param(0))) };
                consts.push(TraitConst {
                    id: DefId { file: *file, index: tree.def_index(at) },
                    name: member.name.clone(),
                    ty: resolver.resolve_type(&decl.ty, &cx, &mut local),
                    has_default: decl.has_value,
                    default: decl.value.clone(),
                });
            }
            diags.extend(local.into_iter().map(|d| (*file, d)));
            traits.insert(
                id,
                TraitDef {
                    id,
                    name: def.name.clone(),
                    package: input.path.clone(),
                    is_pub: def.is_pub,
                    generics,
                    supertraits,
                    assoc_unsized: assoc_types
                        .iter()
                        .enumerate()
                        .filter(|(_, name)| decl.assoc_unsized.contains(name))
                        .map(|(i, _)| i as u32)
                        .collect(),
                    assoc_types,
                    methods: BTreeMap::new(),
                    method_order: Vec::new(),
                    consts,
                    doc: def.doc.clone(),
                },
            );
        }
    }
    // A trait that is its own supertrait, directly or through others, asks for itself. Only
    // traits of this package can form such a ring: the others were finished before it.
    let ring: Vec<DefId> = traits
        .keys()
        .copied()
        .filter(|start| {
            let mut seen = BTreeSet::new();
            let mut todo: Vec<DefId> =
                traits[start].supertraits.iter().map(|s| s.trait_id).collect();
            while let Some(id) = todo.pop() {
                if id == *start {
                    return true;
                }
                if seen.insert(id)
                    && let Some(tr) = traits.get(&id)
                {
                    todo.extend(tr.supertraits.iter().map(|s| s.trait_id));
                }
            }
            false
        })
        .collect();
    for id in ring {
        let span = def_info.get(&id).map_or((0, 0), |d| d.name_span);
        let name = traits[&id].name.clone();
        diags.push((
            id.file,
            Diagnostic::error(span, format!("trait `{name}` is its own supertrait")),
        ));
        if let Some(tr) = traits.get_mut(&id) {
            tr.supertraits.clear();
        }
    }

    // constants of struct, enum, tuple and array types, now that the types are known
    {
        let mut agg = AggCx {
            input,
            env,
            types: &types,
            values: &values,
            imports: &imports,
            own_arity: &own_arity,
            own_traits: &own_traits,
            assoc_consts: &assoc_consts,
            aliases: &aliases,
            adts: &adts,
            trait_consts: &trait_consts,
            consts: &mut consts,
            visiting: Vec::new(),
            diags: Vec::new(),
            self_of: None,
            needs_mir: false,
        };
        for id in &pending_consts {
            agg.define(*id);
        }
        diags.append(&mut agg.diags);
    }
    for sig in consts.values_mut() {
        if sig.eval_in_mir {
            sig.init = Some(Box::new(FnSig {
                is_const: true,
                ..value_fn(sig.id, &sig.name, sig.ty.clone(), &input.path, sig.is_pub)
            }));
        }
    }

    // 4. functions, methods and constants
    let mut impls: BTreeMap<ImplId, ImplDef> = BTreeMap::new();
    let mut impl_spans: BTreeMap<ImplId, Span> = BTreeMap::new();
    // Impls of the traits the compiler turns to, with the type each is for.
    let mut lang_impls: Vec<(ImplId, DefId, LangTrait)> = Vec::new();
    // The methods each trait declares. They are put into the traits afterwards: signatures
    // are resolved while the traits are looked at.
    let mut trait_methods: BTreeMap<DefId, (BTreeMap<String, DefId>, Vec<DefId>)> = BTreeMap::new();
    let mut fns: BTreeMap<DefId, FnSig> = BTreeMap::new();
    let mut statics: BTreeMap<DefId, StaticSig> = BTreeMap::new();
    let mut generic_const_updates: Vec<(DefId, Ty, FnSig)> = Vec::new();
    let mut methods: BTreeMap<DefId, BTreeMap<String, DefId>> = BTreeMap::new();
    let mut prim_methods: BTreeMap<String, BTreeMap<String, DefId>> = BTreeMap::new();
    for (file, tree) in &input.files {
        let resolver = Resolver {
            env,
            pkg: &input.path,
            file: None,
            types: &types,
            values: &values,
            imports: imports.get(file),
            own_arity: Some(&own_arity),
            own_consts: Some(&consts),
            own_traits: Some(&own_traits),
            own_trait_defs: Some(&traits),
            own_unsized: Some(&own_unsized),
            own_assoc_consts: Some(&assoc_consts),
            own_aliases: Some(&aliases),
        };
        // impl targets
        let mut impl_targets: Vec<Option<ImplTarget>> = Vec::new();
        let mut all_impl_bounds: Vec<Vec<Bound>> = Vec::new();
        // what each impl of a trait says the trait's associated types are, by name
        let mut all_impl_assoc: Vec<Vec<(String, Ty)>> = Vec::new();
        for (impl_index, imp) in tree.impls.iter().enumerate() {
            let mut local = Vec::new();
            let plain = TyCx::new(&imp.generics, None);
            let impl_bounds = resolver.resolve_bounds(&imp.bounds, &plain, &[], &mut local);
            let known = resolver.elaborate(&impl_bounds);
            let cx = TyCx { bounds: &known, ..plain };
            let ty = resolver.resolve_type(&imp.target, &cx, &mut local);
            all_impl_bounds.push(impl_bounds.clone());
            all_impl_assoc.push(Vec::new());
            if let Some(bound) = &imp.trait_ref {
                // `impl Trait for Type`: any package may write one, for any type with a head
                let cx = TyCx { self_ty: Some(&ty), ..cx };
                if !bound.assoc.is_empty() {
                    local.push(Diagnostic::error(
                        bound.span,
                        "an impl says what an associated type is in its body: `type Item = ..;`",
                    ));
                }
                let trait_ref = resolver.resolve_trait_ref(bound, &cx, &mut local);
                let head_ok = match &ty {
                    Ty::Error => false,
                    Ty::Param(_) => {
                        local.push(Diagnostic::error(
                            imp.header_span,
                            "a trait is implemented for one type at a time; an impl for every \
                             `T` at once is not supported",
                        ));
                        false
                    }
                    other if head_key(other).is_none() => {
                        local.push(Diagnostic::error(
                            imp.header_span,
                            "a trait can be implemented for a struct, an enum, a built-in type \
                             such as `i32` or `str`, or a `[T]`",
                        ));
                        false
                    }
                    _ => true,
                };
                let mut target = None;
                if let (Some(trait_ref), true) = (trait_ref, head_ok) {
                    let mut used = vec![false; imp.generics.len()];
                    let mut mark = |t: &Ty| {
                        if let Ty::Param(i) = t
                            && let Some(slot) = used.get_mut(*i as usize)
                        {
                            *slot = true;
                        }
                    };
                    ty.walk(&mut mark);
                    trait_ref.args.iter().for_each(|a| a.walk(&mut mark));
                    if let Some(unused) = used.iter().position(|u| !u) {
                        local.push(Diagnostic::error(
                            imp.header_span,
                            format!(
                                "type parameter `{}` does not appear in the type the impl is for",
                                imp.generics[unused]
                            ),
                        ));
                    } else if let Some(problem) = marker_impl_problem(
                        Marker::ALL
                            .into_iter()
                            .find(|m| resolver.core_type(m.name()) == Some(trait_ref.trait_id)),
                        imp,
                        whole_type(&ty, &adts, imp.generics.len()),
                    ) {
                        local.push(Diagnostic::error(imp.header_span, problem));
                    } else if let Some(lang) =
                        lang_trait(&resolver, trait_ref.trait_id).filter(|lang| {
                            !whole_type(&ty, &adts, imp.generics.len())
                                || (*lang == LangTrait::Drop && !impl_bounds.is_empty())
                        })
                    {
                        let name = lang.name();
                        let msg = if lang == LangTrait::Drop && !impl_bounds.is_empty() {
                            "`Drop` is implemented where the type is declared, for the type as a \
                             whole and without bounds, as in `impl<T> Drop for Pair<T>`: every \
                             value of the type must be droppable"
                                .to_string()
                        } else {
                            format!(
                                "`{name}` is implemented where the type is declared, for the type as \
                                 a whole, as in `impl<T> {name} for Pair<T>`: it changes what the \
                                 language itself does with the type"
                            )
                        };
                        local.push(Diagnostic::error(imp.header_span, msg));
                    } else {
                        let id = ImplId { file: *file, index: impl_index as u32 };
                        impl_spans.insert(id, imp.header_span);
                        if let (Some(lang), Ty::Adt(adt, _)) =
                            (lang_trait(&resolver, trait_ref.trait_id), &ty)
                        {
                            lang_impls.push((id, *adt, lang));
                        }
                        // the associated types the trait declares, each given once
                        let (trait_name, names, may_be_unsized) = resolver
                            .trait_info(trait_ref.trait_id)
                            .map(|t| {
                                (t.name.clone(), t.assoc_types.clone(), t.assoc_unsized.clone())
                            })
                            .unwrap_or_default();
                        let unsized_params = maybe_unsized(&imp.bounds, &imp.generics);
                        let mut given: Vec<(String, Ty)> = Vec::new();
                        for (name, value, span) in &imp.assoc_types {
                            if !names.contains(name) {
                                let hint =
                                    crate::ty::did_you_mean(name, names.iter().map(String::as_str));
                                local.push(Diagnostic::error(
                                    *span,
                                    format!("`{name}` is not an associated type of trait `{trait_name}`{hint}"),
                                ));
                            } else if given.iter().any(|(n, _)| n == name) {
                                local.push(Diagnostic::error(
                                    *span,
                                    format!("`{name}` is given more than once"),
                                ));
                            } else {
                                // a value of the type is held unless the trait says it may not be
                                let index =
                                    names.iter().position(|n| n == name).unwrap_or(0) as u32;
                                let value = match value {
                                    TypeRef::Dyn(bound) if may_be_unsized.contains(&index) => {
                                        resolver.resolve_dyn(bound, &cx, &mut local)
                                    }
                                    _ => resolver.resolve_type(value, &cx, &mut local),
                                };
                                let sizeless = matches!(&value, Ty::Dyn(_))
                                    || matches!(&value, Ty::Param(i) if unsized_params.contains(i));
                                if sizeless && !may_be_unsized.contains(&index) {
                                    local.push(Diagnostic::error(
                                        *span,
                                        format!(
                                            "`{name}` cannot be a type without a size of its own: \
                                             trait `{trait_name}` does not declare it `?Sized`"
                                        ),
                                    ));
                                }
                                given.push((name.clone(), value));
                            }
                        }
                        let missing: Vec<String> = names
                            .iter()
                            .filter(|n| !given.iter().any(|(g, _)| g == *n))
                            .map(|n| format!("`type {n} = ..;`"))
                            .collect();
                        if !missing.is_empty() {
                            local.push(Diagnostic::error(
                                imp.header_span,
                                format!(
                                    "the impl of `{trait_name}` is missing {}",
                                    missing.join(", ")
                                ),
                            ));
                        }
                        let assoc: Vec<(String, Ty)> = names
                            .iter()
                            .map(|n| {
                                let ty = given
                                    .iter()
                                    .find(|(g, _)| g == n)
                                    .map_or(Ty::Error, |(_, t)| t.clone());
                                (n.clone(), ty)
                            })
                            .collect();
                        impls.insert(
                            id,
                            ImplDef {
                                id,
                                package: input.path.clone(),
                                owner: input.owner.clone(),
                                generics: imp.generics.clone(),
                                bounds: impl_bounds,
                                trait_ref,
                                self_ty: ty.clone(),
                                assoc_types: assoc.iter().map(|(_, t)| t.clone()).collect(),
                                methods: BTreeMap::new(),
                                consts: BTreeMap::new(),
                                negative: imp.negative,
                            },
                        );
                        if let Some(slot) = all_impl_assoc.last_mut() {
                            *slot = assoc;
                        }
                        target = Some(ImplTarget::Trait(id, ty.clone()));
                    }
                }
                impl_targets.push(target);
                diags.extend(local.into_iter().map(|d| (*file, d)));
                continue;
            }
            let target = match &ty {
                Ty::Adt(id, args) if adts.contains_key(id) => {
                    let in_order = args.iter().enumerate().all(|(i, a)| *a == Ty::Param(i as u32));
                    if !in_order || args.len() != imp.generics.len() {
                        local.push(Diagnostic::error(
                            imp.span,
                            "an impl must use exactly the type's own generic parameters, in order \
                             (for example `impl<T> Vec<T>`); for methods of one instance, such as \
                             `Matrix<f64>`, declare a trait and implement it for that instance",
                        ));
                        None
                    } else {
                        Some(ImplTarget::Inherent(Some(*id), ty.clone()))
                    }
                }
                // the standard library gives built-in types their methods
                _ if input.path == CORE && prim_key(&ty).is_some() && imp.generics.is_empty() => {
                    Some(ImplTarget::Inherent(None, ty.clone()))
                }
                // and views their methods, for every element type: `impl<T> [T]`
                Ty::Slice(elem, _)
                    if input.path == CORE && imp.generics.len() == 1 && **elem == Ty::Param(0) =>
                {
                    Some(ImplTarget::Inherent(None, ty.clone()))
                }
                Ty::Error => None,
                _ => {
                    local.push(Diagnostic::error(
                        imp.span,
                        "impl blocks are only allowed for structs and enums defined in the same \
                         package; to give another type methods, write a trait and implement it \
                         for the type",
                    ));
                    None
                }
            };
            impl_targets.push(target);
            diags.extend(local.into_iter().map(|d| (*file, d)));
        }

        for (index, def) in tree.defs.iter().enumerate() {
            let id = DefId { file: *file, index: tree.def_index(index) };
            let mut local = Vec::new();
            if let DefKind::Fn(f) = &def.kind {
                let target = def.parent_impl.and_then(|i| impl_targets[i as usize].clone());
                if def.parent_impl.is_some() && target.is_none() {
                    continue; // broken impl, already reported
                }
                let trait_decl = def
                    .parent_trait
                    .map(|i| DefId { file: *file, index: tree.def_index(i as usize) });
                if trait_decl.is_some_and(|t| !traits.contains_key(&t)) {
                    continue; // a second trait of the same name, already reported
                }
                let mut generics: Vec<String> = match (def.parent_impl, trait_decl) {
                    (Some(i), _) => tree.impls[i as usize].generics.clone(),
                    (None, Some(t)) => traits[&t].generics.clone(),
                    (None, None) => Vec::new(),
                };
                let impl_arity = generics.len() as u32;
                let outer = if trait_decl.is_some() { "trait" } else { "impl" };
                for g in &def.generics {
                    if generics.contains(g) {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!("generic parameter `{g}` is already declared by the {outer}"),
                        ));
                    }
                    generics.push(g.clone());
                }
                let self_ty = match (&target, trait_decl) {
                    (Some(ImplTarget::Inherent(_, ty) | ImplTarget::Trait(_, ty)), _) => {
                        Some(ty.clone())
                    }
                    (None, Some(_)) => Some(Ty::Param(0)),
                    (None, None) => None,
                };
                // the associated types that can be named as they are: what the impl says they
                // are, or in a trait, whatever the impl for `Self` will say
                let assoc: Vec<(String, Ty)> = match (def.parent_impl, trait_decl) {
                    (Some(i), _) => all_impl_assoc[i as usize].clone(),
                    (None, Some(t)) => traits[&t]
                        .assoc_types
                        .iter()
                        .enumerate()
                        .map(|(i, name)| {
                            let proj = Proj {
                                self_ty: Ty::Param(0),
                                trait_ref: TraitRef {
                                    trait_id: t,
                                    args: (1..impl_arity).map(Ty::Param).collect(),
                                },
                                assoc: i as u32,
                            };
                            (name.clone(), Ty::Proj(Box::new(proj)))
                        })
                        .collect(),
                    (None, None) => Vec::new(),
                };
                let mut bounds: Vec<Bound> = def
                    .parent_impl
                    .map(|i| all_impl_bounds[i as usize].clone())
                    .unwrap_or_default();
                let own_bounds = bounds.len() as u32;
                // in a trait, `Self` implements the trait: that is what gives `Self::Item`
                // of a supertrait its meaning
                let mut in_scope = bounds.clone();
                if let Some(t) = trait_decl {
                    let args = (1..impl_arity).map(Ty::Param).collect();
                    let trait_ref = TraitRef { trait_id: t, args };
                    in_scope.insert(0, Bound { ty: Ty::Param(0), trait_ref, assoc_eq: Vec::new() });
                }
                let plain = TyCx {
                    generics: &generics,
                    self_ty: self_ty.as_ref(),
                    bounds: &[],
                    assoc: &assoc,
                    holes: false,
                    opaques: None,
                };
                for bound in resolver.resolve_bounds(&def.bounds, &plain, &in_scope, &mut local) {
                    if !bounds.contains(&bound) {
                        in_scope.push(bound.clone());
                        bounds.push(bound);
                    }
                }
                let known = resolver.elaborate(&in_scope);
                let cx = TyCx { bounds: &known, ..plain };
                let mut params = Vec::new();
                let mut param_mut = Vec::new();
                if let (Some(kind), Some(self_ty)) = (f.self_param, &self_ty) {
                    let ty = match kind {
                        SelfKind::Value => self_ty.clone(),
                        SelfKind::Ref => Ty::reference(self_ty.clone(), false),
                        SelfKind::RefMut => Ty::reference(self_ty.clone(), true),
                    };
                    params.push(("self".to_string(), ty));
                    param_mut.push(false);
                }
                for p in &f.params {
                    params.push((p.name.clone(), resolver.resolve_type(&p.ty, &cx, &mut local)));
                    param_mut.push(p.mutable);
                }
                let slots = OpaqueSlots {
                    def: id,
                    args: (0..generics.len() as u32).map(Ty::Param).collect(),
                    found: Default::default(),
                };
                let hiding = TyCx { opaques: Some(&slots), ..cx };
                let mut ret = resolver.resolve_type(&f.ret, &hiding, &mut local);
                let mut opaques: Vec<Opaque> = Vec::new();
                // the bounds of one may hold further `impl`s, which join the end
                loop {
                    let next = slots.found.borrow().get(opaques.len()).cloned();
                    let Some((written, span)) = next else { break };
                    let index = opaques.len() as u32;
                    let subject =
                        Ty::Opaque(Box::new(OpaqueTy { def: id, index, args: slots.args.clone() }));
                    let bounds = written
                        .iter()
                        .filter_map(|b| resolver.resolve_bound(&subject, b, &hiding, &mut local))
                        .collect();
                    if index == 0
                        && (trait_decl.is_some() || matches!(&target, Some(ImplTarget::Trait(..))))
                    {
                        local.push(Diagnostic::error(
                            span,
                            "`impl Trait` cannot be the result of a method of a trait: declare an \
                             associated type (`type Output;`) and return that, or return a `Box<dyn Trait>`",
                        ));
                        ret = Ty::Error;
                    } else if index == 0 && !f.has_body {
                        local.push(Diagnostic::error(
                            span,
                            "`impl Trait` needs a body to take the type from: name the type",
                        ));
                        ret = Ty::Error;
                    }
                    opaques.push(Opaque { bounds, hidden: Hidden::Unknown });
                }
                if ret.is_error() {
                    opaques.clear();
                }
                let is_extern = f.extern_abi.is_some();
                if is_extern {
                    if !generics.is_empty() {
                        local.push(Diagnostic::error(
                            def.name_span,
                            "extern functions cannot be generic",
                        ));
                    }
                    let reason = |problem: String| {
                        if problem.is_empty() { problem } else { format!(": {problem}") }
                    };
                    for (name, ty) in &params {
                        if let Some(problem) =
                            extern_ty_problem(ty, true, &adts, env, &mut BTreeSet::new())
                        {
                            local.push(Diagnostic::error(
                                def.name_span,
                                format!(
                                    "parameter `{name}` of extern function `{}` must be a number, \
                                     `bool`, pointer, reference or `#[copy]` struct of such types{}",
                                    def.name,
                                    reason(problem)
                                ),
                            ));
                        }
                    }
                    if !matches!(ret, Ty::Unit | Ty::Never)
                        && let Some(problem) =
                            extern_ty_problem(&ret, true, &adts, env, &mut BTreeSet::new())
                    {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!(
                                "extern function `{}` must return a number, `bool`, pointer, \
                                 `#[copy]` struct of such types or nothing{}",
                                def.name,
                                reason(problem)
                            ),
                        ));
                    }
                } else if !f.has_body && trait_decl.is_none() {
                    local.push(Diagnostic::error(
                        def.name_span,
                        format!("function `{}` has no body", def.name),
                    ));
                }
                if f.test.is_some() {
                    let result = env.core_type("Result").or_else(|| types.get("Result").copied());
                    let ret_ok = match &ret {
                        Ty::Unit => true,
                        Ty::Adt(adt, args) => {
                            Some(*adt) == result && args.first() == Some(&Ty::Unit)
                        }
                        _ => false,
                    };
                    // nothing, or the test's own `&mut Test`
                    let test = env.core_package_type(TESTING, "Test");
                    let params_ok = match params.as_slice() {
                        [] => true,
                        [(_, Ty::Ref(inner, true))] => {
                            matches!(&**inner, Ty::Adt(id, _) if Some(*id) == test)
                        }
                        _ => false,
                    };
                    if !params_ok || !generics.is_empty() || !ret_ok {
                        local.push(Diagnostic::error(
                            def.name_span,
                            "a test must take nothing or `t: &mut testing::Test`, and return `()` \
                             or `Result<(), E>`",
                        ));
                    }
                    if f.track_caller {
                        local.push(Diagnostic::error(
                            def.name_span,
                            "a test is not called from code, so it cannot be `#[track_caller]`",
                        ));
                    }
                }
                if let Some(export) = &f.export {
                    let param_tys: Vec<Ty> = params.iter().map(|p| p.1.clone()).collect();
                    if !generics.is_empty() {
                        local.push(Diagnostic::error(
                            def.name_span,
                            "an `#[export]` function cannot be generic",
                        ));
                    } else if !super::extern_abi::exportable(&param_tys, &ret, &adts, env) {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!(
                                "`{export}` is exported for C, and {}",
                                super::extern_abi::EXPORTED_LOWER
                            ),
                        ));
                    } else if f.track_caller {
                        local.push(Diagnostic::error(def.name_span, "an `#[export]` function is called from C, so it cannot be `#[track_caller]`"));
                    } else if export.is_empty()
                        || !export.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        || export.as_bytes()[0].is_ascii_digit()
                    {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!("`{export}` is not a name C can have"),
                        ));
                    }
                }
                // `?Sized` type parameters, of the impl and of the function itself
                let mut unsized_params: Vec<u32> = def
                    .parent_impl
                    .map(|i| maybe_unsized(&tree.impls[i as usize].bounds, &generics))
                    .unwrap_or_default();
                unsized_params.extend(maybe_unsized(&def.bounds, &generics));
                // the `Self` of a trait can be the trait's own `dyn` type
                if trait_decl.is_some() {
                    unsized_params.push(0);
                }
                unsized_params.sort_unstable();
                unsized_params.dedup();
                for (name, ty) in
                    params.iter().map(|p| (p.0.as_str(), &p.1)).chain([("the result", &ret)])
                {
                    // a method of a trait that takes or gives `Self` is simply not one a
                    // `dyn` value has
                    if let Ty::Param(i) = ty
                        && unsized_params.contains(i)
                        && trait_decl.is_none()
                    {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!(
                                "`{}` may be a `dyn` type, which has no size of its own: {} has to \
                                 be behind a pointer, as in `&{0}`",
                                generics[*i as usize],
                                if name == "the result" {
                                    name.to_string()
                                } else {
                                    format!("`{name}`")
                                },
                            ),
                        ));
                    }
                }
                let has_proj = params.iter().map(|p| &p.1).chain([&ret]).any(Ty::has_proj)
                    || opaques.iter().flat_map(|o| &o.bounds).any(|b| !b.assoc_eq.is_empty())
                    || bounds.iter().any(|b| {
                        b.ty.has_proj()
                            || b.trait_ref.args.iter().any(Ty::has_proj)
                            || !b.assoc_eq.is_empty()
                    });
                if f.points_into_self && (!is_core_package(&input.path) || self_ty.is_none()) {
                    local.push(Diagnostic::error(
                        def.name_span,
                        "`#[points_into_self]` is for methods of the core library",
                    ));
                }
                if f.memory.is_some() && !is_core_package(&input.path) {
                    local.push(Diagnostic::error(
                        def.name_span,
                        "`#[frees_argument]`, `#[empties_self]` and `#[reserves_room]` are for the core library",
                    ));
                }
                if f.builtin.is_some() && !is_core_package(&input.path) {
                    local.push(Diagnostic::error(
                        def.name_span,
                        "`#[builtin]` is for the math declarations of the core library",
                    ));
                }
                let sig = FnSig {
                    id,
                    name: def.name.clone(),
                    generics,
                    params,
                    param_mut,
                    ret,
                    self_kind: if self_ty.is_some() { f.self_param } else { None },
                    unchecked: f.unchecked,
                    is_const: f.is_const,
                    is_extern,
                    variadic: f.variadic,
                    link_lib: f.link_lib.clone(),
                    link_name: f.link_name.clone(),
                    builtin: f.builtin.clone(),
                    export: f.export.clone(),
                    has_body: f.has_body,
                    is_pub: def.is_pub,
                    parent: match &target {
                        Some(ImplTarget::Inherent(adt, _)) => *adt,
                        _ => None,
                    },
                    prim_self: match &target {
                        Some(ImplTarget::Inherent(None, prim)) => Some(prim.clone()),
                        _ => None,
                    },
                    test: f.test.clone(),
                    track_caller: f.track_caller,
                    must_use: f.must_use.clone(),
                    inline: f.inline,
                    cold: f.cold,
                    optimize: f.optimize,
                    points_into_self: f.points_into_self,
                    memory: f.memory,
                    package: input.path.clone(),
                    impl_arity,
                    self_ty,
                    trait_decl,
                    trait_impl: match &target {
                        Some(ImplTarget::Trait(id, _)) => Some(*id),
                        _ => None,
                    },
                    has_proj,
                    maybe_unsized: unsized_params,
                    opaques,
                    bounds,
                    own_bounds,
                };
                if let Some(t) = trait_decl {
                    let (table, order) = trait_methods.entry(t).or_default();
                    if table.insert(def.name.clone(), id).is_some() {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!("method `{}` is declared more than once", def.name),
                        ));
                    } else {
                        order.push(id);
                    }
                }
                if let Some(ImplTarget::Trait(impl_id, _)) = &target
                    && let Some(imp) = impls.get_mut(impl_id)
                    && imp.methods.insert(def.name.clone(), id).is_some()
                {
                    local.push(Diagnostic::error(
                        def.name_span,
                        format!("method `{}` is defined more than once", def.name),
                    ));
                }
                if let Some(ImplTarget::Inherent(None, prim)) = &target {
                    let table = prim_methods
                        .entry(inherent_key(prim).unwrap_or("").to_string())
                        .or_default();
                    if table.insert(def.name.clone(), id).is_some() {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!("method `{}` is defined more than once", def.name),
                        ));
                    }
                }
                if let Some(ImplTarget::Inherent(Some(adt_id), _)) = &target {
                    let table = methods.entry(*adt_id).or_default();
                    if table.contains_key(&def.name) {
                        local.push(Diagnostic::error(
                            def.name_span,
                            format!("method `{}` is defined more than once", def.name),
                        ));
                    } else {
                        table.insert(def.name.clone(), id);
                        // What used to be asked of a type by the name of a method is now
                        // an impl of a trait. A method that looks like the old form is
                        // most likely meant as one.
                        let adt = adts.get(adt_id);
                        let name = adt.map_or("Type", |a| a.name.as_str());
                        let own = adt.map_or(0, |a| a.generics.len());
                        let whole = if own == 0 {
                            name.to_string()
                        } else {
                            let params = adt.map_or(String::new(), |a| a.generics.join(", "));
                            format!("<{params}> .. for {name}<{params}>")
                        };
                        let whole = if own == 0 { format!("for {whole}") } else { whole };
                        let plain = sig.params.len() == 1 && sig.generics.len() == own;
                        let old = match (def.name.as_str(), sig.self_kind) {
                            ("drop", _) => {
                                Some(("a destructor", "Drop", "fn drop(&mut self) { .. }"))
                            }
                            ("clone", Some(SelfKind::Ref))
                                if plain && sig.self_ty.as_ref() == Some(&sig.ret) =>
                            {
                                Some((
                                    "what `.clone()` does",
                                    "Clone",
                                    "fn clone(&self) -> Self { .. }",
                                ))
                            }
                            ("as_str", Some(SelfKind::Ref)) if plain && sig.ret == Ty::Str => {
                                Some((
                                    "the `str` a type can be seen as",
                                    "AsStr",
                                    "fn as_str(&self) -> str { .. }",
                                ))
                            }
                            ("as_slice", Some(SelfKind::Ref))
                                if plain && matches!(sig.ret, Ty::Slice(_, false)) =>
                            {
                                Some((
                                    "the view a type can be indexed and looped over as",
                                    "AsSlice",
                                    "type Item = ..; fn as_slice(&self) -> [Item] { .. }",
                                ))
                            }
                            ("as_mut_slice", Some(SelfKind::RefMut))
                                if plain && matches!(sig.ret, Ty::Slice(_, true)) =>
                            {
                                Some((
                                    "the view a type can be changed in place through",
                                    "AsMutSlice",
                                    "type Item = ..; fn as_mut_slice(&mut self) -> [mut Item] { .. }",
                                ))
                            }
                            _ => None,
                        };
                        if let Some((what, tr, body)) = old {
                            let head = if own == 0 {
                                format!("impl {tr} {whole}")
                            } else {
                                format!(
                                    "impl{}",
                                    whole.replacen(" .. for", &format!(" {tr} for"), 1)
                                )
                            };
                            local.push(Diagnostic::error(
                                def.name_span,
                                format!(
                                    "{what} is given by an impl of `{tr}`: `{head} {{ {body} }}`"
                                ),
                            ));
                        }
                    }
                }
                fns.insert(id, sig);
            }
            if let DefKind::Const(decl) = &def.kind
                && !def.generics.is_empty()
            {
                let self_ty = def
                    .parent_impl
                    .and_then(|idx| impl_targets.get(idx as usize))
                    .and_then(|t| t.as_ref())
                    .map(|t| match t {
                        ImplTarget::Inherent(Some(_), _) => {
                            let imp = &tree.impls[def.parent_impl.unwrap() as usize];
                            resolver.resolve_type(
                                &imp.target,
                                &TyCx::new(&def.generics, None),
                                &mut Vec::new(),
                            )
                        }
                        ImplTarget::Trait(_, ty) => ty.clone(),
                        _ => Ty::Error,
                    });
                let ty = resolver.resolve_type(
                    &decl.ty,
                    &TyCx::new(&def.generics, self_ty.as_ref()),
                    &mut local,
                );
                let bounds: Vec<Bound> = def
                    .parent_impl
                    .and_then(|idx| all_impl_bounds.get(idx as usize))
                    .cloned()
                    .unwrap_or_default();
                let init = FnSig {
                    generics: def.generics.clone(),
                    is_const: true,
                    impl_arity: def.generics.len() as u32,
                    self_ty,
                    bounds,
                    ..value_fn(id, &def.name, ty.clone(), &input.path, def.is_pub)
                };
                generic_const_updates.push((id, ty, init));
            }
            if let DefKind::Static(decl) = &def.kind {
                let ty = resolver.resolve_type(&decl.ty, &TyCx::new(&[], None), &mut local);
                // the value is what a function without parameters returns
                let init = value_fn(id, &def.name, ty.clone(), &input.path, def.is_pub);
                fn is_pure_ro_ty(ty: &Ty) -> bool {
                    match ty {
                        Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Unit => {
                            true
                        }
                        Ty::Array(e, _) | Ty::Slice(e, false) => is_pure_ro_ty(e),
                        _ => false,
                    }
                }
                let const_promoted =
                    !decl.thread_local && decl.pure_const_init && is_pure_ro_ty(&ty);
                statics.insert(
                    id,
                    StaticSig {
                        id,
                        name: def.name.clone(),
                        ty,
                        is_pub: def.is_pub,
                        thread_local: decl.thread_local,
                        ty_span: decl.ty_span,
                        init,
                        const_promoted,
                    },
                );
            }
            diags.extend(local.into_iter().map(|d| (*file, d)));
        }
    }

    for (id, (methods, order)) in trait_methods {
        if let Some(tr) = traits.get_mut(&id) {
            tr.methods = methods;
            tr.method_order = order;
        }
    }
    // What a type gives the compiler in place of what it would do by itself.
    for (impl_id, adt_id, lang) in lang_impls {
        let method = impls.get(&impl_id).and_then(|imp| imp.methods.get(lang.method())).copied();
        let Some(adt) = adts.get_mut(&adt_id) else { continue };
        if adt.copy && matches!(lang, LangTrait::Clone | LangTrait::Drop) {
            let span = impl_spans.get(&impl_id).copied().unwrap_or((0, 0));
            let message = match lang {
                LangTrait::Drop => {
                    format!("`#[copy]` type `{}` cannot have a destructor", adt.name)
                }
                _ => format!(
                    "`#[copy]` type `{}` is cloned by copying it and cannot implement `Clone`",
                    adt.name
                ),
            };
            diags.push((impl_id.file, Diagnostic::error(span, message)));
            continue;
        }
        let slot = match lang {
            LangTrait::Eq => &mut adt.hooks.eq,
            LangTrait::Ord => &mut adt.hooks.cmp,
            LangTrait::Hash => &mut adt.hooks.hash,
            LangTrait::Fmt => &mut adt.hooks.fmt,
            LangTrait::Clone => &mut adt.hooks.clone,
            LangTrait::Drop => &mut adt.drop_fn,
            LangTrait::AsStr => &mut adt.hooks.as_str,
            LangTrait::AsSlice => &mut adt.hooks.as_slice,
            LangTrait::AsMutSlice => &mut adt.hooks.as_mut_slice,
        };
        if slot.is_none() {
            *slot = method;
        }
    }

    // A type's constants are named like its functions, `Type::NAME`, and kept with them.
    for (id, ty, init) in generic_const_updates {
        if let Some(sig) = consts.get_mut(&id) {
            sig.ty = ty;
            sig.eval_in_mir = true;
            sig.init = Some(Box::new(init));
        }
    }
    let finish =
        trait_consts::Finish { input, env, adts: &adts, traits: &traits, collected: &trait_consts };
    trait_consts::finish(&finish, &mut consts, &mut impls, &mut diags);
    for (adt, table) in &assoc_consts.inherent {
        let own = methods.entry(*adt).or_default();
        for (name, id) in table {
            if own.contains_key(name) {
                diags.push((
                    id.file,
                    Diagnostic::error(
                        def_info[id].name_span,
                        format!("`{name}` is defined more than once"),
                    ),
                ));
            } else {
                own.insert(name.clone(), *id);
            }
        }
    }

    // 5. `#[copy]` validation and infinitely sized types
    let is_copy_field = |ty: &Ty, adts: &BTreeMap<DefId, AdtDef>| -> bool {
        fn go(ty: &Ty, adts: &BTreeMap<DefId, AdtDef>, env: &Env) -> bool {
            match ty {
                Ty::Adt(id, args) => {
                    let declared = adts.get(id).map(|a| a.copy).or(env.adt(*id).map(|a| a.copy));
                    declared.unwrap_or(false) && args.iter().all(|a| go(a, adts, env))
                }
                Ty::Array(t, _) => go(t, adts, env),
                // A generic copy type is copy when its arguments are.
                Ty::Param(_) => true,
                _ => true,
            }
        }
        go(ty, adts, env)
    };
    for adt in adts.values() {
        let span = def_info.get(&adt.id).map_or((0, 0), |d| d.name_span);
        if adt.copy {
            let all_fields: Vec<&FieldDef> = match &adt.kind {
                AdtKind::Struct(f) => f.iter().collect(),
                AdtKind::Enum(v) => v.iter().flat_map(|v| v.fields.iter()).collect(),
            };
            for f in all_fields {
                if !is_copy_field(&f.ty, &adts) {
                    diags.push((
                        adt.id.file,
                        Diagnostic::error(
                            span,
                            format!(
                                "`#[copy]` type `{}` has a field that is not copy: `{}`",
                                adt.name, f.name
                            ),
                        ),
                    ));
                }
            }
        }
        if adt.reflect {
            let is_reflect =
                |id: DefId| adts.get(&id).map(|a| a.reflect).or(env.adt(id).map(|a| a.reflect));
            let has_reflect_skip = |attrs: &[MetaAttr]| {
                attrs.iter().any(|a| {
                    a.name == "reflect" && a.args.iter().any(|(k, v)| k == "skip" && v.is_empty())
                })
            };
            let check_fields: Vec<&FieldDef> = match &adt.kind {
                AdtKind::Struct(fields) => {
                    fields.iter().filter(|f| !has_reflect_skip(&f.attrs)).collect()
                }
                AdtKind::Enum(variants) => variants
                    .iter()
                    .filter(|v| !has_reflect_skip(&v.attrs))
                    .flat_map(|v| v.fields.iter().filter(|f| !has_reflect_skip(&f.attrs)))
                    .collect(),
            };
            for f in check_fields {
                // an array has no `Default`: what reads a document without the field would
                // only find out then
                if matches!(f.ty, Ty::Array(..))
                    && f.attrs.iter().any(|a| a.name == "default" && a.args.is_empty())
                {
                    diags.push((
                        adt.id.file,
                        Diagnostic::error(
                            span,
                            format!(
                                "field `{}` of `{}` is `#[default]`, but an array does not implement `Default`; \
                                 write the value in the attribute, or make the field an `Option`",
                                f.name, adt.name
                            ),
                        ),
                    ));
                }
                let Some(blocker) = reflect_blocker(&f.ty, &is_reflect) else { continue };
                let name = adts.get(&blocker).or(env.adt(blocker)).map_or("?", |a| a.name.as_str());
                // a type that is marked is only named for holding a `dyn` value
                let why = if is_reflect(blocker) == Some(true) {
                    format!(
                        "holds a `{name}` of a `dyn` value, whose type is only known when the program runs"
                    )
                } else {
                    format!("holds a `{name}`, which is not marked `#[reflect]`")
                };
                diags.push((
                    adt.id.file,
                    Diagnostic::error(
                        span,
                        format!(
                            "`#[reflect]` type `{}` has a field that cannot be described: `{}` {why}",
                            adt.name, f.name
                        ),
                    ),
                ));
            }
        }
        let mut seen = BTreeSet::new();
        if adt.all_fields().any(|f| stores_inline(&f.ty, adt.id, &adts, env, &mut seen, 0)) {
            diags.push((
                adt.id.file,
                Diagnostic::error(
                    span,
                    format!(
                        "type `{}` contains itself by value and would have infinite size; \
                         use a pointer or `Vec`",
                        adt.name
                    ),
                ),
            ));
        }
    }

    // a type that holds itself with a larger type argument each time. The field is left
    // without a type, so that what goes through the fields of the type comes to an end.
    for (id, variant, field) in expanding_fields(&adts) {
        let Some(adt) = adts.get_mut(&id) else { continue };
        let (place, slot) = match (&mut adt.kind, variant) {
            (AdtKind::Struct(fields), _) => {
                let Some(f) = fields.get_mut(field) else { continue };
                (format!("field `{}`", f.name), &mut f.ty)
            }
            (AdtKind::Enum(variants), Some(v)) => {
                let Some(variant) = variants.get_mut(v) else { continue };
                let place = format!("variant `{}`", variant.name);
                let Some(f) = variant.fields.get_mut(field) else { continue };
                (place, &mut f.ty)
            }
            (AdtKind::Enum(_), None) => continue,
        };
        *slot = Ty::Error;
        diags.push((
            id.file,
            Diagnostic::error(
                def_info.get(&id).map_or((0, 0), |d| d.name_span),
                format!(
                    "type `{}` holds itself with a larger type argument each time, in {place}: \
                     such a type has no end; pass its type parameters on as they are",
                    adt.name
                ),
            ),
        ));
    }

    // Resolve & validate schema constraints on `schema` newtypes, struct fields, and enum fields.
    for (file, tree) in &input.files {
        for (index, def) in tree.defs.iter().enumerate() {
            let id = DefId { file: *file, index: tree.def_index(index) };
            let mut local = Vec::new();
            match &def.kind {
                DefKind::SchemaNewtype(sn) => {
                    if let Some(adt) = adts.get(&id).cloned()
                        && let Some(base_ty) = adt.schema_newtype_inner()
                    {
                        let compiled = crate::schema_check::check_constraints(
                            base_ty,
                            &sn.constraints,
                            env,
                            &adts,
                            &mut local,
                        );
                        let auto_copy = adt.copy || is_copy_field(base_ty, &adts);
                        if let Some(slot) = adts.get_mut(&id) {
                            slot.copy = auto_copy;
                            if let Some(meta) = slot.schema.as_mut() {
                                meta.constraints = compiled;
                            }
                        }
                    }
                }
                DefKind::Struct(s) if s.is_schema => {
                    if let Some(adt) = adts.get(&id).cloned()
                        && let AdtKind::Struct(fields) = &adt.kind
                    {
                        let mut compiled_fields = Vec::with_capacity(fields.len());
                        for (decl, fdef) in s.fields.iter().zip(fields.iter()) {
                            compiled_fields.push(crate::schema_check::check_constraints(
                                &fdef.ty,
                                &decl.constraints,
                                env,
                                &adts,
                                &mut local,
                            ));
                        }
                        if let Some(slot) = adts.get_mut(&id)
                            && let AdtKind::Struct(sfields) = &mut slot.kind
                        {
                            for (f, c) in sfields.iter_mut().zip(compiled_fields) {
                                f.constraints = c;
                            }
                        }
                    }
                }
                DefKind::Enum(e) if e.is_schema => {
                    if let Some(adt) = adts.get(&id).cloned()
                        && let AdtKind::Enum(variants) = &adt.kind
                    {
                        let mut compiled_all = Vec::with_capacity(variants.len());
                        for (vdecl, vdef) in e.variants.iter().zip(variants.iter()) {
                            let mut vc = Vec::with_capacity(vdef.fields.len());
                            for (fdecl, fdef) in vdecl.fields.iter().zip(vdef.fields.iter()) {
                                vc.push(crate::schema_check::check_constraints(
                                    &fdef.ty,
                                    &fdecl.constraints,
                                    env,
                                    &adts,
                                    &mut local,
                                ));
                            }
                            compiled_all.push(vc);
                        }
                        if let Some(slot) = adts.get_mut(&id)
                            && let AdtKind::Enum(svariants) = &mut slot.kind
                        {
                            for (v, vc) in svariants.iter_mut().zip(compiled_all) {
                                for (f, c) in v.fields.iter_mut().zip(vc) {
                                    f.constraints = c;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            diags.extend(local.into_iter().map(|d| (*file, d)));
        }
    }
    for adt in adts.values() {
        if adt.schema.as_ref().is_some_and(|m| m.is_schema) {
            let span = def_info.get(&adt.id).map_or((0, 0), |d| d.name_span);
            let mut local = Vec::new();
            crate::schema_check::check_schema_adt(adt, span, env, &adts, &mut local);
            diags.extend(local.into_iter().map(|d| (adt.id.file, d)));
        }
    }

    // Resolve and validate `api` contract declarations.
    let mut apis: BTreeMap<DefId, ApiDef> = BTreeMap::new();
    for (file, tree) in &input.files {
        let resolver = Resolver {
            env,
            pkg: &input.path,
            file: None,
            types: &types,
            values: &values,
            imports: imports.get(file),
            own_arity: Some(&own_arity),
            own_consts: Some(&consts),
            own_traits: Some(&own_traits),
            own_trait_defs: Some(&traits),
            own_unsized: Some(&own_unsized),
            own_assoc_consts: Some(&assoc_consts),
            own_aliases: Some(&aliases),
        };
        for (index, def) in tree.defs.iter().enumerate() {
            let DefKind::Api(api_decl) = &def.kind else { continue };
            let id = DefId { file: *file, index: tree.def_index(index) };
            if types.get(&def.name) != Some(&id) {
                continue;
            }
            let mut local = Vec::new();
            let api_def = crate::schema_check::check_and_build_api(
                def,
                api_decl,
                id,
                &input.path,
                &resolver,
                env,
                &adts,
                &mut local,
            );
            diags.extend(local.into_iter().map(|d| (*file, d)));
            apis.insert(id, api_def);
        }
    }
    // Verify `#[conforms_to(...)]` after all APIs in the package are resolved.
    for api_def in apis.values() {
        if api_def.conforms_to.is_some() {
            let span = def_info.get(&api_def.id).map_or((0, 0), |d| d.name_span);
            let mut local = Vec::new();
            crate::schema_check::check_conforms_to(api_def, span, env, &adts, &apis, &mut local);
            diags.extend(local.into_iter().map(|d| (api_def.id.file, d)));
        }
    }

    let own_file = |id: &DefId| input.files.iter().any(|(file, _)| *file == id.file);
    let wanted = super::resolve::take_wanted().into_iter().filter(own_file).collect();
    let mut scope = PackageScope {
        failed_imports,
        wanted,
        path: input.path.clone(),
        files: input.files.iter().map(|f| f.0).collect(),
        types,
        values,
        adts,
        fns,
        consts,
        statics,
        aliases,
        apis,
        methods,
        prim_methods,
        imports,
        owner: input.owner.clone(),
        traits,
        impls,
        impl_spans,
        def_info,
        deprecated,
        def_keys: input.files.iter().map(|(file, tree)| (*file, tree.keys.clone())).collect(),
        test_files: input.test_files.clone(),
        features: input.features.clone(),
        diagnostics: diags
            .into_iter()
            .filter(|(_, d)| d.message != crate::ty::CUT_BY_CYCLE)
            .collect(),
        interface_hash: [0; 32],
        meta_hash: [0; 32],
        impls_hash: [0; 32],
    };
    scope.interface_hash = interface_hash(&scope);
    scope.meta_hash = meta_hash(&scope);
    scope.impls_hash = impls_hash(&scope);
    scope
}

/// Why a struct cannot be `#[simd]`, if it cannot: it must be of the core library, copy, not
/// generic, and made of four fields of one of `f32`, `i32` and `u32`.
fn simd_problem(
    package: &str,
    decl: &crate::item_tree::StructDecl,
    fields: &[FieldDef],
    generics: &[String],
) -> Option<&'static str> {
    if !is_core_package(package) {
        return Some(
            "`#[simd]` is for the types of the core library; use `core::simd` or `core::math3d`",
        );
    }
    if !decl.copy || !generics.is_empty() {
        return Some("a `#[simd]` struct is `#[copy]` and has no type parameters");
    }
    let lane = fields.first().map(|f| &f.ty);
    let lanes_ok = fields.len() == 4
        && fields.iter().all(|f| Some(&f.ty) == lane)
        && matches!(
            lane,
            Some(
                Ty::Float(crate::ty::FloatTy::F32)
                    | Ty::Int(crate::ty::IntTy::I32 | crate::ty::IntTy::U32)
            )
        );
    if !lanes_ok {
        return Some("a `#[simd]` struct has four fields of one type: `f32`, `i32` or `u32`");
    }
    None
}

/// `?Sized`: not a bound but the lifting of one, the rule that a type parameter stands for a
/// type with a size of its own.
pub(super) fn is_maybe_sized(bound: &TraitBoundRef) -> bool {
    bound.maybe && bound.path.len() == 1 && bound.path[0] == "Sized"
}

/// The type parameters that a generic parameter list or a `where` clause marks `?Sized`.
pub(super) fn maybe_unsized(preds: &[WherePred], generics: &[String]) -> Vec<u32> {
    let mut out: Vec<u32> = preds
        .iter()
        .filter(|pred| pred.bounds.iter().any(is_maybe_sized))
        .filter_map(|pred| match &pred.subject {
            TypeRef::Path { segments, args, .. } if segments.len() == 1 && args.is_empty() => {
                generics.iter().position(|g| *g == segments[0]).map(|i| i as u32)
            }
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Which of the traits the compiler turns to a trait is, also while the core library that
/// declares them is the package being built.
fn lang_trait(resolver: &Resolver, trait_id: DefId) -> Option<LangTrait> {
    LangTrait::ALL.into_iter().find(|t| resolver.core_type(t.name()) == Some(trait_id))
}

/// What is wrong with the way an impl is written, as far as `Send` and `Sync` go: the two
/// are promises about a type as a whole that the compiler cannot check, and the only traits
/// a type can be said not to implement.
fn marker_impl_problem(marker: Option<Marker>, imp: &ImplBlock, whole: bool) -> Option<String> {
    let Some(marker) = marker else {
        if imp.negative {
            return Some(
                "only `Send`, `Sync` and `Plain` can be said not to hold for a type, as in \
                 `impl !Sync for Cell<T> {}`"
                    .to_string(),
            );
        }
        if imp.unchecked {
            return Some(
                "`unchecked impl` is for `Send`, `Sync` and `Plain`, which the compiler takes on trust; \
                 this impl is checked like any other, so remove `unchecked`"
                    .to_string(),
            );
        }
        return None;
    };
    let name = marker.name();
    if !whole {
        return Some(format!(
            "`{name}` is implemented where the type is declared, for the type as a whole, as in \
             `unchecked impl<T: {name}> {name} for Pair<T> {{}}`"
        ));
    }
    if imp.negative && imp.unchecked {
        return Some(format!("`impl !{name}` takes nothing on trust; remove `unchecked`"));
    }
    if imp.negative && !imp.bounds.is_empty() {
        return Some(format!(
            "`impl !{name}` is for the type whatever its type parameters are; remove the bounds"
        ));
    }
    if !imp.negative && !imp.unchecked {
        return Some(format!(
            "a type is `{name}` by itself when everything it is made of is; where that is not \
             enough, the compiler cannot check the claim: write `unchecked impl` to promise it"
        ));
    }
    None
}

/// Whether `ty` is a struct or an enum of the package being built with exactly its own
/// type parameters, in order: `Pair<A, B>` in `impl<A, B> .. for Pair<A, B>`.
fn whole_type(ty: &Ty, adts: &BTreeMap<DefId, AdtDef>, generics: usize) -> bool {
    match ty {
        Ty::Adt(id, args) => {
            adts.contains_key(id)
                && args.len() == generics
                && args.iter().enumerate().all(|(i, a)| *a == Ty::Param(i as u32))
        }
        _ => false,
    }
}

/// What an impl block gives methods to.
#[derive(Clone)]
enum ImplTarget {
    /// `impl Type`: a struct or an enum of this package, or a built-in type in `core`.
    Inherent(Option<DefId>, Ty),
    /// `impl Trait for Type`
    Trait(ImplId, Ty),
}

/// Why a type cannot appear in an `extern "C"` signature, or `None` when it can. The reason
/// is empty when the general rule says everything there is to say.
///
/// C receives scalars and structs of scalars. A struct has to be `#[copy]` (C keeps its own
/// copy and never runs a destructor), concrete, and non-empty (C has no portable empty
/// struct). Arrays are fine inside a struct but not on their own, where C would pass a
impl PackageScope {
    /// Records the types behind the `impl Trait`s of functions, which callers depend on as
    /// they do on the rest of a signature.
    pub fn set_hidden<'a>(
        &mut self,
        found: impl IntoIterator<Item = (&'a DefId, &'a Vec<Hidden>)>,
    ) {
        for (id, hidden) in found {
            if let Some(sig) = self.fns.get_mut(id) {
                sig.opaques
                    .iter_mut()
                    .zip(hidden)
                    .for_each(|(opaque, h)| opaque.hidden = h.clone());
            }
        }
        self.interface_hash = interface_hash(self);
    }
}

fn interface_hash(scope: &PackageScope) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let _ = postcard::to_io(
        &(
            &scope.path,
            &scope.types,
            &scope.values,
            &scope.adts,
            &scope.fns,
            &scope.consts,
            &scope.aliases,
            &scope.apis,
            &scope.methods,
            &scope.prim_methods,
            &scope.owner,
            &scope.traits,
            &scope.impls,
            &scope.test_files,
            &scope.features,
            &scope.deprecated,
        ),
        &mut hasher,
    );
    // Hash statics without `ty_span` so editing lines above a `static` does not churn
    // the package's interface hash.
    let _ = postcard::to_io(&scope.statics.len(), &mut hasher);
    for (id, sig) in &scope.statics {
        let _ = postcard::to_io(
            &(id, &sig.id, &sig.name, &sig.ty, sig.is_pub, sig.thread_local, &sig.init),
            &mut hasher,
        );
    }
    *hasher.finalize().as_bytes()
}

fn meta_hash(scope: &PackageScope) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let _ = postcard::to_io(&(&scope.path, &scope.imports, &scope.def_info), &mut hasher);
    *hasher.finalize().as_bytes()
}

fn impls_hash(scope: &PackageScope) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let _ = postcard::to_io(&(&scope.path, &scope.traits, &scope.impls), &mut hasher);
    *hasher.finalize().as_bytes()
}

/// The signature of the function without parameters that a constant or a static is worked
/// out by.
pub(super) fn value_fn(id: DefId, name: &str, ret: Ty, package: &str, is_pub: bool) -> FnSig {
    FnSig {
        id,
        name: name.to_string(),
        generics: Vec::new(),
        params: Vec::new(),
        param_mut: Vec::new(),
        ret,
        self_kind: None,
        unchecked: false,
        is_const: false,
        is_extern: false,
        variadic: false,
        link_lib: None,
        link_name: None,
        builtin: None,
        export: None,
        has_body: true,
        is_pub,
        parent: None,
        prim_self: None,
        test: None,
        track_caller: false,
        must_use: None,
        inline: None,
        cold: false,
        optimize: None,
        points_into_self: false,
        memory: None,
        package: package.to_string(),
        impl_arity: 0,
        self_ty: None,
        trait_decl: None,
        trait_impl: None,
        has_proj: false,
        maybe_unsized: Vec::new(),
        opaques: Vec::new(),
        bounds: Vec::new(),
        own_bounds: 0,
    }
}
