//! The constants of traits: what each impl gives, and what it takes from the trait's
//! defaults. Collected before any constant is worked out, since an array length may name
//! `Square::SIDES` wherever `Square` implements a trait that has it.

use super::build::value_fn;
use super::resolve::Resolver;
use super::*;

/// The `DefId` index of the constant an impl takes from a default. No definition is written
/// for it, so it is numbered apart from the definitions and closures.
const DEFAULT_CONST: u32 = 0x4000_0000;

/// The impls of this package, of traits that have constants.
#[derive(Default)]
pub(super) struct TraitConsts {
    pub impls: Vec<TraitImplConsts>,
    /// Each constant of an impl without type parameters, and the impl.
    pub of: BTreeMap<DefId, usize>,
    /// The constants such impls take from defaults.
    pub defaults: BTreeMap<DefId, DefaultConst>,
}

/// The constants of one impl of a trait that has no type parameters.
pub(super) struct TraitImplConsts {
    pub file: FileId,
    pub index: u32,
    pub trait_id: DefId,
    /// The type the impl is for, and the trait's arguments after it.
    pub targs: Vec<Ty>,
    /// The trait and its supertraits, whose constants `Self::NAME` may name.
    pub family: Vec<DefId>,
    /// The names the trait and its supertraits declare.
    pub declared: Vec<String>,
    /// The constants the impl has, written or taken from a default.
    pub consts: BTreeMap<String, DefId>,
}

/// The type a trait declares a constant with.
#[derive(Clone)]
pub(super) enum DeclaredTy {
    /// As written in a trait of this package: resolved in its file, with these parameters.
    Written { ty: TypeRef, generics: Vec<String> },
    /// Of a trait of another package, in terms of its parameters.
    Known(Ty),
}

#[derive(Clone)]
pub(super) struct DefaultConst {
    pub imp: usize,
    pub name: String,
    pub trait_id: DefId,
    pub trait_name: String,
    /// The type the impl is for, as messages show it.
    pub shown: String,
    pub ty: DeclaredTy,
    pub value: ConstExpr,
    pub is_pub: bool,
    /// The header of the impl, which problems of the value are reported at.
    pub at: Span,
}

/// What is known of a constant of a trait while its impls are collected.
struct Declared {
    id: DefId,
    has_default: bool,
    name: String,
    ty: DeclaredTy,
    value: Option<ConstExpr>,
}

/// A trait as the collection needs it.
struct Shape {
    name: String,
    is_pub: bool,
    consts: Vec<Declared>,
    supertraits: Vec<DefId>,
}

/// Whether an impl can work out `value` while compiling, and so take it as its own. What
/// calls a function or asks for the layout of `Self` is worked out for each use instead.
fn simple(value: &ConstExpr) -> bool {
    match value {
        ConstExpr::Lit(_) | ConstExpr::Path(_) => true,
        ConstExpr::Call { .. } | ConstExpr::SizeOf(_) | ConstExpr::AlignOf(_) => false,
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) | ConstExpr::Field(e, _) => {
            simple(e)
        }
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b)
        | ConstExpr::Index(a, b) => simple(a) && simple(b),
        ConstExpr::If { cond, then_br, else_br } => {
            simple(cond) && simple(then_br) && simple(else_br)
        }
        ConstExpr::Struct { fields, base, .. } => {
            fields.iter().all(|(_, e)| simple(e)) && base.as_deref().is_none_or(simple)
        }
        ConstExpr::Tuple(items) | ConstExpr::Array(items) => items.iter().all(simple),
    }
}

fn shape<'a>(
    input: &PackageInput,
    resolvers: &dyn Fn(FileId) -> Resolver<'a>,
    id: DefId,
) -> Option<Shape> {
    let resolver = resolvers(id.file);
    let Some(tree) = input.files.iter().find(|f| f.0 == id.file).map(|f| f.1) else {
        let tr = resolver.env.trait_def(id)?;
        let consts = tr.consts.iter().map(|c| Declared {
            id: c.id,
            has_default: c.has_default,
            name: c.name.clone(),
            ty: DeclaredTy::Known(c.ty.clone()),
            value: c.default.clone(),
        });
        return Some(Shape {
            name: tr.name.clone(),
            is_pub: tr.is_pub,
            consts: consts.collect(),
            supertraits: tr.supertraits.iter().map(|s| s.trait_id).collect(),
        });
    };
    let position = (0..tree.defs.len()).find(|i| tree.def_index(*i) == id.index)?;
    let def = &tree.defs[position];
    let DefKind::Trait(decl) = &def.kind else { return None };
    let mut generics = vec!["Self".to_string()];
    generics.extend(def.generics.iter().cloned());
    let consts =
        tree.defs.iter().enumerate().filter(|(_, d)| d.parent_trait == Some(position as u32));
    let consts = consts.filter_map(|(at, d)| {
        let DefKind::Const(c) = &d.kind else { return None };
        let ty = DeclaredTy::Written { ty: c.ty.clone(), generics: generics.clone() };
        let at = DefId { file: id.file, index: tree.def_index(at) };
        Some(Declared {
            id: at,
            has_default: c.has_value,
            name: d.name.clone(),
            ty,
            value: c.value.clone(),
        })
    });
    Some(Shape {
        name: def.name.clone(),
        is_pub: def.is_pub,
        consts: consts.collect(),
        supertraits: decl
            .supertraits
            .iter()
            .filter_map(|s| resolver.resolve_type_path(&s.path).ok())
            .collect(),
    })
}

/// `resolvers` gives the resolver of each file of the package.
pub(super) fn collect<'a>(
    input: &PackageInput,
    resolvers: &dyn Fn(FileId) -> Resolver<'a>,
) -> (TraitConsts, AssocTraitConsts) {
    let mut out = TraitConsts::default();
    let mut names = AssocTraitConsts::new();
    for (file, tree) in &input.files {
        let resolver = resolvers(*file);
        for (index, imp) in tree.impls.iter().enumerate() {
            let Some(bound) = &imp.trait_ref else { continue };
            if !imp.generics.is_empty() || imp.negative {
                continue;
            }
            let Ok(trait_id) = resolver.resolve_type_path(&bound.path) else { continue };
            let mut family = vec![trait_id];
            let mut at = 0;
            let mut shapes = Vec::new();
            while let Some(id) = family.get(at).copied() {
                at += 1;
                if let Some(shape) = shape(input, resolvers, id) {
                    family.extend(
                        shape
                            .supertraits
                            .iter()
                            .filter(|s| !family.contains(s))
                            .copied()
                            .collect::<Vec<_>>(),
                    );
                    shapes.push((id, shape));
                }
            }
            // a trait without constants, here or above, is of no interest
            if shapes.iter().all(|(_, s)| s.consts.is_empty()) {
                continue;
            }
            let Some((_, shape)) = shapes.iter().find(|(id, _)| *id == trait_id) else { continue };
            let mut unused = Vec::new();
            let self_ty = resolver.resolve_type(&imp.target, &TyCx::new(&[], None), &mut unused);
            let cx = TyCx::new(&[], Some(&self_ty));
            let mut targs = vec![self_ty.clone()];
            targs.extend(bound.args.iter().map(|a| resolver.resolve_type(a, &cx, &mut unused)));
            let at = out.impls.len();
            let mut consts = BTreeMap::new();
            for (position, def) in tree.defs.iter().enumerate() {
                if def.parent_impl == Some(index as u32) && matches!(def.kind, DefKind::Const(_)) {
                    let id = DefId { file: *file, index: tree.def_index(position) };
                    consts.entry(def.name.clone()).or_insert(id);
                    out.of.insert(id, at);
                }
            }
            for (ordinal, declared) in shape.consts.iter().enumerate() {
                let Some(value) = declared.value.clone().filter(simple) else { continue };
                if consts.contains_key(&declared.name) {
                    continue;
                }
                let id = DefId {
                    file: *file,
                    index: DEFAULT_CONST | ((index as u32) << 8) | ordinal as u32,
                };
                consts.insert(declared.name.clone(), id);
                out.of.insert(id, at);
                out.defaults.insert(
                    id,
                    DefaultConst {
                        imp: at,
                        name: declared.name.clone(),
                        trait_id,
                        trait_name: shape.name.clone(),
                        shown: match &imp.target {
                            TypeRef::Path { segments, .. } => segments.join("::"),
                            _ => resolver.env.display(&self_ty, &[]),
                        },
                        ty: declared.ty.clone(),
                        value,
                        is_pub: shape.is_pub,
                        at: imp.header_span,
                    },
                );
            }
            // only a type that is named without arguments can be told from its name
            if let Some(head) = head_key(&self_ty)
                && !matches!(&self_ty, Ty::Adt(_, args) if !args.is_empty())
                && head != HeadKey::Slice
            {
                let table = names.entry(head).or_default();
                for (name, id) in &consts {
                    table.entry(name.clone()).or_default().push((trait_id, *id));
                }
                // one whose default takes running code is named as the trait declares it,
                // which says that its value is not known where one is needed
                for declared in
                    shape.consts.iter().filter(|d| d.has_default && !consts.contains_key(&d.name))
                {
                    table.entry(declared.name.clone()).or_default().push((trait_id, declared.id));
                }
            }
            let declared =
                shapes.iter().flat_map(|(_, s)| s.consts.iter().map(|c| c.name.clone())).collect();
            out.impls.push(TraitImplConsts {
                file: *file,
                index: index as u32,
                trait_id,
                targs,
                family,
                declared,
                consts,
            });
        }
    }
    (out, names)
}

impl TraitConsts {
    /// The constant `Self::name` in the impl `at`: its own, or one of an impl of a
    /// supertrait for the same type.
    pub fn self_const(&self, env: &Env, viewer: &str, at: usize, name: &str) -> Option<DefId> {
        let imp = &self.impls[at];
        if let Some(id) = imp.consts.get(name) {
            return Some(*id);
        }
        let above = |other: &&TraitImplConsts| {
            imp.family.contains(&other.trait_id) && other.targs.first() == imp.targs.first()
        };
        if let Some(id) = self.impls.iter().filter(above).find_map(|other| other.consts.get(name)) {
            return Some(*id);
        }
        let self_ty = imp.targs.first()?;
        let head = head_key(self_ty)?;
        imp.family.iter().find_map(|tr| {
            env.impls_for(*tr, &head, viewer)
                .into_iter()
                .filter(|i| i.self_ty == *self_ty)
                .find_map(|i| i.consts.get(name))
                .copied()
        })
    }

    /// [Self::self_const], with what to report when there is none: nothing when a trait
    /// declares the constant, since the impl is then reported as missing it.
    pub fn named(&self, env: &Env, viewer: &str, at: usize, name: &str) -> Result<DefId, String> {
        self.self_const(env, viewer, at, name).ok_or_else(|| {
            if self.impls[at].declared.iter().any(|declared| declared == name) {
                String::new()
            } else {
                format!("cannot find constant `Self::{name}`")
            }
        })
    }

    /// The impl without type parameters that is written at `index` in `file`.
    pub fn at(&self, file: FileId, index: u32) -> Option<&TraitImplConsts> {
        self.impls.iter().find(|i| i.file == file && i.index == index)
    }
}

/// What is known once traits and impls are resolved.
pub(super) struct Finish<'a> {
    pub input: &'a PackageInput<'a>,
    pub env: &'a Env,
    pub adts: &'a BTreeMap<DefId, AdtDef>,
    pub traits: &'a BTreeMap<DefId, TraitDef>,
    pub collected: &'a TraitConsts,
}

/// Give each constant a trait declares its signature, and each impl of a trait its
/// constants, and report what an impl gets wrong about them.
pub(super) fn finish(
    cx: &Finish,
    consts: &mut BTreeMap<DefId, ConstSig>,
    impls: &mut BTreeMap<ImplId, ImplDef>,
    diags: &mut Vec<(FileId, Diagnostic)>,
) {
    for tr in cx.traits.values() {
        for c in &tr.consts {
            consts.insert(c.id, declared_sig(cx, tr, c));
        }
    }
    // what an impl cannot work out while compiling, it leaves to each use
    let dropped: Vec<DefId> = cx
        .collected
        .defaults
        .keys()
        .copied()
        .filter(|id| consts.get(id).is_some_and(|c| c.eval_in_mir))
        .collect();
    for id in &dropped {
        consts.remove(id);
    }
    for (id, imp) in impls.iter_mut() {
        let Some(tr) = cx
            .traits
            .get(&imp.trait_ref.trait_id)
            .or_else(|| cx.env.trait_def(imp.trait_ref.trait_id))
        else {
            continue;
        };
        let Some(tree) = cx.input.files.iter().find(|f| f.0 == id.file).map(|f| f.1) else {
            continue;
        };
        let written: Vec<(DefId, &str, Span)> = tree
            .defs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.parent_impl == Some(id.index) && matches!(d.kind, DefKind::Const(_)))
            .map(|(at, d)| {
                (DefId { file: id.file, index: tree.def_index(at) }, d.name.as_str(), d.name_span)
            })
            .collect();
        let mut has: BTreeMap<String, DefId> = match cx.collected.at(id.file, id.index) {
            Some(collected) => collected.consts.clone(),
            None => BTreeMap::new(),
        };
        has.retain(|_, c| !dropped.contains(c));
        for (def, name, span) in written {
            if !tr.consts.iter().any(|c| c.name == name) {
                let hint = crate::ty::did_you_mean(name, tr.consts.iter().map(|c| c.name.as_str()));
                let message = format!("`{name}` is not a constant of trait `{}`{hint}", tr.name);
                diags.push((id.file, Diagnostic::error(span, message)));
                has.remove(name);
                continue;
            }
            has.entry(name.to_string()).or_insert(def);
        }
        let mut targs = vec![imp.self_ty.clone()];
        targs.extend(imp.trait_ref.args.iter().cloned());
        let mut missing = Vec::new();
        for declared in &tr.consts {
            let wanted = with_assoc(&declared.ty.subst(&targs), tr.id, &imp.assoc_types);
            let Some(def) = has.get(&declared.name).copied() else {
                if !declared.has_default && !imp.negative {
                    missing.push(format!(
                        "`const {}: {};`",
                        declared.name,
                        show(cx, &wanted, &imp.generics)
                    ));
                }
                continue;
            };
            let Some(sig) = consts.get_mut(&def) else { continue };
            sig.of_trait = Some(tr.id);
            if let Some(init) = sig.init.as_mut() {
                init.self_ty = Some(imp.self_ty.clone());
                init.trait_impl = Some(*id);
            }
            let given = sig.ty.clone();
            if given != wanted && !given.has_error() && !wanted.has_error() && !wanted.has_proj() {
                let span = tree.def(def.index).map_or((0, 0), |d| d.name_span);
                let message = format!(
                    "`{}` is a `{}` here, but trait `{}` declares it as a `{}`",
                    declared.name,
                    show(cx, &given, &imp.generics),
                    tr.name,
                    show(cx, &wanted, &imp.generics),
                );
                diags.push((id.file, Diagnostic::error(span, message)));
                sig.ty = wanted;
            }
        }
        if !missing.is_empty() {
            let span = tree.impls.get(id.index as usize).map_or((0, 0), |i| i.header_span);
            let message = format!("the impl of `{}` is missing {}", tr.name, missing.join(", "));
            diags.push((id.file, Diagnostic::error(span, message)));
        }
        imp.consts = has;
    }
}

/// The signature of a constant as its trait declares it: what `T::NAME` refers to, before
/// the type it is read for is known.
fn declared_sig(cx: &Finish, tr: &TraitDef, c: &TraitConst) -> ConstSig {
    let args = (1..tr.generics.len() as u32).map(Ty::Param).collect();
    let bound = Bound {
        ty: Ty::Param(0),
        trait_ref: TraitRef { trait_id: tr.id, args },
        assoc_eq: Vec::new(),
    };
    let init = c.has_default.then(|| {
        let mut init = value_fn(c.id, &c.name, c.ty.clone(), &cx.input.path, tr.is_pub);
        init.generics = tr.generics.clone();
        init.impl_arity = tr.generics.len() as u32;
        init.self_ty = Some(Ty::Param(0));
        init.trait_decl = Some(tr.id);
        init.has_proj = c.ty.has_proj();
        init.maybe_unsized = vec![0];
        init.bounds = vec![bound];
        Box::new(init)
    });
    ConstSig {
        id: c.id,
        name: c.name.clone(),
        ty: c.ty.clone(),
        value: None,
        is_pub: tr.is_pub,
        aggregate: None,
        eval_in_mir: c.has_default,
        init,
        generics: tr.generics.clone(),
        of_trait: Some(tr.id),
    }
}

/// `ty` with the associated types of the trait replaced by what the impl says they are.
fn with_assoc(ty: &Ty, trait_id: DefId, assoc: &[Ty]) -> Ty {
    match ty {
        Ty::Proj(p) if p.trait_ref.trait_id == trait_id => {
            assoc.get(p.assoc as usize).cloned().unwrap_or(Ty::Error)
        }
        other => other.map_parts(&mut |t| with_assoc(t, trait_id, assoc)),
    }
}

/// A type as a message shows it, also one of the package being built.
fn show(cx: &Finish, ty: &Ty, generics: &[String]) -> String {
    match ty {
        Ty::Adt(id, args) if cx.adts.contains_key(id) => {
            let name = cx.adts[id].name.clone();
            if args.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    args.iter().map(|a| show(cx, a, generics)).collect::<Vec<_>>().join(", ")
                )
            }
        }
        Ty::Array(elem, n) => format!("[{}; {n}]", show(cx, elem, generics)),
        other => cx.env.display(other, generics),
    }
}
