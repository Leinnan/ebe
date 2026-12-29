//! Monomorphisation: turning generic MIR into concrete instances and finding everything a
//! program needs to link.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use ebe_sema::dependencies::Dependencies;
use ebe_sema::scope::{AdtKind, ConstFailure, Env, FnSig};
use ebe_sema::ty::{DefId, IntTy, Span, Ty};
use serde::{Deserialize, Serialize};

use crate::glue::{self, GlueLang};
use crate::mir::*;
use crate::reflect::{self, ReflectLang};
use crate::schema_info::{self, SchemaLang};

/// One concrete function, or piece of read-only data, in the output program.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Instance {
    Fn(DefId, Vec<Ty>),
    /// The body of a closure, compiled as a function. No declaration describes it, so the
    /// instance carries its parameter and result types itself.
    Closure {
        def: DefId,
        targs: Vec<Ty>,
        params: Vec<Ty>,
        ret: Ty,
    },
    Glue(Glue, Ty),
    /// The constructor of an enum variant, or of a tuple struct when it has none, used as a
    /// function value.
    Ctor(DefId, Vec<Ty>, Option<u32>),
    /// The C `main` entry point.
    Main,
    /// The description of a type that `type_info` returns the address of. It is data, not a
    /// function: `collect` returns it among the statics.
    TypeInfo(Ty),
    /// The OpenAPI 3.1 schema description of a type that `schema_info` returns.
    SchemaInfo(Ty),
    /// The OpenAPI 3.1 contract metadata of an `api` item that `api_info` returns.
    ApiInfo(DefId),
    /// The table of the methods the first type has as the second, a `dyn` type. Data as well.
    Vtable(Ty, Ty),
    /// The memory of a `static` item. Data that is written to when the program runs.
    Static(DefId),
    /// The read-only data of a constant of a struct, enum, tuple or array type.
    ConstData(DefId),
    /// The read-only data of a `const { ... }` block evaluated during monomorphisation.
    ConstBlock(DefId, Vec<Ty>),
    /// The read-only data of a pure-const `static` promoted from lazy init.
    StaticData(DefId),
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
    /// Who makes the program; empty when not said.
    pub organization: String,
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
        ConstVal::Fields { variant: None, fields } => {
            ConstValue::Struct(fields.iter().map(const_value).collect())
        }
        ConstVal::Fields { variant: Some(v), fields } => {
            ConstValue::Variant(*v, fields.iter().map(const_value).collect())
        }
        ConstVal::Elems(elems) => ConstValue::Slice(elems.iter().map(const_value).collect()),
    }
}

/// Evaluate a concrete MIR body to a `ConstValue` via the fuel-bounded MIR constant interpreter.
fn eval_mir_const<'b>(
    body: &Body,
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
) -> Result<ConstValue, String> {
    eval_mir_within(body, env, body_of, &ConstStack::default())
}

/// The constants whose values are being worked out, and where one of them failed.
#[derive(Default)]
struct ConstStack {
    /// Each for its type arguments.
    waiting: RefCell<Vec<(DefId, Vec<Ty>)>>,
    fault: RefCell<Option<ConstFailure>>,
}

/// How many constants may be waiting for one another. One of a type that names itself with a
/// larger type each time would otherwise go on without end.
const MAX_CONST_DEPTH: usize = 128;

fn eval_mir_within<'b>(
    body: &Body,
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
    stack: &ConstStack,
) -> Result<ConstValue, String> {
    crate::const_eval::eval_body(
        body,
        env,
        &mut |fn_id, targs| {
            let Some(src) = body_of(fn_id) else {
                let name = env.fn_sig(fn_id).map_or("function", |s| s.name.as_str());
                return Err(format!("missing body for `{name}` in constant evaluation"));
            };
            if targs.is_empty() {
                Ok(src.clone())
            } else {
                subst_body(src, targs, env).map_err(|(m, _)| m)
            }
        },
        &mut |const_id| {
            if env.const_sig(const_id).is_none() {
                return Err("unknown constant in constant evaluation".into());
            }
            const_of(const_id, &[], env, body_of, stack)
        },
        &mut |block_id, targs| const_of(block_id, targs, env, body_of, stack),
        &stack.fault,
    )
}

/// The value of a constant that is not generic, by running its initializer.
pub fn eval_constant<'b>(
    id: DefId,
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
) -> Result<ConstValue, ConstFailure> {
    let stack = ConstStack::default();
    const_of(id, &[], env, body_of, &stack).map_err(|message| {
        let mut failure = stack.fault.take().unwrap_or_else(|| ConstFailure {
            message: String::new(),
            at: None,
            within: String::new(),
        });
        // the operation is in the constant's own value, which needs no name
        if failure.within == env.const_sig(id).map_or("", |sig| &sig.name) {
            failure.within = String::new();
        }
        failure.message = message;
        failure
    })
}

/// The value of the constant or `const` block `id` for the type arguments `targs`. A
/// constant as a trait declares it is that of the impl for the type it is read for.
fn const_of<'b>(
    id: DefId,
    targs: &[Ty],
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
    stack: &ConstStack,
) -> Result<ConstValue, String> {
    let (id, targs) = impl_const(id, targs, env)?;
    let sig = env.const_sig(id);
    if let Some(sig) = sig
        && !sig.eval_in_mir
    {
        return match (&sig.aggregate, &sig.value) {
            (Some(agg), _) => Ok(const_value(agg)),
            (None, Some(value)) => {
                Ok(const_value(&ebe_sema::consteval::ConstVal::Lit(value.clone())))
            }
            (None, None) => Err(format!("constant `{}` has no value", sig.name)),
        };
    }
    let Some(src) = body_of(id) else {
        return Err(match sig {
            Some(sig) => format!("missing body for constant `{}`", sig.name),
            None => "missing body for `const` block".into(),
        });
    };
    let key = (id, targs.clone());
    {
        let mut waiting = stack.waiting.borrow_mut();
        if waiting.contains(&key) || waiting.len() >= MAX_CONST_DEPTH {
            let name = sig.map_or("a `const` block", |s| s.name.as_str());
            return Err(format!("constant `{name}` depends on itself"));
        }
        waiting.push(key);
    }
    let value = if targs.is_empty() {
        eval_mir_within(src, env, body_of, stack)
    } else {
        subst_body(src, &targs, env)
            .map_err(|(m, _)| m)
            .and_then(|body| eval_mir_within(&body, env, body_of, stack))
    };
    stack.waiting.borrow_mut().pop();
    value
}

/// What `id` stands for when it is a constant of a trait: that of the impl for `targs`,
/// which are the type it is read for and the trait's arguments, or else the trait's default.
/// Any other constant is itself.
fn impl_const(id: DefId, targs: &[Ty], env: &Env) -> Result<(DefId, Vec<Ty>), String> {
    let same = || Ok((id, targs.to_vec()));
    let Some(sig) = env.const_sig(id) else { return same() };
    let Some(trait_id) = sig.of_trait else { return same() };
    let declares = env.trait_def(trait_id).is_some_and(|t| t.consts.iter().any(|c| c.id == id));
    let (true, Some(self_ty)) = (declares, targs.first()) else { return same() };
    let tr = ebe_sema::ty::TraitRef { trait_id, args: targs[1..].to_vec() };
    let Some((imp, impl_args)) = ebe_sema::traits::select_impl(env, None, &tr, self_ty) else {
        let shown = env.display(self_ty, &[]);
        return Err(format!("`{shown}` has no constant `{}`", sig.name));
    };
    match imp.consts.get(&sig.name) {
        Some(found) => {
            let generic = env.const_sig(*found).is_some_and(|c| !c.generics.is_empty());
            Ok((*found, if generic { impl_args } else { Vec::new() }))
        }
        None if sig.eval_in_mir => same(),
        None => Err(format!("`{}` has no constant `{}`", env.display(self_ty, &[]), sig.name)),
    }
}

/// Verify any `const_assert(cond, [msg])` calls in a concrete MIR body at compile time.
fn check_const_asserts<'b>(
    body: &Body,
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
) -> Result<(), (String, Option<Span>)> {
    for (bb_idx, block) in body.blocks.iter().enumerate() {
        let Term::Call { callee: Callee::ConstAssert(start), args, .. } = &block.term else {
            continue;
        };
        let Some(cond_op) = args.first() else { continue };
        let mut mini = Body {
            def: body.def,
            name: format!("{}::const_assert", body.name),
            generics: Vec::new(),
            locals: body.locals.clone(),
            arg_count: 0,
            blocks: body.blocks.clone(),
            span: block.term_span,
            lines: Lines::default(),
            c_abi: false,
            refs_may_leave: false,
            const_asserts: false,
            projections: false,
        };
        mini.locals[RETURN as usize].ty = Ty::Bool;
        // from where the condition is worked out to the assertion, which returns it
        mini.blocks[0] = Block {
            stmts: Vec::new(),
            spans: Vec::new(),
            term: Term::Goto(*start),
            term_span: block.term_span,
        };
        let last = &mut mini.blocks[bb_idx];
        last.stmts.push(Stmt::Assign(Place::local(RETURN), Rvalue::Use(cond_op.clone())));
        last.spans.push(block.term_span);
        last.term = Term::Return;
        let cond_val =
            eval_mir_const(&mini, env, body_of).map_err(|m| (m, Some(block.term_span)))?;
        match cond_val {
            ConstValue::Bool(true) => {}
            ConstValue::Bool(false) => {
                let msg = args
                    .get(1)
                    .and_then(|op| match op {
                        Operand::Const(Const::Str(s)) => Some(s.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "compile-time assertion failed".to_string());
                return Err((format!("const_assert failed: {msg}"), Some(block.term_span)));
            }
            _ => {
                return Err((
                    format!(
                        "`const_assert` condition in block {bb_idx} did not evaluate to a `bool`"
                    ),
                    Some(block.term_span),
                ));
            }
        }
    }
    Ok(())
}

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

/// What `type_id::<T>()` (when `id`) or `type_name::<T>()` is for a known type: the hash of
/// its key ([Env::type_key]), which is also its `TypeInfo.id`, or its path.
pub fn type_const(id: bool, ty: &Ty, env: &Env) -> Const {
    if id {
        Const::Int(fnv(&env.type_key(ty)) as i128, Ty::U64)
    } else {
        Const::Str(env.display_path(ty))
    }
}

pub fn fnv(text: &str) -> u64 {
    let mut hash: u64 = FNV_OFFSET;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[inline]
fn fnv_u8(h: &mut u64, b: u8) {
    *h ^= b as u64;
    *h = h.wrapping_mul(FNV_PRIME);
}

#[inline]
fn fnv_u32(h: &mut u64, v: u32) {
    for b in v.to_le_bytes() {
        fnv_u8(h, b);
    }
}

#[inline]
fn fnv_u64(h: &mut u64, v: u64) {
    for b in v.to_le_bytes() {
        fnv_u8(h, b);
    }
}

fn fnv_ty(h: &mut u64, ty: &Ty) {
    use ebe_sema::ty::FloatTy;
    match ty {
        Ty::Int(i) => {
            fnv_u8(h, 1);
            fnv_u8(h, *i as u8);
        }
        Ty::Float(f) => {
            fnv_u8(h, 2);
            fnv_u8(
                h,
                match f {
                    FloatTy::F32 => 0,
                    FloatTy::F64 => 1,
                },
            );
        }
        Ty::Bool => fnv_u8(h, 3),
        Ty::Char => fnv_u8(h, 4),
        Ty::Str => fnv_u8(h, 5),
        Ty::Unit => fnv_u8(h, 6),
        Ty::Never => fnv_u8(h, 7),
        Ty::Adt(id, args) => {
            fnv_u8(h, 8);
            fnv_u32(h, id.file.0);
            fnv_u32(h, id.index);
            fnv_u32(h, args.len() as u32);
            for a in args {
                fnv_ty(h, a);
            }
        }
        Ty::Ref(inner, m) => {
            fnv_u8(h, 9);
            fnv_u8(h, *m as u8);
            fnv_ty(h, inner);
        }
        Ty::Ptr(inner) => {
            fnv_u8(h, 10);
            fnv_ty(h, inner);
        }
        Ty::Array(inner, n) => {
            fnv_u8(h, 11);
            fnv_u64(h, *n);
            fnv_ty(h, inner);
        }
        Ty::Slice(inner, m) => {
            fnv_u8(h, 12);
            fnv_u8(h, *m as u8);
            fnv_ty(h, inner);
        }
        Ty::FnPtr(params, ret) => {
            fnv_u8(h, 13);
            fnv_u32(h, params.len() as u32);
            for p in params {
                fnv_ty(h, p);
            }
            fnv_ty(h, ret);
        }
        // never in code that is compiled, which is made for the type behind it
        Ty::Opaque(o) => {
            fnv_u8(h, 22);
            fnv_u32(h, o.def.file.0);
            fnv_u32(h, o.def.index);
            fnv_u32(h, o.index);
            fnv_u32(h, o.args.len() as u32);
            for a in &o.args {
                fnv_ty(h, a);
            }
        }
        Ty::Param(i) => {
            fnv_u8(h, 14);
            fnv_u32(h, *i);
        }
        Ty::Proj(p) => {
            fnv_u8(h, 15);
            fnv_ty(h, &p.self_ty);
            fnv_u32(h, p.trait_ref.trait_id.file.0);
            fnv_u32(h, p.trait_ref.trait_id.index);
            fnv_u32(h, p.trait_ref.args.len() as u32);
            for a in &p.trait_ref.args {
                fnv_ty(h, a);
            }
            fnv_u32(h, p.assoc);
        }
        Ty::Dyn(d) => {
            fnv_u8(h, 16);
            fnv_u32(h, d.trait_ref.trait_id.file.0);
            fnv_u32(h, d.trait_ref.trait_id.index);
            fnv_u32(h, d.trait_ref.args.len() as u32);
            for a in &d.trait_ref.args {
                fnv_ty(h, a);
            }
            fnv_u32(h, d.assoc.len() as u32);
            for a in &d.assoc {
                fnv_ty(h, a);
            }
        }
        Ty::Infer(i) => {
            fnv_u8(h, 17);
            fnv_u32(h, *i);
        }
        Ty::Error => fnv_u8(h, 18),
    }
}

fn fnv_targs(targs: &[Ty]) -> u64 {
    let mut h = FNV_OFFSET;
    fnv_u32(&mut h, targs.len() as u32);
    for t in targs {
        fnv_ty(&mut h, t);
    }
    h
}

fn fnv_one_ty(ty: &Ty) -> u64 {
    let mut h = FNV_OFFSET;
    fnv_ty(&mut h, ty);
    h
}

fn fnv_two_tys(a: &Ty, b: &Ty) -> u64 {
    let mut h = FNV_OFFSET;
    fnv_ty(&mut h, a);
    fnv_u8(&mut h, 0xff);
    fnv_ty(&mut h, b);
    h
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
                if let (Some(export), true) =
                    (sig.and_then(|s| s.export.as_ref()), targs.is_empty())
                {
                    return export.clone();
                }
                if targs.is_empty() {
                    format!("_E{}_{}_{name}", id.file.0, id.index)
                } else {
                    format!("_E{}_{}_{name}_{:016x}", id.file.0, id.index, fnv_targs(targs))
                }
            }
            // named like a function, so that the body compiled with its file is the one found
            Instance::Closure { def, targs, .. } => {
                let sig = env.fn_sig(*def);
                let name = sig.map_or("fn", |s| s.name.as_str());
                if targs.is_empty() {
                    format!("_E{}_{}_{name}", def.file.0, def.index)
                } else {
                    format!("_E{}_{}_{name}_{:016x}", def.file.0, def.index, fnv_targs(targs))
                }
            }
            Instance::Glue(kind, ty) => {
                let tag = match kind {
                    Glue::Eq => "eq",
                    Glue::Cmp => "cmp",
                    Glue::PartialCmp => "pcmp",
                    Glue::Hash => "hash",
                    Glue::Fmt => "fmt",
                    Glue::Debug => "debug",
                    Glue::Clone => "clone",
                    Glue::Drop => "drop",
                };
                format!("_Eglue_{tag}_{:016x}", fnv_one_ty(ty))
            }
            Instance::Ctor(adt, targs, variant) => format!(
                "_Ector_{}_{}_{}_{:016x}",
                adt.file.0,
                adt.index,
                variant.map_or("s".to_string(), |v| v.to_string()),
                fnv_targs(targs)
            ),
            Instance::Main => "main".to_string(),
            Instance::TypeInfo(ty) => format!("_Etype_{:016x}", fnv_one_ty(ty)),
            Instance::SchemaInfo(ty) => format!("_Eschema_{:016x}", fnv_one_ty(ty)),
            Instance::ApiInfo(id) => format!("_Eapi_{}_{}", id.file.0, id.index),
            Instance::Vtable(ty, dynamic) => format!("_Evt_{:016x}", fnv_two_tys(ty, dynamic)),
            Instance::Static(id) => {
                let name = env.static_sig(*id).map_or("static", |s| s.name.as_str());
                format!("{}{}_{}_{name}", crate::mir::STATIC_BLOCK_PREFIX, id.file.0, id.index)
            }
            Instance::ConstData(id) => {
                let name = env.const_sig(*id).map_or("const", |c| c.name.as_str());
                format!("_Econst_{}_{}_{name}", id.file.0, id.index)
            }
            Instance::ConstBlock(id, targs) => {
                if targs.is_empty() {
                    format!("_Econstblk_{}_{}", id.file.0, id.index)
                } else {
                    let key: Vec<String> = targs.iter().map(|t| env.type_key(t)).collect();
                    format!("_Econstblk_{}_{}_{:016x}", id.file.0, id.index, fnv(&key.join(",")))
                }
            }
            Instance::StaticData(id) => {
                let name = env.static_sig(*id).map_or("static", |s| s.name.as_str());
                format!("_Econst_static_{}_{}_{name}", id.file.0, id.index)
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
                    let at = |ty: &Ty| sig_ty(env, sig, ty, targs);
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
                    Glue::PartialCmp => (vec![r.clone(), r], crate::build::DISCR_TY),
                    Glue::Hash => (vec![r, Ty::U64], Ty::U64),
                    Glue::Fmt | Glue::Debug => {
                        (vec![r, Ty::reference(Ty::Adt(lang.string, Vec::new()), true)], Ty::Unit)
                    }
                    Glue::Clone => (vec![r], ty.clone()),
                    Glue::Drop => (vec![Ty::reference(ty.clone(), true)], Ty::Unit),
                }
            }
            Instance::Ctor(adt, targs, variant) => {
                let params = env
                    .adt(*adt)
                    .map(|a| a.fields(*variant).iter().map(|f| f.ty.subst(targs)).collect())
                    .unwrap_or_default();
                (params, Ty::Adt(*adt, targs.clone()))
            }
            // `int main(int argc, char **argv)`
            Instance::Main => {
                (vec![Ty::Int(IntTy::I32), Ty::ptr(Ty::ptr(Ty::U8))], Ty::Int(IntTy::I32))
            }
            Instance::CEntry(inner) => inner.signature(env, lang),
            // not a function; nothing calls it
            Instance::TypeInfo(_)
            | Instance::SchemaInfo(_)
            | Instance::ApiInfo(_)
            | Instance::Vtable(..)
            | Instance::Static(_)
            | Instance::ConstData(_)
            | Instance::ConstBlock(..)
            | Instance::StaticData(_)
            | Instance::AppInfo(_) => (Vec::new(), Ty::Unit),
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
                AdtKind::Struct(fields) => {
                    fields.iter().any(|f| needs_drop(&f.ty.subst(targs), env))
                }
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
    /// For questions about a type once it is known, as `needs_drop::<T>()`.
    types: &'a Env,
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
            | Const::TypeInfo(ty)
            | Const::SchemaInfo(ty) => self.ty(ty),
            Const::NeedsDrop(ty) | Const::IsCopy(ty) => {
                self.ty(ty);
                if !ty.has_param() {
                    let env = self.types;
                    let answer = match c {
                        Const::NeedsDrop(ty) => needs_drop(ty, env),
                        Const::IsCopy(ty) => env.is_copy(ty),
                        _ => false,
                    };
                    *c = Const::Bool(answer);
                }
            }
            Const::TypeId(_) | Const::TypeName(_) => {
                let id = matches!(c, Const::TypeId(_));
                let (Const::TypeId(ty) | Const::TypeName(ty)) = c else { return };
                self.ty(ty);
                if !ty.has_param() {
                    let answer = type_const(id, ty, self.types);
                    *c = answer;
                }
            }
            Const::StaticBlock(_)
            | Const::ConstData(_)
            | Const::StaticData(_)
            | Const::Counters(_) => {}
            Const::ConstBlock(_, ts) => ts.iter_mut().for_each(|t| self.ty(t)),
            Const::Fn(_, ts) | Const::VariantCtor(_, ts, _) => {
                ts.iter_mut().for_each(|t| self.ty(t))
            }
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
pub fn subst_body(body: &Body, targs: &[Ty], env: &Env) -> Result<Body, (String, Span)> {
    let mut out = body.clone();
    out.generics.clear();
    let s = Subst { targs, env: body.projections.then_some(env), types: env };
    for local in &mut out.locals {
        s.ty(&mut local.ty);
    }
    // An instance for a `dyn` type: pointers to it are two words, which changes what a
    // few operations on them are.
    let dynamic = targs.iter().any(Ty::has_dyn);
    // the relational operators whose types are known now: what each block goes on to compute
    let mut tests = Vec::new();
    let Body { locals, blocks, .. } = &mut out;
    for (index, block) in blocks.iter_mut().enumerate() {
        for (stmt, span) in block.stmts.iter_mut().zip(block.spans.iter().copied()) {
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
                Rvalue::Use(op)
                | Rvalue::UnOp(_, op)
                | Rvalue::DataPtr(op)
                | Rvalue::Repeat(op, _) => s.operand(op),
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
                Rvalue::Unsize(op, from, to) => {
                    s.operand(op);
                    s.ty(from);
                    s.ty(to);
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
                        return Err((
                            format!(
                                "`{}` works on {wanted}, not on a `{}`",
                                op.name(),
                                env.display(ty, &[])
                            ),
                            span,
                        ));
                    }
                }
                Rvalue::Simd { ty, args, .. } => {
                    args.iter_mut().for_each(|a| s.operand(a));
                    s.ty(ty);
                }
                Rvalue::Atomic { op, ty, ptr, args } => {
                    s.operand(ptr);
                    args.iter_mut().for_each(|a| s.operand(a));
                    s.ty(ty);
                    // generic code is judged here, where the type is known
                    if let Some(wanted) = op.problem(ty) {
                        return Err((
                            format!(
                                "`{}` works on {wanted}, not on a `{}`",
                                op.name(),
                                env.display(ty, &[])
                            ),
                            span,
                        ));
                    }
                }
                Rvalue::Aggregate { ty, fields, .. } => {
                    s.ty(ty);
                    fields.iter_mut().for_each(|f| s.operand(f));
                }
                Rvalue::Array(elems) => elems.iter_mut().for_each(|f| s.operand(f)),
                Rvalue::Ref(_)
                | Rvalue::Discriminant(_)
                | Rvalue::Len(_)
                | Rvalue::FrameAddress => {}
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
            Term::Call { callee, args, dest, target } => {
                match callee {
                    Callee::Order(op, ty) => {
                        s.ty(ty);
                        args.iter_mut().for_each(|a| s.operand(a));
                        let Some(ordering) = env.core_type("Ordering") else {
                            return Err((
                                "the core library has no `Ordering`".into(),
                                block.term_span,
                            ));
                        };
                        let span = block.term_span;
                        let unordered = crate::glue::may_be_unordered(ty, env);
                        let mut local = |ty: Ty| {
                            locals.push(LocalDecl { ty, name: None, span });
                            locals.len() as LocalIdx - 1
                        };
                        let test = crate::build::order_test(
                            *op, ty, unordered, ordering, dest, &mut local,
                        );
                        *callee = test.callee;
                        *dest = Place::local(test.answer);
                        tests.push((index, *target, test.stmts));
                        continue;
                    }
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
                                let method =
                                    env.fn_sig(*id).map_or("a method", |sig| sig.name.as_str());
                                let shown = env.display(&Ty::Dyn(d.clone()), &[]);
                                let message = format!(
                                    "`{method}` has no `self`, so no value says which code to run: it cannot be \
                                     called for `{shown}`"
                                );
                                return Err((message, block.term_span));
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
                                return Err((
                                    "internal error: a `dyn` value that is not held anywhere"
                                        .into(),
                                    span,
                                ));
                            };
                            args[0] = data;
                            *callee = Callee::Ptr(function);
                            continue;
                        }
                        *callee = trait_method(*id, ts, env)
                            .map_err(|message| (message, block.term_span))?;
                        continue;
                    }
                    Callee::Ptr(op) | Callee::Value(op) => s.operand(op),
                    Callee::Glue(_, ty) => s.ty(ty),
                    Callee::ConstAssert(_) => {}
                }
                args.iter_mut().for_each(|a| s.operand(a));
            }
            _ => {}
        }
    }
    // the statements go at the start of the block the call goes on to, or in a block of their
    // own when something else goes there too
    let mut entries = vec![0u32; if tests.is_empty() { 0 } else { out.blocks.len() }];
    if !tests.is_empty() {
        for block in &out.blocks {
            block.term.successors().iter().for_each(|b| entries[*b as usize] += 1);
        }
    }
    for (index, after, stmts) in tests {
        let span = out.blocks[index].term_span;
        let spans = vec![span; stmts.len()];
        match after {
            Some(after) if entries[after as usize] == 1 => {
                let block = &mut out.blocks[after as usize];
                block.stmts.splice(0..0, stmts);
                block.spans.splice(0..0, spans);
            }
            _ => {
                let next = out.blocks.len() as BlockIdx;
                let Term::Call { target, .. } = &mut out.blocks[index].term else {
                    unreachable!("an operator is a call")
                };
                *target = Some(next);
                let term = after.map_or(Term::Unreachable, Term::Goto);
                out.blocks.push(Block { stmts, spans, term, term_span: span });
            }
        }
    }
    crate::passes::fold_const_branches(&mut out, None, None);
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
                LangTrait::Drop | LangTrait::AsStr | LangTrait::AsSlice | LangTrait::AsMutSlice => {
                    return missing();
                }
            };
            Ok(Callee::Glue(glue, targs[0].clone()))
        }
        Method::Later | Method::Dynamic | Method::Missing => missing(),
    }
}

/// A type of a signature for type arguments, as code has it: the type behind an `impl Trait`,
/// and an associated type as the arguments say what it is.
fn sig_ty(env: &Env, sig: &FnSig, ty: &Ty, targs: &[Ty]) -> Ty {
    let ty = ty.subst(targs);
    let ty = env.reveal(&ty);
    if sig.has_proj || !sig.opaques.is_empty() {
        ebe_sema::traits::normalize(env, &[], None, &ty)
    } else {
        ty.into_owned()
    }
}

/// The parameter and result types of a function or variant constructor, as its pointers
/// have them.
fn value_signature(inst: &Instance, env: &Env) -> Option<(Vec<Ty>, Ty)> {
    match inst {
        Instance::Fn(id, targs) => {
            let sig = env.fn_sig(*id)?;
            let at = |ty: &Ty| sig_ty(env, sig, ty, targs);
            Some((sig.params.iter().map(|p| at(&p.1)).collect(), at(&sig.ret)))
        }
        Instance::Ctor(adt, targs, variant) => {
            let adt_def = env.adt(*adt)?;
            let params = adt_def.fields(*variant).iter().map(|f| f.ty.subst(targs)).collect();
            Some((params, Ty::Adt(*adt, targs.clone())))
        }
        _ => None,
    }
}

/// What the address of a function or variant constructor is: the function itself, or its
/// C entry when the function's type is C-shaped. A C function is called the C way already.
pub fn fn_value(inst: Instance, env: &Env) -> Instance {
    let is_extern =
        matches!(&inst, Instance::Fn(id, _) if env.fn_sig(*id).is_some_and(|s| s.is_extern));
    match value_signature(&inst, env) {
        Some((params, ret)) if !is_extern && ebe_sema::scope::c_shaped(env, &params, &ret) => {
            Instance::CEntry(Box::new(inst))
        }
        _ => inst,
    }
}

/// Every other function a concrete body refers to.
pub fn references(body: &Body, env: &Env) -> Vec<Instance> {
    let mut out = Vec::new();
    each_reference(body, env, &mut |inst, _| out.push(inst));
    let mut seen: HashSet<Instance> = HashSet::with_capacity(out.len());
    out.retain(|inst| seen.insert(inst.clone()));
    out
}

/// Where a concrete body first refers to an instance.
fn reference_span(body: &Body, env: &Env, wanted: &Instance) -> Option<Span> {
    let mut found = None;
    each_reference(body, env, &mut |inst, span| {
        if found.is_none() && inst == *wanted {
            found = Some(span);
        }
    });
    found
}

fn const_refs(c: &Const, env: &Env, span: Span, out: &mut impl FnMut(Instance, Span)) {
    match c {
        Const::Fn(id, targs) => out(fn_value(Instance::Fn(*id, targs.clone()), env), span),
        Const::Closure { def, targs, params, ret } => out(
            Instance::Closure {
                def: *def,
                targs: targs.clone(),
                params: params.clone(),
                ret: ret.clone(),
            },
            span,
        ),
        Const::VariantCtor(adt, targs, v) => {
            out(fn_value(Instance::Ctor(*adt, targs.clone(), *v), env), span)
        }
        Const::TypeInfo(ty) => out(Instance::TypeInfo(ty.clone()), span),
        Const::SchemaInfo(ty) => out(Instance::SchemaInfo(ty.clone()), span),
        Const::ApiInfo(id) => out(Instance::ApiInfo(*id), span),
        Const::Vtable(ty, dynamic) => out(Instance::Vtable(ty.clone(), dynamic.clone()), span),
        Const::StaticBlock(id) => out(Instance::Static(*id), span),
        Const::ConstData(id) => out(Instance::ConstData(*id), span),
        Const::ConstBlock(id, targs) => out(Instance::ConstBlock(*id, targs.clone()), span),
        Const::StaticData(id) => out(Instance::StaticData(*id), span),
        Const::AppInfo(field) => out(Instance::AppInfo(*field), span),
        _ => {}
    }
}

fn operand_refs(op: &Operand, env: &Env, span: Span, out: &mut impl FnMut(Instance, Span)) {
    if let Operand::Const(c) = op {
        const_refs(c, env, span, out);
    }
}

/// Every reference of a concrete body to another instance, in the body's order, with the
/// place in the source of the statement that makes it.
fn each_reference(body: &Body, env: &Env, out: &mut impl FnMut(Instance, Span)) {
    for block in &body.blocks {
        for (index, stmt) in block.stmts.iter().enumerate() {
            let Stmt::Assign(_, rv) = stmt else { continue };
            let span = block.spans.get(index).copied().unwrap_or(block.term_span);
            match rv {
                Rvalue::Use(op)
                | Rvalue::UnOp(_, op)
                | Rvalue::DataPtr(op)
                | Rvalue::Repeat(op, _)
                | Rvalue::Cast(op, _, _) => operand_refs(op, env, span, out),
                Rvalue::Unsize(op, from, to) => {
                    operand_refs(op, env, span, out);
                    // the table of a `dyn` value is found in the table that it has
                    if !matches!(from, Ty::Dyn(_)) {
                        out(Instance::Vtable(from.clone(), to.clone()), span);
                    }
                }
                Rvalue::BinOp(_, a, b) => {
                    operand_refs(a, env, span, out);
                    operand_refs(b, env, span, out);
                }
                Rvalue::MakeSlice { ptr, len } => {
                    operand_refs(ptr, env, span, out);
                    operand_refs(len, env, span, out);
                }
                Rvalue::PtrOffset { ptr, offset, .. } => {
                    operand_refs(ptr, env, span, out);
                    operand_refs(offset, env, span, out);
                }
                Rvalue::Atomic { ptr, args, .. } => {
                    operand_refs(ptr, env, span, out);
                    args.iter().for_each(|a| operand_refs(a, env, span, out));
                }
                Rvalue::Int { args, .. } | Rvalue::Simd { args, .. } => {
                    args.iter().for_each(|a| operand_refs(a, env, span, out))
                }
                Rvalue::Aggregate { fields, .. } => {
                    fields.iter().for_each(|f| operand_refs(f, env, span, out))
                }
                Rvalue::Array(elems) => elems.iter().for_each(|f| operand_refs(f, env, span, out)),
                Rvalue::Ref(_)
                | Rvalue::Discriminant(_)
                | Rvalue::Len(_)
                | Rvalue::FrameAddress => {}
            }
        }
        let span = block.term_span;
        match &block.term {
            Term::Switch { value, .. } => operand_refs(value, env, span, out),
            Term::Call { callee, args, .. } => {
                match callee {
                    Callee::Fn(id, targs) => out(Instance::Fn(*id, targs.clone()), span),
                    // only in generic code, which is instantiated before it is looked at
                    Callee::TraitFn(..) | Callee::Order(..) => {}
                    Callee::Ptr(op) | Callee::Value(op) => operand_refs(op, env, span, out),
                    Callee::Glue(kind, ty) => out(Instance::Glue(*kind, ty.clone()), span),
                    Callee::ConstAssert(_) => {}
                }
                args.iter().for_each(|a| operand_refs(a, env, span, out));
            }
            Term::Drop { place, .. } => {
                let ty = place_ty(&body.locals, place, env);
                if needs_drop(&ty, env) {
                    out(Instance::Glue(Glue::Drop, ty), span);
                }
            }
            _ => {}
        }
    }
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
    /// What the body refers to (deduplicated).
    refs: Vec<Instance>,
    /// A fingerprint of the body, which the engine works out once.
    pub fingerprint: OnceLock<[u8; 32]>,
    /// A fingerprint of the body without its positions in the source, which a hot build
    /// works out once.
    pub code_hash: OnceLock<[u8; 32]>,
    /// `#[optimize]` of the function, or of the function a closure is written in.
    optimize: OnceLock<Option<ebe_sema::item_tree::Optimize>>,
}

impl Made {
    pub fn new(body: Body, env: &Env) -> Self {
        let refs = references(&body, env);
        Made {
            body,
            refs,
            fingerprint: OnceLock::new(),
            code_hash: OnceLock::new(),
            optimize: OnceLock::new(),
        }
    }

    pub fn optimize(&self, env: &Env) -> Option<ebe_sema::item_tree::Optimize> {
        *self.optimize.get_or_init(|| {
            let written_in = ebe_sema::hir::closure_owner(self.body.def).unwrap_or(self.body.def);
            env.fn_sig(written_in).and_then(|sig| sig.optimize)
        })
    }
}

/// A generated static (vtable, type info, constant aggregate, static block) with cached
/// references and fingerprint.
#[derive(Debug)]
pub struct MadeStatic {
    pub data: Static,
    refs: Vec<Instance>,
    pub fingerprint: OnceLock<[u8; 32]>,
}

impl MadeStatic {
    pub fn new(data: Static, refs: Vec<Instance>) -> Self {
        MadeStatic { data, refs, fingerprint: OnceLock::new() }
    }
}

/// Snapshot of the last `collect` result for the no-ref-change fast path on body edits.
struct LastCollected {
    roots: Vec<Instance>,
    whole_defs: Vec<DefId>,
    app: AppInfo,
    generic_fps: Vec<(DefId, [u8; 32])>,
    collected: Collected,
}

/// What `collect` worked out, for the next build of the same program: while no package's
/// interface changes (or an individual item's recorded dependencies still match), an
/// instance whose body is the same is reused, and so is what a body refers to.
type RefsByDef = HashMap<DefId, ([u8; 32], [u8; 32], Arc<Vec<Instance>>)>;

#[derive(Default)]
pub struct MonoCache {
    /// The interfaces of every package the last collection was worked out against.
    global: [u8; 32],
    /// Global traits/impls hash of the last collection.
    impls_hash: [u8; 32],
    /// What the body of each checked function refers to, by `(body_fp, file_checked_fp)`.
    refs: RefsByDef,
    /// Generated functions, with the generic body fingerprint, recorded `Env` dependencies,
    /// symbol and code.
    made: MadeByInstance,
    /// Generated statics (except `AppInfo`), with recorded `Env` dependencies.
    statics: StaticByInstance,
    /// Complete output of the last collection, reused directly when no body changed its
    /// reference set and no generic template changed.
    last: Option<LastCollected>,
}

/// What a generated function or static was made from, besides the instance itself.
struct Rests {
    /// What it read of the declarations.
    declared: Dependencies,
    /// The bodies that were run while compiling to make it, with their fingerprints.
    ran: Reads,
}

/// Bodies by their definitions, with their fingerprints.
type Reads = Vec<(DefId, [u8; 32])>;

/// Run `work`, and say which bodies it asked `body_of` for, which is how what runs code
/// while compiling gets at it.
fn running<'b, T>(
    body_of: &(dyn Fn(DefId) -> Option<&'b Body> + Sync),
    fingerprint_of: &(dyn Fn(DefId) -> Option<([u8; 32], [u8; 32])> + Sync),
    work: impl FnOnce(&dyn Fn(DefId) -> Option<&'b Body>) -> T,
) -> (T, Reads) {
    let ran: RefCell<BTreeMap<DefId, [u8; 32]>> = RefCell::default();
    let tracked = |def: DefId| {
        if let Some((fp, _)) = fingerprint_of(def) {
            ran.borrow_mut().insert(def, fp);
        }
        body_of(def)
    };
    let done = work(&tracked);
    (done, ran.into_inner().into_iter().collect())
}

/// Generated functions by instance: generic body fingerprint, what they rest on,
/// symbol, and code.
type MadeByInstance = HashMap<Instance, (Option<[u8; 32]>, Rests, String, Arc<Made>)>;
type StaticByInstance = HashMap<Instance, (Rests, Arc<MadeStatic>)>;

/// Type arguments nested deeper than this are taken for a generic function that calls itself
/// with ever larger types (`f::<Vec<T>>` inside `f<T>`), which has no finite set of instances.
pub(crate) const MAX_TYPE_DEPTH: usize = 64;

/// Instances that can be named but not generated.
fn check_instance(inst: &Instance, env: &Env) -> Result<(), String> {
    let tys: &[Ty] = match inst {
        Instance::Fn(_, targs) | Instance::Closure { targs, .. } | Instance::Ctor(_, targs, _) => {
            targs
        }
        Instance::Glue(_, ty)
        | Instance::TypeInfo(ty)
        | Instance::SchemaInfo(ty)
        | Instance::Vtable(ty, _) => std::slice::from_ref(ty),
        Instance::CEntry(inner) => return check_instance(inner, env),
        Instance::Main
        | Instance::Static(_)
        | Instance::ConstData(_)
        | Instance::StaticData(_)
        | Instance::AppInfo(_)
        | Instance::ApiInfo(_) => return Ok(()),
        Instance::ConstBlock(_, targs) => targs,
    };
    if tys.iter().any(|t| t.depth() > MAX_TYPE_DEPTH) {
        let what = match inst {
            Instance::Fn(id, _) => {
                env.fn_sig(*id).map_or(String::new(), |s| format!("`{}`", s.name))
            }
            Instance::Closure { .. } => "a closure".to_string(),
            Instance::Glue(_, ty) => format!("`{}`", env.display(ty, &[])),
            Instance::Ctor(..) => String::new(),
            Instance::TypeInfo(ty) => format!("the description of `{}`", env.display(ty, &[])),
            Instance::SchemaInfo(ty) => format!("the OpenAPI schema of `{}`", env.display(ty, &[])),
            Instance::Vtable(ty, _) => format!("the method table of `{}`", env.display(ty, &[])),
            _ => String::new(),
        };
        let why = match inst {
            Instance::TypeInfo(_) | Instance::SchemaInfo(_) => {
                "a type that holds itself with a larger type argument each time"
            }
            _ => "a generic function that calls itself with a larger type argument each time",
        };
        return Err(format!(
            "reached the instantiation limit while instantiating {what}: {why} has no end"
        ));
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
    if let Instance::Glue(
        kind @ (Glue::Eq | Glue::Cmp | Glue::PartialCmp | Glue::Hash | Glue::Clone),
        ty,
    ) = inst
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
    // An impl of `Eq`, `Fmt` and the like that asks something of its type parameters is for
    // the types that have it. What it asks in terms of those traits themselves shows where
    // the parts are compared or printed in turn; the rest is looked at here.
    if let Instance::Glue(kind, ty @ Ty::Adt(id, targs)) = inst
        && let Some(adt) = env.adt(*id)
    {
        let (method, name, what) = match kind {
            Glue::Eq => (adt.hooks.eq, "Eq", "compare values"),
            Glue::Cmp | Glue::PartialCmp => (adt.hooks.cmp, "Ord", "order values"),
            Glue::Hash => (adt.hooks.hash, "Hash", "hash a value"),
            Glue::Fmt | Glue::Debug => (adt.hooks.fmt, "Fmt", "print a value"),
            Glue::Clone => (adt.hooks.clone, "Clone", "clone a value"),
            Glue::Drop => (None, "Drop", ""),
        };
        let imp = method
            .and_then(|m| env.fn_sig(m))
            .and_then(|sig| sig.trait_impl)
            .and_then(|i| env.impl_def(i));
        for bound in imp.map_or(&[][..], |imp| &imp.bounds) {
            if env.lang_trait(bound.trait_ref.trait_id).is_some() {
                continue;
            }
            let bound = bound.subst(targs);
            let asked = ebe_sema::traits::normalize(env, &[], None, &bound.ty);
            if let Some(failed) = ebe_sema::traits::unmet(env, &[], None, &asked, &bound.trait_ref)
            {
                let needs = env.display_trait(&bound.trait_ref, &[]);
                if ebe_sema::traits::gave_up() {
                    return Err(ebe_sema::traits::gave_up_message(
                        &env.display(&asked, &[]),
                        &needs,
                    ));
                }
                let mut message = format!(
                    "cannot {what} of type `{}`: the impl of `{name}` for it needs `{}` to implement `{needs}`",
                    env.display(ty, &[]),
                    env.display(&asked, &[]),
                );
                if failed.ty != asked || failed.trait_ref != bound.trait_ref {
                    message.push_str(&format!(
                        ", and `{}` does not implement `{}`",
                        env.display(&failed.ty, &[]),
                        env.display_trait(&failed.trait_ref, &[])
                    ));
                }
                return Err(message);
            }
        }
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
    if let Instance::TypeInfo(ty) | Instance::SchemaInfo(ty) = inst {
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
#[derive(Debug, Clone, Default)]
pub struct Collected {
    /// Generated functions, by symbol.
    pub fns: Arc<BTreeMap<String, Item>>,
    /// Generated read-only data, by symbol.
    pub statics: Arc<BTreeMap<String, Arc<MadeStatic>>>,
    /// The functions and closures that are not generic and belong to the program: the ones
    /// compiled whole and the ones something reaches. They are compiled with their files.
    pub live: Arc<BTreeSet<DefId>>,
}

/// Two instances must never share a symbol: for the description of a type the address is the
/// type's identity, and for a function the wrong body would be linked. Symbols of generated
/// instances carry a hash of their types, so this guards against two types hashing alike.
fn claim(
    owners: &mut HashMap<String, Instance>,
    symbol: &str,
    inst: &Instance,
) -> Result<(), String> {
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

/// An instance that cannot be made, and how the program comes to need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonoError {
    pub message: String,
    /// The uses that lead to the instance, from the one in code that is not generic (or the
    /// first one known) to the one that needs the instance itself. Empty when nothing in a
    /// source file asks for it.
    pub trace: Vec<Use>,
    /// The operation that failed, in the file of the first use, when that is not the use.
    pub note: Option<Span>,
}

/// A result that does not fit in an initializer, said at the constant with the operation noted,
/// as for any constant. Other failures are told by the uses that lead to them.
fn at_constant<'b>(
    message: &str,
    inst: &Instance,
    fault: &ConstFailure,
    env: &Env,
    body_of: &dyn Fn(DefId) -> Option<&'b Body>,
) -> Option<MonoError> {
    let (Instance::ConstData(id) | Instance::ConstBlock(id, _) | Instance::StaticData(id)) = inst
    else {
        return None;
    };
    if !message.starts_with(crate::const_eval::OUT_OF_RANGE) {
        return None;
    }
    let body = body_of(*id).filter(|body| !body.lines.file.is_empty())?;
    let operation = fault.at.filter(|(file, _)| *file == id.file).map(|(_, span)| span);
    // a `const` block has no name to point at
    let name =
        env.scope_of(id.file).and_then(|scope| scope.def_info.get(id)).map(|info| info.name_span);
    let span = name.or(operation).unwrap_or(body.span);
    let mut message = message.to_string();
    if operation.is_none() && !fault.within.is_empty() {
        message.push_str(&format!("\n  the operation that fails is in `{}`", fault.within));
    }
    let (file, line) = (body.lines.file.clone(), body.lines.line_of(span.0));
    let constant = Use { file, line, span, within: String::new(), uses: String::new() };
    Some(MonoError { message, trace: vec![constant], note: operation.filter(|at| *at != span) })
}

/// One use on the way to an instance that cannot be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The logical name of the file the use is in (`src/main.ebe`), and its line.
    pub file: String,
    pub line: u32,
    pub span: Span,
    /// The function the use is in, as a message names it, with its type arguments:
    /// "`dup<Handle>`".
    pub within: String,
    /// What is used there, named the same way: "`dup<Handle>`", "to clone a `Handle`". Empty
    /// for the place inside the instance itself where the problem is.
    pub uses: String,
}

/// What first asked for an instance.
enum Origin {
    /// What the program starts from.
    Root,
    /// The body of a function that is not generic.
    Body(DefId),
    /// A generated function or piece of data.
    Made(Instance),
}

/// An instance as a message names it: "`dup<Handle>`", "`Vec<Handle>::clone`", "to clone a
/// `Handle`".
fn describe(inst: &Instance, env: &Env) -> String {
    let list =
        |targs: &[Ty]| targs.iter().map(|t| env.display(t, &[])).collect::<Vec<_>>().join(", ");
    let shown = |ty: &Ty| env.display(ty, &[]);
    match inst {
        Instance::Fn(id, targs) => match env.fn_sig(*id) {
            Some(sig) => match &sig.self_ty {
                Some(self_ty) => format!("`{}::{}`", shown(&self_ty.subst(targs)), sig.name),
                None if targs.is_empty() => format!("`{}`", sig.name),
                None => format!("`{}<{}>`", sig.name, list(targs)),
            },
            None => "a function".to_string(),
        },
        Instance::Closure { def, .. } => {
            match ebe_sema::hir::closure_owner(*def).and_then(|owner| env.fn_sig(owner)) {
                Some(sig) => format!("a closure in `{}`", sig.name),
                None => "a closure".to_string(),
            }
        }
        Instance::Glue(kind, ty) => {
            let what = match kind {
                Glue::Eq => "to compare two",
                Glue::Cmp | Glue::PartialCmp => "to order two",
                Glue::Hash => "to hash a",
                Glue::Fmt | Glue::Debug => "to print a",
                Glue::Clone => "to clone a",
                Glue::Drop => "to drop a",
            };
            format!("{what} `{}`", shown(ty))
        }
        Instance::Ctor(adt, targs, variant) => {
            let ty = shown(&Ty::Adt(*adt, targs.clone()));
            match env.adt(*adt).map(|a| &a.kind) {
                Some(AdtKind::Enum(variants))
                    if variant.is_some_and(|v| (v as usize) < variants.len()) =>
                {
                    format!("`{ty}::{}`", variants[variant.unwrap_or_default() as usize].name)
                }
                _ => format!("`{ty}`"),
            }
        }
        Instance::Main => "`main`".to_string(),
        Instance::TypeInfo(ty) => format!("the description of `{}`", shown(ty)),
        Instance::SchemaInfo(ty) => format!("the OpenAPI schema of `{}`", shown(ty)),
        Instance::ApiInfo(id) => {
            env.api(*id).map_or("an API contract".to_string(), |a| format!("`api {}`", a.name))
        }
        Instance::Vtable(ty, dynamic) => {
            format!("the method table of `{}` as `{}`", shown(ty), shown(dynamic))
        }
        Instance::Static(id) => {
            env.static_sig(*id).map_or("a static".to_string(), |s| format!("`{}`", s.name))
        }
        Instance::ConstData(id) => {
            env.const_sig(*id).map_or("a constant".to_string(), |c| format!("`{}`", c.name))
        }
        Instance::ConstBlock(id, targs) => match env.const_sig(*id) {
            Some(sig) => match (sig.of_trait.and_then(|t| env.trait_def(t)), targs.first()) {
                (Some(tr), Some(ty)) => {
                    format!("`{}::{}` of `{}`", tr.name, sig.name, env.display(ty, &[]))
                }
                _ => format!("the constant `{}`", sig.name),
            },
            None => "a `const` block".to_string(),
        },
        Instance::StaticData(id) => {
            env.static_sig(*id).map_or("a static".to_string(), |s| format!("`{}`", s.name))
        }
        Instance::AppInfo(_) => "the program's metadata".to_string(),
        Instance::CEntry(inner) => describe(inner, env),
    }
}

/// Names of the instances a non-generic body asks for: what instantiating its generic code
/// depends on. Arithmetic and literals between those calls do not appear, so a cache of
/// instantiation errors can keep them across edits that change only those.
pub fn instantiation_symbols(body: &Body, env: &Env) -> Vec<String> {
    let refs = references(body, env);
    let mut names: Vec<String> = refs.iter().map(|inst| inst.symbol(env)).collect();
    names.sort();
    names.dedup();
    names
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
///
/// What cannot be made (a clone of a type that has none, the description of a type that is
/// not `#[reflect]`) does not stop the collection: every such instance is reported, each
/// with the uses that lead to it.
#[allow(clippy::too_many_arguments)]
pub fn collect<'b>(
    roots: &[Instance],
    whole: &[&'b Body],
    body_of: &(dyn Fn(DefId) -> Option<&'b Body> + Sync),
    fingerprint_of: &(dyn Fn(DefId) -> Option<([u8; 32], [u8; 32])> + Sync),
    env: &Env,
    lang: &GlueLang,
    app: &AppInfo,
    cache: &mut MonoCache,
    global: [u8; 32],
) -> Result<Collected, Vec<MonoError>> {
    let same_global = cache.global == global;
    let same_impls = cache.impls_hash == env.global_impls_hash();

    // Fast path: when interfaces, roots, app metadata, whole-def set, and instantiated
    // generic templates are unchanged, check whether any edited non-generic body changed its
    // deduplicated reference set. For ordinary body edits this skips the full reachability
    // walk completely.
    if same_global
        && let Some(last) = &cache.last
        && last.roots == roots
        && last.app == *app
        && last.whole_defs.len() == whole.len()
        && last.whole_defs.iter().zip(whole.iter()).all(|(d, b)| *d == b.def)
    {
        let generics_unchanged = last
            .generic_fps
            .iter()
            .all(|(def, fp)| fingerprint_of(*def).is_some_and(|(body_fp, _)| body_fp == *fp));
        if generics_unchanged {
            let mut updated_fps: Vec<(DefId, [u8; 32], [u8; 32])> = Vec::new();
            let mut refs_unchanged = true;
            for &def in last.collected.live.iter() {
                let Some((body_fp, file_fp)) = fingerprint_of(def) else { continue };
                if let Some((old_body_fp, _, old_refs)) = cache.refs.get(&def) {
                    if *old_body_fp == body_fp {
                        continue;
                    }
                    let Some(body) = body_of(def) else {
                        refs_unchanged = false;
                        break;
                    };
                    let current = references(body, env);
                    if current == **old_refs {
                        updated_fps.push((def, body_fp, file_fp));
                    } else {
                        refs_unchanged = false;
                        break;
                    }
                } else {
                    refs_unchanged = false;
                    break;
                }
            }
            if refs_unchanged {
                for (def, body_fp, file_fp) in updated_fps {
                    if let Some(entry) = cache.refs.get_mut(&def) {
                        entry.0 = body_fp;
                        entry.1 = file_fp;
                    }
                }
                return Ok(last.collected.clone());
            }
        }
    }

    let old_refs = std::mem::take(&mut cache.refs);
    let mut old_made = std::mem::take(&mut cache.made);
    let mut old_statics = std::mem::take(&mut cache.statics);
    let old_last = cache.last.take();
    cache.global = global;
    cache.impls_hash = env.global_impls_hash();
    let mut new_refs: RefsByDef = HashMap::with_capacity(old_refs.len());
    let mut new_made: MadeByInstance = HashMap::with_capacity(old_made.len());
    let mut new_statics: StaticByInstance = HashMap::with_capacity(old_statics.len());
    let mut generic_fps: Vec<(DefId, [u8; 32])> = Vec::new();
    let mut seen_generic: HashSet<DefId> = HashSet::new();
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    let mut statics: BTreeMap<String, Arc<MadeStatic>> = BTreeMap::new();
    // found the first time a type is described; most programs never need it
    let mut reflect_lang: Option<ReflectLang> = None;
    let mut schema_lang: Option<SchemaLang> = None;
    let mut owners: HashMap<String, Instance> = HashMap::new();
    // each instance met, with what asked for it first (an index into `origins`)
    let mut seen: HashMap<Instance, u32> = HashMap::with_capacity(old_made.len() + whole.len());
    let mut origins: Vec<Origin> = vec![Origin::Root];
    let mut work: Vec<(Instance, u32)> = roots.iter().map(|inst| (inst.clone(), 0)).collect();
    let mut live: BTreeSet<DefId> = BTreeSet::new();
    // what could not be made: the message, the place of the problem in the generic body the
    // instance is made from when it is in one, and the instance
    let mut failed: Vec<(String, Option<Span>, Option<Instance>)> = Vec::new();
    // where the initializers of constants failed, by their instance
    let faults: Mutex<HashMap<Instance, ConstFailure>> = Mutex::default();

    // Extract references for a batch of bodies, reusing cached reference sets and running
    // uncached scans across all cores when the batch is large enough to amortise thread sync.
    let collect_refs_batch = |bodies: &[&Body],
                              new_refs: &mut RefsByDef,
                              origins: &mut Vec<Origin>,
                              work: &mut Vec<(Instance, u32)>| {
        let mut results: Vec<Option<Arc<Vec<Instance>>>> = vec![None; bodies.len()];
        let mut uncached: Vec<UncachedRef<'_>> = Vec::new();
        for (idx, body) in bodies.iter().enumerate() {
            let fps = fingerprint_of(body.def);
            if let Some((body_fp, file_fp)) = fps
                && !old_refs.is_empty()
            {
                if let Some((_, _, refs)) = new_refs.get(&body.def) {
                    results[idx] = Some(refs.clone());
                    continue;
                }
                if let Some((old_body, old_file, refs)) = old_refs.get(&body.def)
                    && *old_body == body_fp
                    && (same_global || (same_impls && *old_file == file_fp))
                {
                    new_refs.insert(body.def, (body_fp, file_fp, refs.clone()));
                    results[idx] = Some(refs.clone());
                    continue;
                }
            }
            uncached.push(UncachedRef { idx, body, fps });
        }
        if uncached.len() >= 32 {
            let computed = par_map(&uncached, |entry| Arc::new(references(entry.body, env)));
            for (entry, refs) in uncached.into_iter().zip(computed) {
                if let Some((body_fp, file_fp)) = entry.fps {
                    new_refs.insert(entry.body.def, (body_fp, file_fp, refs.clone()));
                }
                results[entry.idx] = Some(refs);
            }
        } else {
            for entry in uncached {
                let refs = Arc::new(references(entry.body, env));
                if let Some((body_fp, file_fp)) = entry.fps {
                    new_refs.insert(entry.body.def, (body_fp, file_fp, refs.clone()));
                }
                results[entry.idx] = Some(refs);
            }
        }
        for (idx, refs) in results.into_iter().enumerate() {
            let Some(refs) = refs else { continue };
            if refs.is_empty() {
                continue;
            }
            origins.push(Origin::Body(bodies[idx].def));
            let origin = origins.len() as u32 - 1;
            work.extend(refs.iter().map(|inst| (inst.clone(), origin)));
        }
    };

    for body in whole {
        live.insert(body.def);
        if body.const_asserts {
            let (result, ran) =
                running(body_of, fingerprint_of, |body_of| check_const_asserts(body, env, body_of));
            generic_fps.extend(ran.into_iter().filter(|(def, _)| seen_generic.insert(*def)));
            if let Err((msg, span)) = result {
                failed.push((msg, span, None));
            }
        }
    }
    collect_refs_batch(whole, &mut new_refs, &mut origins, &mut work);

    // a generated function from the last collection, if it was made from the same body and
    // its recorded environment reads still match
    let ran_the_same = |ran: &Reads| {
        ran.iter().all(|(def, fp)| fingerprint_of(*def).is_some_and(|(body_fp, _)| body_fp == *fp))
    };
    let mut reuse = |inst: &Instance,
                     from: Option<[u8; 32]>|
     -> Option<(Rests, String, Arc<Made>)> {
        if old_made.is_empty() {
            return None;
        }
        let (fp, rests, symbol, made) = old_made.remove(inst)?;
        if fp == from && (same_global || rests.declared.matches(env)) && ran_the_same(&rests.ran) {
            Some((rests, symbol, made))
        } else {
            None
        }
    };
    let mut reuse_static = |inst: &Instance| -> Option<(Rests, Arc<MadeStatic>)> {
        if old_statics.is_empty() {
            return None;
        }
        let (rests, made) = old_statics.remove(inst)?;
        if (same_global || rests.declared.matches(env)) && ran_the_same(&rests.ran) {
            Some((rests, made))
        } else {
            None
        }
    };

    // Process the reachability frontier in waves so independent generic instantiations,
    // compiler-derived glue, reflection tables, and library body scans run in parallel across
    // cores while merging deterministically in wave order.
    while !work.is_empty() {
        let wave = std::mem::take(&mut work);
        let mut reach_bodies: Vec<&Body> = Vec::new();
        let mut build_jobs: Vec<BuildJob<'b>> = Vec::new();
        let mut reused_fns: Vec<ReusedFn> = Vec::new();
        let mut reused_statics: Vec<(Instance, Option<Rests>, Arc<MadeStatic>)> = Vec::new();

        for (inst, origin) in wave {
            if seen.contains_key(&inst) {
                continue;
            }
            seen.insert(inst.clone(), origin);
            match &inst {
                Instance::Fn(id, targs) => {
                    let Some(sig) = env.fn_sig(*id) else {
                        failed.push((
                            "internal error: reference to an unknown function".into(),
                            None,
                            Some(inst),
                        ));
                        continue;
                    };
                    if sig.is_extern || targs.is_empty() {
                        if live.insert(*id)
                            && let Some(body) = body_of(*id)
                        {
                            reach_bodies.push(body);
                        }
                        continue;
                    }
                    let Some(generic) = body_of(*id) else {
                        let message = format!(
                            "function `{}` cannot be instantiated because it has errors",
                            sig.name
                        );
                        failed.push((message, None, Some(inst)));
                        continue;
                    };
                    if targs.iter().any(|t| t.has_param() || t.has_error()) {
                        let message = format!(
                            "could not determine the type arguments for a call to `{}`",
                            sig.name
                        );
                        failed.push((message, None, Some(inst)));
                        continue;
                    }
                    let from = fingerprint_of(*id).map(|(fp, _)| fp);
                    if let Some(fp) = from
                        && seen_generic.insert(*id)
                    {
                        generic_fps.push((*id, fp));
                    }
                    match reuse(&inst, from).filter(|_| from.is_some()) {
                        Some((deps, symbol, made)) => {
                            reused_fns.push((inst, from, deps, symbol, made))
                        }
                        None => build_jobs.push(BuildJob::Fn { inst, generic, from }),
                    }
                }
                Instance::Closure { def, targs, .. } => {
                    if targs.is_empty() {
                        if live.insert(*def)
                            && let Some(body) = body_of(*def)
                        {
                            reach_bodies.push(body);
                        }
                        continue;
                    }
                    let Some(generic) = body_of(*def) else {
                        failed.push((
                            "a closure cannot be instantiated because it has errors".into(),
                            None,
                            Some(inst),
                        ));
                        continue;
                    };
                    if targs.iter().any(|t| t.has_param() || t.has_error()) {
                        failed.push((
                            "could not determine the type arguments for a closure".into(),
                            None,
                            Some(inst),
                        ));
                        continue;
                    }
                    let from = fingerprint_of(*def).map(|(fp, _)| fp);
                    if let Some(fp) = from
                        && seen_generic.insert(*def)
                    {
                        generic_fps.push((*def, fp));
                    }
                    match reuse(&inst, from).filter(|_| from.is_some()) {
                        Some((deps, symbol, made)) => {
                            reused_fns.push((inst, from, deps, symbol, made))
                        }
                        None => build_jobs.push(BuildJob::Closure { inst, generic, from }),
                    }
                }
                Instance::Glue(..) | Instance::Ctor(..) | Instance::CEntry(..) => {
                    match reuse(&inst, None) {
                        Some((deps, symbol, made)) => {
                            reused_fns.push((inst, None, deps, symbol, made))
                        }
                        None => build_jobs.push(BuildJob::Synthesized(inst)),
                    }
                }
                Instance::Main => continue,
                Instance::AppInfo(field) => {
                    use ebe_sema::hir::AppField;
                    let value = match field {
                        AppField::Name => ConstValue::Str(app.name.clone()),
                        AppField::Id => ConstValue::Str(app.id.clone()),
                        AppField::Version => ConstValue::Str(app.version.clone()),
                        AppField::Organization => ConstValue::Str(app.organization.clone()),
                        AppField::Icon => match app.icon {
                            Some((hash, len)) => ConstValue::Include { hash, len },
                            None => ConstValue::Slice(Vec::new()),
                        },
                    };
                    let data = Static { symbol: inst.symbol(env), ty: field.ty(), value };
                    reused_statics.push((inst, None, Arc::new(MadeStatic::new(data, Vec::new()))));
                }
                Instance::Vtable(..)
                | Instance::ConstData(..)
                | Instance::ConstBlock(..)
                | Instance::StaticData(..)
                | Instance::Static(..) => match reuse_static(&inst) {
                    Some((deps, made)) => reused_statics.push((inst, Some(deps), made)),
                    None => build_jobs.push(BuildJob::Static(inst)),
                },
                Instance::TypeInfo(..) => match reuse_static(&inst) {
                    Some((deps, made)) => reused_statics.push((inst, Some(deps), made)),
                    None => {
                        if reflect_lang.is_none() {
                            match ReflectLang::find(env) {
                                Ok(found) => reflect_lang = Some(found),
                                Err(message) => {
                                    failed.push((message, None, Some(inst)));
                                    continue;
                                }
                            }
                        }
                        build_jobs.push(BuildJob::TypeInfo(inst));
                    }
                },
                Instance::SchemaInfo(..) | Instance::ApiInfo(..) => match reuse_static(&inst) {
                    Some((deps, made)) => reused_statics.push((inst, Some(deps), made)),
                    None => {
                        if schema_lang.is_none() {
                            match SchemaLang::find(env) {
                                Ok(found) => schema_lang = Some(found),
                                Err(message) => {
                                    failed.push((message, None, Some(inst)));
                                    continue;
                                }
                            }
                        }
                        if matches!(inst, Instance::SchemaInfo(..)) {
                            build_jobs.push(BuildJob::SchemaInfo(inst));
                        } else {
                            build_jobs.push(BuildJob::ApiInfo(inst));
                        }
                    }
                },
            }
        }

        if !reach_bodies.is_empty() {
            for body in &reach_bodies {
                if body.const_asserts {
                    let (result, ran) = running(body_of, fingerprint_of, |body_of| {
                        check_const_asserts(body, env, body_of)
                    });
                    generic_fps
                        .extend(ran.into_iter().filter(|(def, _)| seen_generic.insert(*def)));
                    if let Err((msg, span)) = result {
                        failed.push((msg, span, None));
                    }
                }
            }
            collect_refs_batch(&reach_bodies, &mut new_refs, &mut origins, &mut work);
        }

        // what a generated function or piece of data refers to is asked for by it
        let mut asked_by = |inst: &Instance, refs: &[Instance], work: &mut Vec<(Instance, u32)>| {
            if refs.is_empty() {
                return;
            }
            origins.push(Origin::Made(inst.clone()));
            let origin = origins.len() as u32 - 1;
            work.extend(refs.iter().map(|r| (r.clone(), origin)));
        };

        for (inst, from, deps, symbol, made) in reused_fns {
            generic_fps
                .extend(deps.ran.iter().copied().filter(|(def, _)| seen_generic.insert(*def)));
            if let Err(message) = claim(&mut owners, &symbol, &inst) {
                failed.push((message, None, None));
                continue;
            }
            asked_by(&inst, &made.refs, &mut work);
            new_made.insert(inst.clone(), (from, deps, symbol.clone(), made.clone()));
            items.insert(symbol.clone(), Item { instance: inst, symbol, made });
        }

        for (inst, deps, made) in reused_statics {
            if let Err(message) = claim(&mut owners, &made.data.symbol, &inst) {
                failed.push((message, None, None));
                continue;
            }
            asked_by(&inst, &made.refs, &mut work);
            statics.insert(made.data.symbol.clone(), made.clone());
            if let Some(deps) = deps {
                generic_fps
                    .extend(deps.ran.iter().copied().filter(|(def, _)| seen_generic.insert(*def)));
                new_statics.insert(inst, (deps, made));
            }
        }

        if !build_jobs.is_empty() {
            let rlang = reflect_lang.as_ref();
            let slang = schema_lang.as_ref();
            // runs an initializer, keeping where it failed
            let run =
                |inst: &Instance, work: &dyn Fn(&ConstStack) -> Result<ConstValue, String>| {
                    let stack = ConstStack::default();
                    let value = work(&stack);
                    if value.is_err()
                        && let Some(fault) = stack.fault.take()
                    {
                        faults
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .insert(inst.clone(), fault);
                    }
                    value
                };
            let run_job = |job: &BuildJob<'b>| -> Result<BuiltItem, (String, Option<Span>)> {
                let plain = |message: String| (message, None);
                match job {
                    BuildJob::Fn { inst, generic, from } => {
                        let Instance::Fn(_, targs) = inst else { unreachable!() };
                        let (built, deps) = Dependencies::record(env, || {
                            running(body_of, fingerprint_of, |body_of| {
                                check_instance(inst, env).map_err(plain)?;
                                let body = subst_body(generic, targs, env)
                                    .map_err(|(message, span)| (message, Some(span)))?;
                                check_const_asserts(&body, env, body_of)?;
                                let symbol = inst.symbol(env);
                                Ok::<_, (String, Option<Span>)>((
                                    symbol,
                                    Arc::new(Made::new(body, env)),
                                ))
                            })
                        });
                        let (built, ran) = built;
                        let (symbol, made) = built?;
                        let deps = Rests { declared: deps, ran };
                        Ok(BuiltItem::Fn { inst: inst.clone(), from: *from, deps, symbol, made })
                    }
                    BuildJob::Closure { inst, generic, from } => {
                        let Instance::Closure { targs, .. } = inst else { unreachable!() };
                        let (built, deps) = Dependencies::record(env, || {
                            running(body_of, fingerprint_of, |body_of| {
                                check_instance(inst, env).map_err(plain)?;
                                let body = subst_body(generic, targs, env)
                                    .map_err(|(message, span)| (message, Some(span)))?;
                                check_const_asserts(&body, env, body_of)?;
                                let symbol = inst.symbol(env);
                                Ok::<_, (String, Option<Span>)>((
                                    symbol,
                                    Arc::new(Made::new(body, env)),
                                ))
                            })
                        });
                        let (built, ran) = built;
                        let (symbol, made) = built?;
                        let deps = Rests { declared: deps, ran };
                        Ok(BuiltItem::Fn { inst: inst.clone(), from: *from, deps, symbol, made })
                    }
                    BuildJob::Synthesized(inst) => {
                        let (built, deps) = Dependencies::record(env, || {
                            check_instance(inst, env)?;
                            let body = match inst {
                                Instance::Glue(kind, ty) => glue::build(*kind, ty, env, lang),
                                Instance::Ctor(adt, targs, variant) => {
                                    glue::build_ctor(*adt, targs, *variant, env)
                                }
                                Instance::CEntry(inner) => glue::build_c_entry(inner, env, lang)?,
                                _ => unreachable!(),
                            };
                            let symbol = inst.symbol(env);
                            Ok::<_, String>((symbol, Arc::new(Made::new(body, env))))
                        });
                        let (symbol, made) = built.map_err(plain)?;
                        let deps = Rests { declared: deps, ran: Vec::new() };
                        Ok(BuiltItem::Fn { inst: inst.clone(), from: None, deps, symbol, made })
                    }
                    BuildJob::Static(inst) => {
                        let (built, deps) = Dependencies::record(env, || {
                            running(body_of, fingerprint_of, |body_of| match inst {
                                Instance::Vtable(ty, dynamic) => {
                                    check_instance(inst, env)?;
                                    if ty.has_param() || ty.has_error() {
                                        return Err("could not determine the type a `dyn` value is made from".into());
                                    }
                                    let data = crate::dynamic::vtable(ty, dynamic, env)?;
                                    let mut r = Vec::new();
                                    reflect::references(&data.value, &mut r);
                                    Ok::<_, String>(Arc::new(MadeStatic::new(data, r)))
                                }
                                Instance::ConstData(id) => {
                                    let Some(sig) = env.const_sig(*id) else {
                                        return Err(
                                            "internal error: reference to an unknown constant"
                                                .into(),
                                        );
                                    };
                                    let value = run(inst, &|stack| {
                                        const_of(*id, &[], env, body_of, stack)
                                    })?;
                                    let data = Static {
                                        symbol: inst.symbol(env),
                                        ty: sig.ty.clone(),
                                        value,
                                    };
                                    Ok(Arc::new(MadeStatic::new(data, Vec::new())))
                                }
                                Instance::ConstBlock(id, targs) => {
                                    // a constant says what type it is; a `const` block is its body
                                    let ty = match env.const_sig(*id) {
                                        Some(sig) => ebe_sema::traits::normalize(
                                            env,
                                            &[],
                                            None,
                                            &sig.ty.subst(targs),
                                        ),
                                        None => {
                                            let Some(src) = body_of(*id) else {
                                                return Err("internal error: missing body for `const` block".into());
                                            };
                                            let ret = src
                                                .locals
                                                .first()
                                                .map_or(Ty::Unit, |l| l.ty.clone());
                                            ret.subst(targs)
                                        }
                                    };
                                    let value = run(inst, &|stack| {
                                        const_of(*id, targs, env, body_of, stack)
                                    })?;
                                    let data = Static { symbol: inst.symbol(env), ty, value };
                                    Ok(Arc::new(MadeStatic::new(data, Vec::new())))
                                }
                                Instance::StaticData(id) => {
                                    let Some(sig) = env.static_sig(*id) else {
                                        return Err(
                                            "internal error: reference to an unknown static".into(),
                                        );
                                    };
                                    let Some(src) = body_of(*id) else {
                                        return Err(format!(
                                            "internal error: missing body for static `{}`",
                                            sig.name
                                        ));
                                    };
                                    let value = run(inst, &|stack| {
                                        eval_mir_within(src, env, body_of, stack)
                                    })?;
                                    let data = Static {
                                        symbol: inst.symbol(env),
                                        ty: sig.ty.clone(),
                                        value,
                                    };
                                    Ok(Arc::new(MadeStatic::new(data, Vec::new())))
                                }
                                Instance::Static(id) => {
                                    let Some(sig) = env.static_sig(*id) else {
                                        return Err(
                                            "internal error: reference to an unknown static".into(),
                                        );
                                    };
                                    let data = Static {
                                        symbol: inst.symbol(env),
                                        ty: crate::mir::static_block_ty(env, &sig.ty),
                                        value: ConstValue::Zeroed,
                                    };
                                    Ok(Arc::new(MadeStatic::new(data, Vec::new())))
                                }
                                _ => unreachable!(),
                            })
                        });
                        let (built, ran) = built;
                        let deps = Rests { declared: deps, ran };
                        Ok(BuiltItem::Static {
                            inst: inst.clone(),
                            deps,
                            made: built.map_err(plain)?,
                        })
                    }
                    BuildJob::TypeInfo(inst) => {
                        let Instance::TypeInfo(ty) = inst else { unreachable!() };
                        let rlang = rlang.expect("reflect_lang resolved");
                        let (built, deps) = Dependencies::record(env, || {
                            check_instance(inst, env)?;
                            let data = reflect::type_info(ty, env, rlang)?;
                            let mut r = Vec::new();
                            reflect::references(&data.value, &mut r);
                            Ok::<_, String>(Arc::new(MadeStatic::new(data, r)))
                        });
                        let deps = Rests { declared: deps, ran: Vec::new() };
                        Ok(BuiltItem::Static {
                            inst: inst.clone(),
                            deps,
                            made: built.map_err(plain)?,
                        })
                    }
                    BuildJob::SchemaInfo(inst) => {
                        let Instance::SchemaInfo(ty) = inst else { unreachable!() };
                        let slang = slang.expect("schema_lang resolved");
                        let (built, deps) = Dependencies::record(env, || {
                            check_instance(inst, env)?;
                            let data = schema_info::schema_info(ty, env, slang)?;
                            let mut r = Vec::new();
                            reflect::references(&data.value, &mut r);
                            Ok::<_, String>(Arc::new(MadeStatic::new(data, r)))
                        });
                        let deps = Rests { declared: deps, ran: Vec::new() };
                        Ok(BuiltItem::Static {
                            inst: inst.clone(),
                            deps,
                            made: built.map_err(plain)?,
                        })
                    }
                    BuildJob::ApiInfo(inst) => {
                        let Instance::ApiInfo(id) = inst else { unreachable!() };
                        let slang = slang.expect("schema_lang resolved");
                        let (built, deps) = Dependencies::record(env, || {
                            let data = schema_info::api_info(*id, env, slang)?;
                            let mut r = Vec::new();
                            reflect::references(&data.value, &mut r);
                            Ok::<_, String>(Arc::new(MadeStatic::new(data, r)))
                        });
                        let deps = Rests { declared: deps, ran: Vec::new() };
                        Ok(BuiltItem::Static {
                            inst: inst.clone(),
                            deps,
                            made: built.map_err(plain)?,
                        })
                    }
                }
            };
            let built: Vec<Result<BuiltItem, (String, Option<Span>)>> = if build_jobs.len() >= 16 {
                par_map(&build_jobs, run_job)
            } else {
                build_jobs.iter().map(run_job).collect()
            };
            for (item, job) in built.into_iter().zip(&build_jobs) {
                match item {
                    Err((message, span)) => {
                        failed.push((message, span, Some(job.instance().clone())))
                    }
                    Ok(BuiltItem::Fn { inst, from, deps, symbol, made }) => {
                        generic_fps.extend(
                            deps.ran.iter().copied().filter(|(def, _)| seen_generic.insert(*def)),
                        );
                        if let Err(message) = claim(&mut owners, &symbol, &inst) {
                            failed.push((message, None, None));
                            continue;
                        }
                        asked_by(&inst, &made.refs, &mut work);
                        new_made.insert(inst.clone(), (from, deps, symbol.clone(), made.clone()));
                        items.insert(symbol.clone(), Item { instance: inst, symbol, made });
                    }
                    Ok(BuiltItem::Static { inst, deps, made }) => {
                        generic_fps.extend(
                            deps.ran.iter().copied().filter(|(def, _)| seen_generic.insert(*def)),
                        );
                        if let Err(message) = claim(&mut owners, &made.data.symbol, &inst) {
                            failed.push((message, None, None));
                            continue;
                        }
                        asked_by(&inst, &made.refs, &mut work);
                        statics.insert(made.data.symbol.clone(), made.clone());
                        new_statics.insert(inst, (deps, made));
                    }
                }
            }
        }
    }
    drop(reuse);
    drop(reuse_static);
    cache.refs = new_refs;
    cache.made = new_made;
    cache.statics = new_statics;
    if !failed.is_empty() {
        // The uses that lead to an instance: what asked for it first, what asked for that,
        // and so on up to a body that is not generic. Each is found in the body of the one
        // before it, which was made (or is a checked body) by the time it asked.
        let trace = |inst: &Instance, inner: Option<Span>| -> Vec<Use> {
            let mut uses = Vec::new();
            let mut push = |body: &Body, within: String, span: Span, used: String| {
                if !body.lines.file.is_empty() {
                    let (file, line) = (body.lines.file.clone(), body.lines.line_of(span.0));
                    uses.push(Use { file, line, span, within, uses: used });
                }
            };
            if let (Some(span), Instance::Fn(def, _) | Instance::Closure { def, .. }) =
                (inner, inst)
                && let Some(body) = body_of(*def)
            {
                push(body, describe(inst, env), span, String::new());
            }
            let mut wanted = inst;
            while let Some(origin) = seen.get(wanted) {
                match &origins[*origin as usize] {
                    Origin::Root => break,
                    Origin::Body(def) => {
                        if let Some(body) = body_of(*def)
                            && let Some(span) = reference_span(body, env, wanted)
                        {
                            // a closure has no signature of its own
                            let within = match env.fn_sig(*def) {
                                Some(_) => describe(&Instance::Fn(*def, Vec::new()), env),
                                None => format!("`{}`", body.name),
                            };
                            push(body, within, span, describe(wanted, env));
                        }
                        break;
                    }
                    Origin::Made(user) => {
                        if let Some((_, _, _, made)) = cache.made.get(user)
                            && let Some(span) = reference_span(&made.body, env, wanted)
                        {
                            push(&made.body, describe(user, env), span, describe(wanted, env));
                        }
                        wanted = user;
                    }
                }
            }
            uses.reverse();
            uses
        };
        let mut errors: Vec<MonoError> = Vec::with_capacity(failed.len());
        let faults = faults.into_inner().unwrap_or_else(|poison| poison.into_inner());
        for (message, inner, inst) in &failed {
            let constant = inst
                .as_ref()
                .and_then(|inst| at_constant(message, inst, faults.get(inst)?, env, body_of));
            let error = constant.unwrap_or_else(|| {
                let trace = inst.as_ref().map_or_else(Vec::new, |inst| trace(inst, *inner));
                MonoError { message: message.clone(), trace, note: None }
            });
            if !errors.contains(&error) {
                errors.push(error);
            }
        }
        // what was made stays for the next collection, which finds the same problems unless
        // the program changed
        drop_elsewhere((old_refs, old_made, old_statics, old_last));
        return Err(errors);
    }
    let collected =
        Collected { fns: Arc::new(items), statics: Arc::new(statics), live: Arc::new(live) };
    cache.last = Some(LastCollected {
        roots: roots.to_vec(),
        whole_defs: whole.iter().map(|b| b.def).collect(),
        app: app.clone(),
        generic_fps,
        collected: collected.clone(),
    });
    drop_elsewhere((old_refs, old_made, old_statics, old_last));
    Ok(collected)
}

struct UncachedRef<'a> {
    idx: usize,
    body: &'a Body,
    fps: Option<([u8; 32], [u8; 32])>,
}

type ReusedFn = (Instance, Option<[u8; 32]>, Rests, String, Arc<Made>);

enum BuildJob<'b> {
    Fn { inst: Instance, generic: &'b Body, from: Option<[u8; 32]> },
    Closure { inst: Instance, generic: &'b Body, from: Option<[u8; 32]> },
    Synthesized(Instance),
    Static(Instance),
    TypeInfo(Instance),
    SchemaInfo(Instance),
    ApiInfo(Instance),
}

impl BuildJob<'_> {
    fn instance(&self) -> &Instance {
        match self {
            BuildJob::Fn { inst, .. } | BuildJob::Closure { inst, .. } => inst,
            BuildJob::Synthesized(inst)
            | BuildJob::Static(inst)
            | BuildJob::TypeInfo(inst)
            | BuildJob::SchemaInfo(inst)
            | BuildJob::ApiInfo(inst) => inst,
        }
    }
}

enum BuiltItem {
    Fn { inst: Instance, from: Option<[u8; 32]>, deps: Rests, symbol: String, made: Arc<Made> },
    Static { inst: Instance, deps: Rests, made: Arc<MadeStatic> },
}

/// Apply `f` to every item across available cores, preserving order.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut done: Vec<(usize, R)> = Vec::new();
        loop {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(item) = items.get(index) else { break };
            done.push((index, f(item)));
        }
        done
    };
    let parts: Vec<Vec<(usize, R)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..workers).map(|_| scope.spawn(work)).collect();
        let mut parts = vec![work()];
        for handle in handles {
            match handle.join() {
                Ok(part) => parts.push(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        parts
    });
    let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    for (index, result) in parts.into_iter().flatten() {
        slots[index] = Some(result);
    }
    slots.into_iter().flatten().collect()
}

/// Free what the last collection made and this one did not use on another thread: freeing
/// thousands of function bodies takes longer than making the plan wait for it is worth.
fn drop_elsewhere<T: Send + 'static>(value: T) {
    // when no thread starts, the value goes with the closure, here
    let _ = std::thread::Builder::new().name("ebe-free".into()).spawn(move || drop(value));
}
