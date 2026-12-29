//! Trait objects: the table of methods a `dyn` value carries, and calls through it.
//!
//! A pointer to a `dyn` value is two words, laid out like a `[T]`: the address of the value
//! and, where a view has its length, the address of the table for the value's type. The
//! table is an array of addresses: the code that drops a value of the type (null when
//! nothing has to be done), the code that prints one, then one entry per method that can be
//! called on the `dyn` value, those of the supertraits first. The addresses of the tables
//! that the type has for the `dyn` types of the supertraits come last: a conversion to one of
//! them takes its table from there.

use ebe_sema::scope::{Env, LangTrait};
use ebe_sema::traits::{self, Method};
use ebe_sema::ty::{DefId, DynTy, Ty};

use crate::mir::*;
use crate::mono::{Instance, needs_drop};

/// Entries of the table before the methods: drop and print.
pub const DROP_SLOT: usize = 0;
pub const FMT_SLOT: usize = 1;
const FIXED_SLOTS: usize = 2;

fn copy(local: LocalIdx) -> Operand {
    Operand::Copy(Place::local(local))
}

/// The entry of the table that holds the method `decl`, called for the `dyn` type with
/// the type arguments `targs` (the `dyn` type first).
pub fn slot(env: &Env, d: &DynTy, decl: DefId, targs: &[Ty]) -> Option<usize> {
    let sig = env.fn_sig(decl)?;
    let n = (sig.impl_arity as usize).min(targs.len());
    traits::object_methods(env, d)
        .iter()
        .position(|(m, tr)| *m == decl && tr.args[..] == targs[1.min(n)..n])
        .map(|i| i + FIXED_SLOTS)
}

/// The entry of the table of a `source` value that holds the table for `target`. `None`
/// when the two are one trait, and the table stays.
pub fn supertrait_slot(env: &Env, source: &DynTy, target: &DynTy) -> Result<Option<usize>, String> {
    if source.trait_ref == target.trait_ref {
        return Ok(None);
    }
    let found =
        traits::upcast_targets(env, source).iter().position(|t| t.trait_ref == target.trait_ref);
    match found {
        Some(i) => Ok(Some(FIXED_SLOTS + traits::object_methods(env, source).len() + i)),
        None => Err(format!(
            "`{}` is not a supertrait of `{}`",
            env.display(&Ty::Dyn(Box::new(target.clone())), &[]),
            env.display(&Ty::Dyn(Box::new(source.clone())), &[])
        )),
    }
}

/// The type a method of a `dyn` value is called through: the address of the value, then
/// the method's own parameters.
pub fn method_ty(env: &Env, decl: DefId, targs: &[Ty]) -> Option<Ty> {
    let sig = env.fn_sig(decl)?;
    let at = |ty: &Ty| traits::normalize(env, &[], None, &ty.subst(targs));
    let mut params = vec![Ty::ptr(Ty::U8)];
    params.extend(sig.params.iter().skip(1).map(|p| at(&p.1)));
    Some(Ty::FnPtr(params, Box::new(at(&sig.ret))))
}

/// What a call through the table needs: the address of the code, taken from entry `slot`,
/// and the address of the value. `receiver` is the pointer to the `dyn` value; `emit` adds
/// an assignment to a new local of the given type and returns the local.
pub fn callee(
    receiver: &Operand,
    slot: usize,
    fn_ty: Ty,
    emit: &mut dyn FnMut(Ty, Rvalue) -> LocalIdx,
) -> Option<(Operand, Operand)> {
    let (Operand::Copy(place) | Operand::Move(place)) = receiver else { return None };
    let byte_ptr = Ty::ptr(Ty::U8);
    let entries_ty = Ty::ptr(byte_ptr.clone());
    let data = emit(byte_ptr.clone(), Rvalue::DataPtr(receiver.clone()));
    let table = emit(Ty::USIZE, Rvalue::Len(place.clone()));
    let entries =
        emit(entries_ty.clone(), Rvalue::Cast(copy(table), Ty::USIZE, entries_ty.clone()));
    let offset = Operand::Const(Const::Int(slot as i128, Ty::USIZE));
    let entry =
        emit(entries_ty, Rvalue::PtrOffset { ptr: copy(entries), offset, elem: byte_ptr.clone() });
    let code =
        emit(byte_ptr.clone(), Rvalue::Use(Operand::Copy(Place::local(entry).with(Proj::Deref))));
    let function = emit(fn_ty.clone(), Rvalue::Cast(copy(code), byte_ptr, fn_ty));
    Some((copy(function), copy(data)))
}

/// The method a call through a table runs, as its trait declares it: the reverse of
/// [callee], for tools that read the calls of a body. `function` is what the call in
/// `block` calls. `None` for a call of anything else: a closure, a function pointer.
pub fn called_method(body: &Body, block: &Block, function: &Operand, env: &Env) -> Option<DefId> {
    let Operand::Copy(place) = function else { return None };
    if !place.proj.is_empty() {
        return None;
    }
    let value_of = |local: LocalIdx| {
        block.stmts.iter().rev().find_map(|stmt| match stmt {
            Stmt::Assign(dest, rv) if dest.proj.is_empty() && dest.local == local => Some(rv),
            _ => None,
        })
    };
    let local_of = |op: &Operand| match op {
        Operand::Copy(p) if p.proj.is_empty() => Some(p.local),
        _ => None,
    };
    // the steps of `callee`, last to first
    let Rvalue::Cast(code, ..) = value_of(place.local)? else { return None };
    let Rvalue::Use(Operand::Copy(entry)) = value_of(local_of(code)?)? else { return None };
    let [Proj::Deref] = entry.proj[..] else { return None };
    let Rvalue::PtrOffset { ptr, offset: Operand::Const(Const::Int(slot, _)), .. } =
        value_of(entry.local)?
    else {
        return None;
    };
    let Rvalue::Cast(table, ..) = value_of(local_of(ptr)?)? else { return None };
    let Rvalue::Len(receiver) = value_of(local_of(table)?)? else { return None };
    let d = match place_ty(&body.locals, receiver, env) {
        Ty::Ref(inner, _) | Ty::Ptr(inner) => match *inner {
            Ty::Dyn(d) => d,
            _ => return None,
        },
        Ty::Dyn(d) => d,
        _ => return None,
    };
    let index = usize::try_from(*slot).ok()?.checked_sub(FIXED_SLOTS)?;
    traits::object_methods(env, &d).get(index).map(|(method, _)| *method)
}

/// The table of the methods `concrete` has as a `dyn_ty`.
pub fn vtable(concrete: &Ty, dyn_ty: &Ty, env: &Env) -> Result<Static, String> {
    let Ty::Dyn(d) = dyn_ty else {
        return Err("internal error: a method table for a type that is not a `dyn` type".into());
    };
    let glue = |kind: Glue| ConstValue::FnAddr(Instance::Glue(kind, concrete.clone()));
    let mut entries = vec![
        if needs_drop(concrete, env) { glue(Glue::Drop) } else { ConstValue::Null },
        glue(Glue::Fmt),
    ];
    for (decl, tr) in traits::object_methods(env, d) {
        let Some(sig) = env.fn_sig(decl) else { continue };
        let mut targs = vec![concrete.clone()];
        targs.extend(tr.args.iter().cloned());
        let entry = match traits::select_method(env, &[], None, sig, &targs) {
            Method::Found(method, method_targs) => {
                ConstValue::FnAddr(Instance::Fn(method, method_targs))
            }
            Method::Derived(lang) => match lang {
                LangTrait::Eq => glue(Glue::Eq),
                LangTrait::Ord => glue(Glue::Cmp),
                LangTrait::Hash => glue(Glue::Hash),
                LangTrait::Fmt => glue(Glue::Fmt),
                LangTrait::Clone => glue(Glue::Clone),
                _ => ConstValue::Null,
            },
            Method::Later | Method::Dynamic | Method::Missing => {
                return Err(format!(
                    "internal error: `{}` has no method `{}` to put in its table",
                    env.display(concrete, &[]),
                    sig.name
                ));
            }
        };
        entries.push(entry);
    }
    let supertraits = traits::upcast_targets(env, d).into_iter();
    entries.extend(
        supertraits.map(|sup| ConstValue::Vtable(concrete.clone(), Ty::Dyn(Box::new(sup)))),
    );
    Ok(Static {
        symbol: Instance::Vtable(concrete.clone(), dyn_ty.clone()).symbol(env),
        ty: Ty::Array(Box::new(Ty::ptr(Ty::U8)), entries.len() as u64),
        value: ConstValue::Slice(entries),
    })
}
