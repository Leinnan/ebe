//! Monomorphisation: turning generic MIR into concrete instances and finding everything a
//! program needs to link.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::{DefId, IntTy, Ty};
use serde::{Deserialize, Serialize};

use crate::glue::{self, GlueLang};
use crate::mir::*;
use crate::reflect::{self, ReflectLang};

/// One concrete function, or piece of read-only data, in the output program.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Instance {
    Fn(DefId, Vec<Ty>),
    /// The body of a closure, compiled as a function. No declaration describes it, so the
    /// instance carries its parameter and result types itself.
    Closure { def: DefId, targs: Vec<Ty>, params: Vec<Ty>, ret: Ty },
    Glue(Glue, Ty),
    /// Enum variant constructor used as a function value.
    Ctor(DefId, Vec<Ty>, u32),
    /// The C `main` entry point.
    Main,
    /// The description of a type that `type_info` returns the address of. It is data, not a
    /// function: `collect` returns it among the statics.
    TypeInfo(Ty),
    /// The table of the methods the first type has as the second, a `dyn` type. Data as well.
    Vtable(Ty, Ty),
    /// The memory of a `static` item. Data that is written to when the program runs.
    Static(DefId),
    /// The read-only data of a constant of a struct, enum, tuple or array type.
    ConstData(DefId),
    /// What `[metadata]` says about the program, for `core::app`.
    AppInfo(ebe_sema::hir::AppField),
    /// The C entry of a function or variant constructor whose type is C-shaped
    /// (`ebe_sema::scope::c_shaped`): it receives the arguments as C passes them, calls the
    /// function and returns the result as C expects. Its address is what taking the address
    /// of the function gives, so C can call it through the pointer.
    CEntry(Box<Instance>),
}

/// What `[metadata]` in `ebe.toml` says about the program being built.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub id: String,
    pub version: String,
    /// The hash and length of the PNG of the icon, which the code generator is handed.
    pub icon: Option<([u8; 32], u64)>,
}

/// The value of a constant as the code generator writes data.
fn const_value(value: &ebe_sema::consteval::ConstVal) -> ConstValue {
    use ebe_sema::consteval::ConstVal;
    use ebe_sema::ty::Lit;
    match value {
        ConstVal::Lit(Lit::Int(v)) => ConstValue::Int(*v),
        ConstVal::Lit(Lit::Float(bits)) => ConstValue::Float(*bits),
        ConstVal::Lit(Lit::Bool(b)) => ConstValue::Bool(*b),
        ConstVal::Lit(Lit::Char(c)) => ConstValue::Int(*c as i128),
        ConstVal::Lit(Lit::Str(s)) => ConstValue::Str(s.clone()),
        ConstVal::Lit(_) => ConstValue::Zeroed,
        ConstVal::Fields { variant: None, fields } => ConstValue::Struct(fields.iter().map(const_value).collect()),
        ConstVal::Fields { variant: Some(v), fields } => ConstValue::Variant(*v, fields.iter().map(const_value).collect()),
        ConstVal::Elems(elems) => ConstValue::Slice(elems.iter().map(const_value).collect()),
    }
}

pub fn fnv(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

impl Instance {
    /// Linker symbol. Extern functions keep their declared name.
    pub fn symbol(&self, env: &Env) -> String {
        match self {
            Instance::Fn(id, targs) => {
                let sig = env.fn_sig(*id);
                let name = sig.map_or("fn", |s| s.name.as_str());
                if let Some(s) = sig.filter(|s| s.is_extern) {
                    return s.link_name.clone().unwrap_or_else(|| name.to_string());
                }
                // an exported function is found by its C name
                if let (Some(export), true) = (sig.and_then(|s| s.export.as_ref()), targs.is_empty()) {
                    return export.clone();
                }
                if targs.is_empty() {
                    format!("_E{}_{}_{name}", id.file.0, id.index)
                } else {
                    format!("_E{}_{}_{name}_{:016x}", id.file.0, id.index, fnv(&format!("{targs:?}")))
                }
            }
            // named like a function, so that the body compiled with its file is the one found
            Instance::Closure { def, targs, .. } => Instance::Fn(*def, targs.clone()).symbol(env),
            Instance::Glue(kind, ty) => {
                format!("_Eglue_{kind:?}_{:016x}", fnv(&format!("{ty:?}"))).to_lowercase()
            }
            Instance::Ctor(adt, targs, variant) => format!(
                "_Ector_{}_{}_{variant}_{:016x}",
                adt.file.0,
                adt.index,
                fnv(&format!("{targs:?}"))
            ),
            Instance::Main => "main".to_string(),
            Instance::TypeInfo(ty) => format!("_Etype_{:016x}", fnv(&format!("{ty:?}"))),
            Instance::Vtable(ty, dynamic) => format!("_Evt_{:016x}", fnv(&format!("{ty:?} as {dynamic:?}"))),
            Instance::Static(id) => {
                let name = env.static_sig(*id).map_or("static", |s| s.name.as_str());
                format!("{}{}_{}_{name}", crate::mir::STATIC_BLOCK_PREFIX, id.file.0, id.index)
            }
            Instance::ConstData(id) => {
                let name = env.const_sig(*id).map_or("const", |c| c.name.as_str());
                format!("_Econst_{}_{}_{name}", id.file.0, id.index)
            }
            Instance::AppInfo(field) => format!("_Eapp_{}", format!("{field:?}").to_lowercase()),
            Instance::CEntry(inner) => format!("{}$c", inner.symbol(env)),
        }
    }

    /// Parameter and return types.
    pub fn signature(&self, env: &Env, lang: &GlueLang) -> (Vec<Ty>, Ty) {
        match self {
            Instance::Fn(id, targs) => match env.fn_sig(*id) {
                Some(sig) => {
                    // an associated type in the signature is that of the type arguments
                    let at = |ty: &Ty| {
                        let ty = ty.subst(targs);
                        if sig.has_proj { ebe_sema::traits::normalize(env, &[], None, &ty) } else { ty }
                    };
                    let mut params: Vec<Ty> = sig.params.iter().map(|p| at(&p.1)).collect();
                    // where it was called from: see `lower_body`
                    if sig.track_caller {
                        params.push(Ty::Str);
                    }
                    (params, at(&sig.ret))
                }
                None => (Vec::new(), Ty::Unit),
            },
            Instance::Closure { params, ret, .. } => (params.clone(), ret.clone()),
            Instance::Glue(kind, ty) => {
                let r = Ty::reference(ty.clone(), false);
                match kind {
                    Glue::Eq => (vec![r.clone(), r], Ty::Bool),
                    Glue::Cmp => (vec![r.clone(), r], Ty::Adt(lang.ordering, Vec::new())),
                    Glue::Hash => (vec![r, Ty::U64], Ty::U64),
                    Glue::Fmt | Glue::Debug => (
                        vec![r, Ty::reference(Ty::Adt(lang.string, Vec::new()), true)],
                        Ty::Unit,
                    ),
                    Glue::Clone => (vec![r], ty.clone()),
                    Glue::Drop => (vec![Ty::reference(ty.clone(), true)], Ty::Unit),
                }
            }
            Instance::Ctor(adt, targs, variant) => {
                let params = env
                    .adt(*adt)
                    .map(|a| a.fields(Some(*variant)).iter().map(|f| f.ty.subst(targs)).collect())
                    .unwrap_or_default();
                (params, Ty::Adt(*adt, targs.clone()))
            }
            // `int main(int argc, char **argv)`
            Instance::Main => (
                vec![Ty::Int(IntTy::I32), Ty::ptr(Ty::ptr(Ty::U8))],
                Ty::Int(IntTy::I32),
            ),
            Instance::CEntry(inner) => inner.signature(env, lang),
            // not a function; nothing calls it
            Instance::TypeInfo(_) | Instance::Vtable(..) | Instance::Static(_) | Instance::ConstData(_) | Instance::AppInfo(_) => (Vec::new(), Ty::Unit),
        }
    }
}

/// Does dropping a value of this (concrete) type run any code?
pub fn needs_drop(ty: &Ty, env: &Env) -> bool {
    match ty {
        Ty::Adt(id, targs) => {
            let Some(adt) = env.adt(*id) else { return false };
            if adt.drop_fn.is_some() {
                return true;
            }
            match &adt.kind {
                AdtKind::Struct(fields) => fields.iter().any(|f| needs_drop(&f.ty.subst(targs), env)),
                AdtKind::Enum(variants) => variants
                    .iter()
                    .flat_map(|v| v.fields.iter())
                    .any(|f| needs_drop(&f.ty.subst(targs), env)),
            }
        }
        Ty::Array(elem, n) => *n > 0 && needs_drop(elem, env),
        // whether there is anything to do is in the table the value carries
        Ty::Dyn(_) => true,
        _ => false,
    }
}

/// Type arguments put in the place of type parameters. With `env`, associated types are
/// looked up afterwards: every type the instance mentions is then known.
struct Subst<'a> {
    targs: &'a [Ty],
    env: Option<&'a Env>,
}

impl Subst<'_> {
    fn ty(&self, ty: &mut Ty) {
        *ty = ty.subst(self.targs);
        if let Some(env) = self.env
            && ty.has_proj()
        {
            *ty = ebe_sema::traits::normalize(env, &[], None, ty);
        }
    }

    fn constant(&self, c: &mut Const) {
        match c {
            Const::Int(_, ty)
            | Const::Float(_, ty)
            | Const::Null(ty)
            | Const::SizeOf(ty)
            | Const::AlignOf(ty)
            | Const::TypeInfo(ty) => self.ty(ty),
            Const::StaticBlock(_) | Const::ConstData(_) => {}
            Const::Fn(_, ts) | Const::VariantCtor(_, ts, _) => ts.iter_mut().for_each(|t| self.ty(t)),
            Const::Vtable(concrete, dynamic) => {
                self.ty(concrete);
                self.ty(dynamic);
            }
            Const::Closure { targs: ts, params, ret, .. } => {
                ts.iter_mut().chain(params.iter_mut()).for_each(|t| self.ty(t));
                self.ty(ret);
            }
            _ => {}
        }
    }

    fn operand(&self, op: &mut Operand) {
        if let Operand::Const(c) = op {
            self.constant(c);
        }
    }
}

/// Instantiate a generic body with concrete type arguments. A call of a trait's method for
/// one of the type parameters becomes a call of the method the impl for the type has, or
/// of the body the trait gives it.
pub fn subst_body(body: &Body, targs: &[Ty], env: &Env) -> Result<Body, String> {
    let mut out = body.clone();
    out.generics.clear();
    let s = Subst { targs, env: body.projections.then_some(env) };
    for local in &mut out.locals {
        s.ty(&mut local.ty);
    }
    // An instance for a `dyn` type: pointers to it are two words, which changes what a
    // few operations on them are.
    let dynamic = targs.iter().any(Ty::has_dyn);
    let Body { locals, blocks, .. } = &mut out;
    for block in blocks.iter_mut() {
        for stmt in &mut block.stmts {
            let Stmt::Assign(_, rv) = stmt else { continue };
            if dynamic {
                match rv {
                    // `&*p` of a pointer to a `dyn` value is that pointer
                    Rvalue::Ref(place) if place.proj.last() == Some(&Proj::Deref) => {
                        let mut pointer = place.clone();
                        pointer.proj.pop();
                        if place_ty(locals, &pointer, env).is_fat_pointer() {
                            *rv = Rvalue::Use(Operand::Copy(pointer));
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            match rv {
                Rvalue::Use(op) | Rvalue::UnOp(_, op) | Rvalue::DataPtr(op) | Rvalue::Repeat(op, _) => {
                    s.operand(op)
                }
                Rvalue::Cast(op, from, to) => {
                    s.operand(op);
                    s.ty(from);
                    s.ty(to);
                    // of a pointer to a `dyn` value, the address of the value is what is left
                    if from.is_fat_pointer() && to.is_fat_pointer() {
                        *rv = Rvalue::Use(op.clone());
                    } else if from.is_fat_pointer() {
                        *rv = Rvalue::DataPtr(op.clone());
                    }
                }
                Rvalue::BinOp(_, a, b) => {
                    s.operand(a);
                    s.operand(b);
                }
                Rvalue::MakeSlice { ptr, len } => {
                    s.operand(ptr);
                    s.operand(len);
                }
                Rvalue::PtrOffset { ptr, offset, elem } => {
                    s.operand(ptr);
                    s.operand(offset);
                    s.ty(elem);
                }
                Rvalue::Int { op, ty, args } => {
                    args.iter_mut().for_each(|a| s.operand(a));
                    s.ty(ty);
                    // generic code is judged here, where the type is known
                    if let Some(wanted) = op.problem(ty) {
                        return Err(format!(
                            "`{}` works on {wanted}, not on a `{}`",
                            op.name(),
                            env.display(ty, &[])
                        ));
                    }
                }
                Rvalue::Atomic { op, ty, ptr, args } => {
                    s.operand(ptr);
                    args.iter_mut().for_each(|a| s.operand(a));
                    s.ty(ty);
                    // generic code is judged here, where the type is known
                    if let Some(wanted) = op.problem(ty) {
                        return Err(format!(
                            "`{}` works on {wanted}, not on a `{}`",
                            op.name(),
                            env.display(ty, &[])
                        ));
                    }
                }
                Rvalue::Aggregate { ty, fields, .. } => {
                    s.ty(ty);
                    fields.iter_mut().for_each(|f| s.operand(f));
                }
                Rvalue::Array(elems) => elems.iter_mut().for_each(|f| s.operand(f)),
                Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) => {}
            }
        }
        match &mut block.term {
            Term::Switch { value, .. } => s.operand(value),
            // A `dyn` value is dropped by the code its table names. The pointer to it, both
            // words, is what that takes.
            Term::Drop { place, target } if dynamic && place.proj.last() == Some(&Proj::Deref) => {
                let mut pointer = place.clone();
                pointer.proj.pop();
                if let Ty::Ref(held, _) | Ty::Ptr(held) = place_ty(locals, &pointer, env)
                    && matches!(*held, Ty::Dyn(_))
                {
                    locals.push(LocalDecl { ty: Ty::Unit, name: None, span: block.term_span });
                    let unit = Place::local(locals.len() as LocalIdx - 1);
                    block.term = Term::Call {
                        callee: Callee::Glue(Glue::Drop, *held),
                        args: vec![Operand::Copy(pointer)],
                        dest: unit,
                        target: Some(*target),
                    };
                }
            }
            Term::Call { callee, args, .. } => {
                match callee {
                    Callee::Fn(_, ts) => ts.iter_mut().for_each(|t| s.ty(t)),
                    Callee::TraitFn(id, ts) => {
                        ts.iter_mut().for_each(|t| s.ty(t));
                        args.iter_mut().for_each(|a| s.operand(a));
                        // for a `dyn` type the code is in the table the value carries
                        if let Some(Ty::Dyn(d)) = ts.first() {
                            let found = (
                                crate::dynamic::slot(env, d, *id, ts),
                                crate::dynamic::method_ty(env, *id, ts),
                                args.first().cloned(),
                            );
                            let (Some(slot), Some(fn_ty), Some(receiver)) = found else {
                                return Err("internal error: a method that a `dyn` value does not have".into());
                            };
                            let span = block.term_span;
                            let stmts = &mut block.stmts;
                            let spans = &mut block.spans;
                            let mut emit = |ty: Ty, rv: Rvalue| {
                                locals.push(LocalDecl { ty, name: None, span });
                                let local = locals.len() as LocalIdx - 1;
                                stmts.push(Stmt::Assign(Place::local(local), rv));
                                spans.push(span);
                                local
                            };
                            let Some((function, data)) =
                                crate::dynamic::callee(&receiver, slot, fn_ty, &mut emit)
                            else {
                                return Err("internal error: a `dyn` value that is not held anywhere".into());
                            };
                            args[0] = data;
                            *callee = Callee::Ptr(function);
                            continue;
                        }
                        *callee = trait_method(*id, ts, env)?;
                        continue;
                    }
                    Callee::Ptr(op) | Callee::Value(op) => s.operand(op),
                    Callee::Glue(_, ty) => s.ty(ty),
                }
                args.iter_mut().for_each(|a| s.operand(a));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The function a call of a trait's method runs once the type it is called for is known:
/// the method of the impl for the type, the body the trait gives the method, or what the
/// compiler derives for the type. Checking made sure that there is one.
pub fn trait_method(decl: DefId, targs: &[Ty], env: &Env) -> Result<Callee, String> {
    use ebe_sema::scope::LangTrait;
    use ebe_sema::traits::{Method, select_method};
    let Some(sig) = env.fn_sig(decl) else {
        return Err("internal error: call of an unknown trait method".into());
    };
    let missing = || {
        Err(format!(
            "internal error: no method `{}` for `{}`",
            sig.name,
            targs.first().map_or(String::new(), |t| env.display(t, &[]))
        ))
    };
    match select_method(env, &[], None, sig, targs) {
        Method::Found(method, method_targs) => Ok(Callee::Fn(method, method_targs)),
        Method::Derived(lang) => {
            let glue = match lang {
                LangTrait::Eq => Glue::Eq,
                LangTrait::Ord => Glue::Cmp,
                LangTrait::Hash => Glue::Hash,
                LangTrait::Fmt => Glue::Fmt,
                LangTrait::Clone => Glue::Clone,
                LangTrait::Drop | LangTrait::AsStr | LangTrait::AsSlice | LangTrait::AsMutSlice => return missing(),
            };
            Ok(Callee::Glue(glue, targs[0].clone()))
        }
        Method::Later | Method::Dynamic | Method::Missing => missing(),
    }
}

/// The parameter and result types of a function or variant constructor, as its pointers
/// have them.
fn value_signature(inst: &Instance, env: &Env) -> Option<(Vec<Ty>, Ty)> {
    match inst {
        Instance::Fn(id, targs) => {
            let sig = env.fn_sig(*id)?;
            let at = |ty: &Ty| {
                let ty = ty.subst(targs);
                if sig.has_proj { ebe_sema::traits::normalize(env, &[], None, &ty) } else { ty }
            };
            Some((sig.params.iter().map(|p| at(&p.1)).collect(), at(&sig.ret)))
        }
        Instance::Ctor(adt, targs, variant) => {
            let adt_def = env.adt(*adt)?;
            let params = adt_def.fields(Some(*variant)).iter().map(|f| f.ty.subst(targs)).collect();
            Some((params, Ty::Adt(*adt, targs.clone())))
        }
        _ => None,
    }
}

/// What the address of a function or variant constructor is: the function itself, or its
/// C entry when the function's type is C-shaped. A C function is called the C way already.
pub fn fn_value(inst: Instance, env: &Env) -> Instance {
    let is_extern = matches!(&inst, Instance::Fn(id, _) if env.fn_sig(*id).is_some_and(|s| s.is_extern));
    match value_signature(&inst, env) {
        Some((params, ret)) if !is_extern && ebe_sema::scope::c_shaped(env, &params, &ret) => {
            Instance::CEntry(Box::new(inst))
        }
        _ => inst,
    }
}

fn const_refs(c: &Const, env: &Env, out: &mut Vec<Instance>) {
    match c {
        Const::Fn(id, targs) => out.push(fn_value(Instance::Fn(*id, targs.clone()), env)),
        Const::Closure { def, targs, params, ret } => out.push(Instance::Closure {
            def: *def,
            targs: targs.clone(),
            params: params.clone(),
            ret: ret.clone(),
        }),
        Const::VariantCtor(adt, targs, v) => out.push(fn_value(Instance::Ctor(*adt, targs.clone(), *v), env)),
        Const::TypeInfo(ty) => out.push(Instance::TypeInfo(ty.clone())),
        Const::Vtable(ty, dynamic) => out.push(Instance::Vtable(ty.clone(), dynamic.clone())),
        Const::StaticBlock(id) => out.push(Instance::Static(*id)),
        Const::ConstData(id) => out.push(Instance::ConstData(*id)),
        Const::AppInfo(field) => out.push(Instance::AppInfo(*field)),
        _ => {}
    }
}

fn operand_refs(op: &Operand, env: &Env, out: &mut Vec<Instance>) {
    if let Operand::Const(c) = op {
        const_refs(c, env, out);
    }
}

/// Every other function a concrete body refers to.
pub fn references(body: &Body, env: &Env) -> Vec<Instance> {
    let mut out = Vec::new();
    for block in &body.blocks {
        for stmt in &block.stmts {
            let Stmt::Assign(_, rv) = stmt else { continue };
            match rv {
                Rvalue::Use(op)
                | Rvalue::UnOp(_, op)
                | Rvalue::DataPtr(op)
                | Rvalue::Repeat(op, _)
                | Rvalue::Cast(op, _, _) => operand_refs(op, env, &mut out),
                Rvalue::BinOp(_, a, b) => {
                    operand_refs(a, env, &mut out);
                    operand_refs(b, env, &mut out);
                }
                Rvalue::MakeSlice { ptr, len } => {
                    operand_refs(ptr, env, &mut out);
                    operand_refs(len, env, &mut out);
                }
                Rvalue::PtrOffset { ptr, offset, .. } => {
                    operand_refs(ptr, env, &mut out);
                    operand_refs(offset, env, &mut out);
                }
                Rvalue::Atomic { ptr, args, .. } => {
                    operand_refs(ptr, env, &mut out);
                    args.iter().for_each(|a| operand_refs(a, env, &mut out));
                }
                Rvalue::Int { args, .. } => args.iter().for_each(|a| operand_refs(a, env, &mut out)),
                Rvalue::Aggregate { fields, .. } => fields.iter().for_each(|f| operand_refs(f, env, &mut out)),
                Rvalue::Array(elems) => elems.iter().for_each(|f| operand_refs(f, env, &mut out)),
                Rvalue::Ref(_) | Rvalue::Discriminant(_) | Rvalue::Len(_) => {}
            }
        }
        match &block.term {
            Term::Switch { value, .. } => operand_refs(value, env, &mut out),
            Term::Call { callee, args, .. } => {
                match callee {
                    Callee::Fn(id, targs) => out.push(Instance::Fn(*id, targs.clone())),
                    // only in generic code, which is instantiated before it is looked at
                    Callee::TraitFn(..) => {}
                    Callee::Ptr(op) | Callee::Value(op) => operand_refs(op, env, &mut out),
                    Callee::Glue(kind, ty) => out.push(Instance::Glue(*kind, ty.clone())),
                }
                args.iter().for_each(|a| operand_refs(a, env, &mut out));
            }
            Term::Drop { place, .. } => {
                let ty = place_ty(&body.locals, place, env);
                if needs_drop(&ty, env) {
                    out.push(Instance::Glue(Glue::Drop, ty));
                }
            }
            _ => {}
        }
    }
    out
}

/// A function generated during monomorphisation (generic instance, glue or constructor).
#[derive(Debug, Clone)]
pub struct Item {
    pub instance: Instance,
    pub symbol: String,
    pub made: Arc<Made>,
}

/// A generated function's code, shared with the next build while what it is made from stays.
#[derive(Debug)]
pub struct Made {
    pub body: Body,
    /// What the body refers to.
    refs: Vec<Instance>,
    /// A fingerprint of the body, which the engine works out once.
    pub fingerprint: OnceLock<[u8; 32]>,
}

impl Made {
    pub fn new(body: Body, env: &Env) -> Self {
        let refs = references(&body, env);
        Made { body, refs, fingerprint: OnceLock::new() }
    }
}

/// What `collect` worked out, for the next build of the same program: while no package's
/// interface changes (an edit inside a function body), an instance of a generic function
/// whose body is the same is the same, and so is what a body refers to.
#[derive(Default)]
pub struct MonoCache {
    /// The interfaces of every package the results were worked out against.
    global: [u8; 32],
    /// What the body of each checked function refers to, by its fingerprint.
    refs: HashMap<DefId, ([u8; 32], Arc<Vec<Instance>>)>,
    /// Generated functions, with the fingerprint of the generic body they were made from.
    made: MadeByInstance,
}

/// Generated functions by instance: the fingerprint of the generic body each was made
/// from, its symbol and its code.
type MadeByInstance = HashMap<Instance, (Option<[u8; 32]>, String, Arc<Made>)>;

/// Type arguments nested deeper than this are taken for a generic function that calls itself
/// with ever larger types (`f::<Vec<T>>` inside `f<T>`), which has no finite set of instances.
const MAX_TYPE_DEPTH: usize = 64;

/// Instances that can be named but not generated.
fn check_instance(inst: &Instance, env: &Env) -> Result<(), String> {
    let (what, tys): (String, &[Ty]) = match inst {
        Instance::Fn(id, targs) => {
            (env.fn_sig(*id).map_or(String::new(), |s| format!("`{}`", s.name)), targs)
        }
        Instance::Closure { targs, .. } => ("a closure".to_string(), targs),
        Instance::Glue(_, ty) => (format!("`{}`", env.display(ty, &[])), std::slice::from_ref(ty)),
        Instance::Ctor(_, targs, _) => (String::new(), targs),
        Instance::CEntry(inner) => return check_instance(inner, env),
        Instance::Main | Instance::Static(_) | Instance::ConstData(_) | Instance::AppInfo(_) => return Ok(()),
        Instance::TypeInfo(ty) => {
            (format!("the description of `{}`", env.display(ty, &[])), std::slice::from_ref(ty))
        }
        Instance::Vtable(ty, _) => {
            (format!("the method table of `{}`", env.display(ty, &[])), std::slice::from_ref(ty))
        }
    };
    if tys.iter().any(|t| t.depth() > MAX_TYPE_DEPTH) {
        let why = match inst {
            Instance::TypeInfo(_) => "a type that holds itself with a larger type argument each time",
            _ => "a generic function that calls itself with a larger type argument each time",
        };
        return Err(format!("reached the instantiation limit while instantiating {what}: {why} has no end"));
    }
    if let Instance::Glue(Glue::Clone, ty) = inst
        && let Some(blocker) = env.clone_blocker(ty)
    {
        return Err(format!(
            "cannot clone a value of type `{}`: {}",
            env.display(ty, &[]),
            ebe_sema::scope::clone_blocker_reason(env, blocker)
        ));
    }
    // nothing is derived from the parts of a value whose type only shows when the program
    // runs, except how it prints
    if let Instance::Glue(kind @ (Glue::Eq | Glue::Cmp | Glue::Hash | Glue::Clone), ty) = inst
        && let Some(held) = env.dyn_inside(ty, *kind == Glue::Clone)
    {
        let what = match kind {
            Glue::Clone => "clone a value",
            Glue::Hash => "hash a value",
            _ => "compare values",
        };
        return Err(format!(
            "cannot {what} of type `{}`: it holds a `{}`, a value of a type that is only known \
             when the program runs",
            env.display(ty, &[]),
            env.display(&held, &[])
        ));
    }
    if let Instance::Glue(Glue::Hash, ty) = inst
        && let Some(blocker) = env.hash_blocker(ty)
    {
        return Err(format!(
            "cannot hash a value of type `{}`: {}",
            env.display(ty, &[]),
            ebe_sema::scope::hash_blocker_reason(env, blocker)
        ));
    }
    if let Instance::TypeInfo(ty) = inst {
        if ty.has_param() || ty.has_error() {
            return Err("could not determine the type that `type_info` describes".into());
        }
        if let Some(blocker) = env.reflect_blocker(ty) {
            return Err(format!(
                "cannot describe the type `{}`: {}",
                env.display(ty, &[]),
                ebe_sema::scope::reflect_blocker_reason(env, blocker)
            ));
        }
    }
    Ok(())
}

/// What a program needs beyond the functions compiled with their files.
#[derive(Debug, Default)]
pub struct Collected {
    /// Generated functions, by symbol.
    pub fns: BTreeMap<String, Item>,
    /// Generated read-only data, by symbol.
    pub statics: BTreeMap<String, Static>,
    /// The functions and closures that are not generic and belong to the program: the ones
    /// compiled whole and the ones something reaches. They are compiled with their files.
    pub live: BTreeSet<DefId>,
}

/// Two instances must never share a symbol: for the description of a type the address is the
/// type's identity, and for a function the wrong body would be linked. Symbols of generated
/// instances carry a hash of their types, so this guards against two types hashing alike.
fn claim(owners: &mut HashMap<String, Instance>, symbol: &str, inst: &Instance) -> Result<(), String> {
    // a closure is named like the function its body is compiled as, on purpose
    if matches!(inst, Instance::Closure { .. }) {
        return Ok(());
    }
    match owners.get(symbol) {
        Some(owner) if owner != inst => Err(format!(
            "internal error: `{owner:?}` and `{inst:?}` were both given the symbol `{symbol}`"
        )),
        Some(_) => Ok(()),
        None => {
            owners.insert(symbol.to_string(), inst.clone());
            Ok(())
        }
    }
}

/// Collect everything a program consists of: what `roots` reach, and what the bodies in
/// `whole` reach, which belong to the program whether anything refers to them or not.
///
/// `body_of` returns the MIR of a function or closure as it was checked, generic or not.
/// Functions that are not generic are compiled with the file that defines them: they are
/// not returned among the generated functions, only named in `live`.
///
/// `fingerprint_of` gives a fingerprint of each body `body_of` gives, by which `cache` knows
/// the results of the last collection it can use; `global` is a fingerprint of every
/// package's interface, against which they were worked out.
#[allow(clippy::too_many_arguments)]
pub fn collect<'b>(
    roots: &[Instance],
    whole: &[&'b Body],
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
    fingerprint_of: &dyn Fn(DefId) -> Option<[u8; 32]>,
    env: &Env,
    lang: &GlueLang,
    app: &AppInfo,
    cache: &mut MonoCache,
    global: [u8; 32],
) -> Result<Collected, String> {
    if cache.global != global {
        let stale = std::mem::replace(cache, MonoCache { global, ..MonoCache::default() });
        drop_elsewhere(stale);
    }
    let old_refs = std::mem::take(&mut cache.refs);
    let mut old_made = std::mem::take(&mut cache.made);
    let mut new_refs: HashMap<DefId, ([u8; 32], Arc<Vec<Instance>>)> = HashMap::new();
    let mut new_made: MadeByInstance = HashMap::new();
    // what a checked body refers to: from the last collection while the body is the same
    let mut refs_of = |body: &Body| -> Arc<Vec<Instance>> {
        let fp = fingerprint_of(body.def);
        if let Some(fp) = fp
            && !old_refs.is_empty()
        {
            if let Some((_, refs)) = new_refs.get(&body.def) {
                return refs.clone();
            }
            if let Some((old, refs)) = old_refs.get(&body.def)
                && *old == fp
            {
                new_refs.insert(body.def, (fp, refs.clone()));
                return refs.clone();
            }
        }
        let refs = Arc::new(references(body, env));
        if let Some(fp) = fp {
            new_refs.insert(body.def, (fp, refs.clone()));
        }
        refs
    };
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    let mut statics: BTreeMap<String, Static> = BTreeMap::new();
    // found the first time a type is described; most programs never need it
    let mut reflect_lang: Option<ReflectLang> = None;
    let mut owners: HashMap<String, Instance> = HashMap::new();
    let mut seen: BTreeSet<Instance> = BTreeSet::new();
    let mut work: Vec<Instance> = roots.to_vec();
    let mut live: BTreeSet<DefId> = BTreeSet::new();
    for body in whole {
        live.insert(body.def);
        work.extend(refs_of(body).iter().cloned());
    }
    // A function compiled with its file: note that the program has it and go on from what
    // it refers to. A declaration of a C function has no body and leads nowhere.
    let mut reach = |def: DefId, work: &mut Vec<Instance>| {
        if live.insert(def)
            && let Some(body) = body_of(def)
        {
            work.extend(refs_of(body).iter().cloned());
        }
    };
    // a generated function from the last collection, if it was made from the same body
    let mut reuse = |inst: &Instance, from: Option<[u8; 32]>| -> Option<(String, Arc<Made>)> {
        if old_made.is_empty() {
            return None;
        }
        let (fp, symbol, made) = old_made.remove(inst)?;
        (fp == from).then_some((symbol, made))
    };
    while let Some(inst) = work.pop() {
        if !seen.insert(inst.clone()) {
            continue;
        }
        check_instance(&inst, env)?;
        let body = match &inst {
            Instance::Fn(id, targs) => {
                let Some(sig) = env.fn_sig(*id) else {
                    return Err("internal error: reference to an unknown function".into());
                };
                if sig.is_extern || targs.is_empty() {
                    reach(*id, &mut work);
                    continue;
                }
                let Some(generic) = body_of(*id) else {
                    return Err(format!(
                        "function `{}` cannot be instantiated because it has errors",
                        sig.name
                    ));
                };
                if targs.iter().any(|t| t.has_param() || t.has_error()) {
                    return Err(format!(
                        "could not determine the type arguments for a call to `{}`",
                        sig.name
                    ));
                }
                let from = fingerprint_of(*id);
                match reuse(&inst, from).filter(|_| from.is_some()) {
                    Some(found) => Generated::Reused(from, found),
                    None => Generated::New(from, subst_body(generic, targs, env)?),
                }
            }
            Instance::Closure { def, targs, .. } => {
                if targs.is_empty() {
                    // compiled with the file of the function it is written in
                    reach(*def, &mut work);
                    continue;
                }
                let Some(generic) = body_of(*def) else {
                    return Err("a closure cannot be instantiated because it has errors".into());
                };
                if targs.iter().any(|t| t.has_param() || t.has_error()) {
                    return Err("could not determine the type arguments for a closure".into());
                }
                let from = fingerprint_of(*def);
                match reuse(&inst, from).filter(|_| from.is_some()) {
                    Some(found) => Generated::Reused(from, found),
                    None => Generated::New(from, subst_body(generic, targs, env)?),
                }
            }
            // made from the types alone, which `global` stands for
            Instance::Glue(kind, ty) => match reuse(&inst, None) {
                Some(found) => Generated::Reused(None, found),
                None => Generated::New(None, glue::build(*kind, ty, env, lang)),
            },
            Instance::Ctor(adt, targs, variant) => match reuse(&inst, None) {
                Some(found) => Generated::Reused(None, found),
                None => Generated::New(None, glue::build_ctor(*adt, targs, *variant, env)),
            },
            Instance::CEntry(inner) => match reuse(&inst, None) {
                Some(found) => Generated::Reused(None, found),
                None => Generated::New(None, glue::build_c_entry(inner, env, lang)?),
            },
            Instance::Main => continue,
            Instance::Vtable(ty, dynamic) => {
                if ty.has_param() || ty.has_error() {
                    return Err("could not determine the type a `dyn` value is made from".into());
                }
                let data = crate::dynamic::vtable(ty, dynamic, env)?;
                claim(&mut owners, &data.symbol, &inst)?;
                reflect::references(&data.value, &mut work);
                statics.insert(data.symbol.clone(), data);
                continue;
            }
            Instance::ConstData(id) => {
                let Some(sig) = env.const_sig(*id) else {
                    return Err("internal error: reference to an unknown constant".into());
                };
                let Some(value) = &sig.aggregate else {
                    return Err(format!("internal error: the constant `{}` has no value", sig.name));
                };
                let data = Static { symbol: inst.symbol(env), ty: sig.ty.clone(), value: const_value(value) };
                claim(&mut owners, &data.symbol, &inst)?;
                statics.insert(data.symbol.clone(), data);
                continue;
            }
            Instance::AppInfo(field) => {
                use ebe_sema::hir::AppField;
                let value = match field {
                    AppField::Name => ConstValue::Str(app.name.clone()),
                    AppField::Id => ConstValue::Str(app.id.clone()),
                    AppField::Version => ConstValue::Str(app.version.clone()),
                    AppField::Icon => match app.icon {
                        Some((hash, len)) => ConstValue::Include { hash, len },
                        None => ConstValue::Slice(Vec::new()),
                    },
                };
                let data = Static { symbol: inst.symbol(env), ty: field.ty(), value };
                claim(&mut owners, &data.symbol, &inst)?;
                statics.insert(data.symbol.clone(), data);
                continue;
            }
            Instance::Static(id) => {
                let Some(sig) = env.static_sig(*id) else {
                    return Err("internal error: reference to an unknown static".into());
                };
                // room for the value, which the first use makes
                let data = Static {
                    symbol: inst.symbol(env),
                    ty: crate::mir::static_block_ty(env, &sig.ty),
                    value: ConstValue::Zeroed,
                };
                claim(&mut owners, &data.symbol, &inst)?;
                statics.insert(data.symbol.clone(), data);
                continue;
            }
            Instance::TypeInfo(ty) => {
                let lang = match &reflect_lang {
                    Some(lang) => lang,
                    None => reflect_lang.insert(ReflectLang::find(env)?),
                };
                let data = reflect::type_info(ty, env, lang)?;
                claim(&mut owners, &data.symbol, &inst)?;
                reflect::references(&data.value, &mut work);
                statics.insert(data.symbol.clone(), data);
                continue;
            }
        };
        let (from, symbol, made) = match body {
            Generated::Reused(from, (symbol, made)) => (from, symbol, made),
            Generated::New(from, body) => (from, inst.symbol(env), Arc::new(Made::new(body, env))),
        };
        work.extend(made.refs.iter().cloned());
        claim(&mut owners, &symbol, &inst)?;
        new_made.insert(inst.clone(), (from, symbol.clone(), made.clone()));
        items.insert(symbol.clone(), Item { instance: inst, symbol, made });
    }
    drop(refs_of);
    drop(reuse);
    cache.refs = new_refs;
    cache.made = new_made;
    drop_elsewhere((old_refs, old_made));
    Ok(Collected { fns: items, statics, live })
}

/// Free what the last collection made and this one did not use on another thread: freeing
/// thousands of function bodies takes longer than making the plan wait for it is worth.
fn drop_elsewhere<T: Send + 'static>(value: T) {
    // when no thread starts, the value goes with the closure, here
    let _ = std::thread::Builder::new().name("ebe-free".into()).spawn(move || drop(value));
}

/// A generated function: from the last collection (with its symbol), or made now; with the
/// fingerprint of the generic body it is made from.
enum Generated {
    Reused(Option<[u8; 32]>, (String, Arc<Made>)),
    New(Option<[u8; 32]>, Body),
}
