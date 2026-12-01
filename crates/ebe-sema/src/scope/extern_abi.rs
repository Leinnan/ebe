use super::*;

pub(super) fn extern_ty_problem(
    ty: &Ty,
    top_level: bool,
    adts: &BTreeMap<DefId, AdtDef>,
    env: &Env,
    visiting: &mut BTreeSet<DefId>,
) -> Option<String> {
    match ty {
        Ty::Error => None,
        _ if ty.is_fat_pointer() => {
            Some("a pointer to a `dyn` value is two words, which C has no type for".to_string())
        }
        Ty::FnPtr(params, ret) => {
            (!c_callable(params, ret, adts, env, visiting)).then(|| C_CALLABLE.to_string())
        }
        // C calls through the function pointers of a struct it is given the address of
        Ty::Ptr(inner) | Ty::Ref(inner, _) if top_level => {
            let Ty::Adt(id, args) = &**inner else { return None };
            let adt = adts.get(id).or_else(|| env.adt(*id))?;
            if !adt.generics.is_empty() || !args.is_empty() || !visiting.insert(*id) {
                return None;
            }
            let bad = adt.struct_fields().iter().find(|f| {
                matches!(&f.ty, Ty::FnPtr(params, ret) if !c_callable(params, ret, adts, env, visiting))
            });
            visiting.remove(id);
            bad.map(|f| {
                format!("field `{}` of struct `{}` is a function C cannot call ({C_CALLABLE})", f.name, adt.name)
            })
        }
        _ if ty.is_scalar() => None,
        Ty::Array(elem, n) if !top_level && *n > 0 => {
            extern_ty_problem(elem, false, adts, env, visiting)
        }
        Ty::Adt(id, args) => {
            // an unknown type has been reported where it was written
            let adt = adts.get(id).or_else(|| env.adt(*id))?;
            if adt.is_enum() {
                return Some(String::new());
            }
            if !adt.generics.is_empty() || !args.is_empty() {
                return Some(format!("struct `{}` is generic", adt.name));
            }
            if !adt.copy {
                return Some(format!("struct `{}` is not marked `#[copy]`", adt.name));
            }
            if adt.struct_fields().is_empty() {
                return Some(format!("struct `{}` has no fields", adt.name));
            }
            if !visiting.insert(*id) {
                // contains itself: reported as a type of infinite size
                return None;
            }
            let bad = adt
                .struct_fields()
                .iter()
                .find(|f| extern_ty_problem(&f.ty, false, adts, env, visiting).is_some());
            visiting.remove(id);
            bad.map(|f| {
                format!("field `{}` of struct `{}` cannot be passed to C by value", f.name, adt.name)
            })
        }
        _ => Some(String::new()),
    }
}

const C_CALLABLE: &str = "a function called from C can only take and return numbers, `bool`, \
                          pointers, references and `#[copy]` structs of such types";
/// Why an `#[export]` function is refused, to follow a clause.
pub(super) const EXPORTED_LOWER: &str =
    "a function called from C can only take and return numbers, `bool`, pointers and references";

/// Whether C can call a function of this type through a pointer. Scalars travel the same way
/// in Ebe's convention and in C's; a function type that also passes `#[copy]` structs C has a
/// type for is "C-shaped" (see [c_shaped]), and its pointers use C's convention throughout.
pub(super) fn c_callable(
    params: &[Ty],
    ret: &Ty,
    adts: &BTreeMap<DefId, AdtDef>,
    env: &Env,
    visiting: &mut BTreeSet<DefId>,
) -> bool {
    let mut ok = |ty: &Ty| match ty {
        Ty::Error => true,
        Ty::FnPtr(params, ret) => c_callable(params, ret, adts, env, visiting),
        Ty::Adt(..) => extern_ty_problem(ty, false, adts, env, visiting).is_none(),
        _ => ty.is_scalar() && !ty.is_fat_pointer(),
    };
    params.iter().all(&mut ok) && (matches!(ret, Ty::Unit | Ty::Never) || ok(ret))
}

/// Whether an `#[export]` function can be called from C: it is called by its own name, with
/// Ebe's convention, so it may only take and return scalars.
pub(super) fn exportable(params: &[Ty], ret: &Ty, adts: &BTreeMap<DefId, AdtDef>, env: &Env) -> bool {
    let mut visiting = BTreeSet::new();
    let mut scalar = |ty: &Ty| match ty {
        Ty::FnPtr(params, ret) => c_callable(params, ret, adts, env, &mut visiting),
        Ty::Error => true,
        _ => ty.is_scalar(),
    };
    params.iter().all(&mut scalar) && (matches!(ret, Ty::Unit | Ty::Never) || scalar(ret))
}

/// Whether pointers to functions of this (concrete) type use C's calling convention: the type
/// takes or returns a struct by value, and every part of it is something C can pass. Such a
/// pointer can be handed to C, which then calls the function as it calls its own, so every
/// call through one is made the C way, and taking the address of an Ebe function of the type
/// gives its C entry, which receives the arguments the C way and calls the function.
///
/// Calls of closures and of the methods of `dyn` values go through pointers made by the
/// compiler, which keep Ebe's convention whatever their type.
pub fn c_shaped(env: &Env, params: &[Ty], ret: &Ty) -> bool {
    let is_struct = |ty: &Ty| matches!(ty, Ty::Adt(..));
    if !params.iter().chain([ret]).any(is_struct) {
        return false;
    }
    c_callable(params, ret, &BTreeMap::new(), env, &mut BTreeSet::new())
}

/// See `Env::reflect_blocker`. `is_reflect` answers for the types that are still being built.
pub(super) fn reflect_blocker(ty: &Ty, is_reflect: &dyn Fn(DefId) -> Option<bool>) -> Option<DefId> {
    match ty {
        Ty::Adt(id, args) => {
            if is_reflect(*id) == Some(false) {
                return Some(*id);
            }
            args.iter().find_map(|a| reflect_blocker(a, is_reflect))
        }
        Ty::Ref(t, _) | Ty::Array(t, _) | Ty::Slice(t, _) => reflect_blocker(t, is_reflect),
        _ => None,
    }
}

/// Why `Env::reflect_blocker` named `blocker`.
pub fn reflect_blocker_reason(env: &Env, blocker: DefId) -> String {
    let name = env.adt(blocker).map_or("?", |a| a.name.as_str());
    format!("`{name}` is not marked `#[reflect]`")
}

/// Why `Env::hash_blocker` named `blocker`.
pub fn hash_blocker_reason(env: &Env, blocker: DefId) -> String {
    let name = env.adt(blocker).map_or("?", |a| a.name.as_str());
    format!("`{name}` has an impl of `Eq` and none of `Hash`, and equal values have to hash alike")
}

/// Why `Env::clone_blocker` named `blocker`.
pub fn clone_blocker_reason(env: &Env, blocker: DefId) -> String {
    let name = env.adt(blocker).map_or("?", |a| a.name.as_str());
    format!("`{name}` has a destructor and no `impl Clone`")
}

/// Whether a value of type `ty` stores a `target` inside itself rather than behind a pointer,
/// looking through the type arguments of generic types.
pub(super) fn stores_inline(
    ty: &Ty,
    target: DefId,
    adts: &BTreeMap<DefId, AdtDef>,
    env: &Env,
    seen: &mut BTreeSet<Ty>,
    depth: u32,
) -> bool {
    match ty {
        Ty::Adt(id, _) if *id == target => true,
        Ty::Adt(id, args) => {
            // A type that nests itself in ever larger type arguments never reaches `target`;
            // it is reported when it is the target itself.
            if depth > 64 || !seen.insert(ty.clone()) {
                return false;
            }
            let Some(adt) = adts.get(id).or_else(|| env.adt(*id)) else { return false };
            adt.all_fields()
                .any(|f| stores_inline(&f.ty.subst(args), target, adts, env, seen, depth + 1))
        }
        Ty::Array(t, _) => stores_inline(t, target, adts, env, seen, depth),
        _ => false,
    }
}

/// Give every variant the number it casts to, checking the ones written with `= value`.
pub(super) fn number_variants(
    mut variants: Vec<VariantDef>,
    decls: &[crate::item_tree::VariantDecl],
    resolver: &Resolver,
    diags: &mut Vec<Diagnostic>,
) -> Vec<VariantDef> {
    let plain = variants.iter().all(|v| v.kind == VariantKind::Unit);
    let mut next: i128 = 0;
    let mut taken: BTreeMap<i128, String> = BTreeMap::new();
    for (variant, decl) in variants.iter_mut().zip(decls) {
        if let Some(written) = &decl.discriminant {
            let value = match written {
                _ if !plain => Err("only an enum whose variants all have no fields can give \
                                    them numbers"
                    .to_string()),
                None => Err("the number of a variant must be a constant expression".to_string()),
                Some(expr) => match resolver.eval_const(expr) {
                    Ok(Lit::Int(v)) if i64::try_from(v).is_ok() => Ok(v),
                    Ok(Lit::Int(_)) => Err("the number of a variant must fit in 64 bits".to_string()),
                    Ok(_) => Err("the number of a variant must be an integer".to_string()),
                    Err(message) => Err(message),
                },
            };
            match value {
                Ok(v) => next = v,
                Err(message) => diags.push(Diagnostic::error(decl.span, message)),
            }
        }
        if let Some(other) = taken.insert(next, variant.name.clone()) {
            diags.push(Diagnostic::error(
                decl.span,
                format!("variants `{other}` and `{}` have the same number, {next}", variant.name),
            ));
        }
        variant.value = next;
        next += 1;
    }
    variants
}

