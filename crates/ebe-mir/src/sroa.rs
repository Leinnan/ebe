//! Scalar replacement of aggregates: a struct local whose address is never taken becomes
//! one local per field. Cranelift keeps a struct in memory, but keeps an unnamed scalar
//! local in a register, so this is what makes the code [crate::inline] copies fast.

use crate::mir::{Body, Callee, LocalDecl, LocalIdx, Operand, Place, Proj, Rvalue, Stmt, Term};
use ebe_sema::scope::{AdtKind, Env};
use ebe_sema::ty::Ty;
use std::borrow::Cow;

/// A struct with more fields than this is copied as one block, which is cheaper.
const MAX_FIELDS: usize = 16;
/// How many structs inside one another are taken apart.
const ROUNDS: usize = 4;

/// `body` with the struct locals that can be taken apart replaced by their fields.
pub fn split_aggregates<'a>(body: &'a Body, env: &Env) -> Cow<'a, Body> {
    let mut out = Cow::Borrowed(body);
    for _ in 0..ROUNDS {
        let fields = candidates(&out, env);
        if fields.iter().all(Option::is_none) {
            break;
        }
        rewrite(out.to_mut(), &fields);
    }
    out
}

fn field_types(ty: &Ty, env: &Env) -> Option<Vec<Ty>> {
    let Ty::Adt(id, targs) = ty else { return None };
    let AdtKind::Struct(fields) = &env.adt(*id)?.kind else { return None };
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return None;
    }
    Some(fields.iter().map(|f| f.ty.subst(targs)).collect())
}

/// For each local, the types of its fields if it can be taken apart. It can when every use
/// of it is of one field, a copy of the whole of it, or the making of it.
fn candidates(body: &Body, env: &Env) -> Vec<Option<Vec<Ty>>> {
    // the return slot and the parameters are where the calling convention puts them
    let mut fields: Vec<Option<Vec<Ty>>> = body
        .locals
        .iter()
        .enumerate()
        .map(|(i, l)| if i > body.arg_count as usize { field_types(&l.ty, env) } else { None })
        .collect();
    if fields.iter().all(Option::is_none) {
        return fields;
    }
    let mut used = vec![false; body.locals.len()];
    let mut keep = Vec::new();
    for block in &body.blocks {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Forget(_) => {}
                Stmt::StorageDead(local) => keep.push(*local),
                Stmt::Assign(dest, rvalue) => {
                    used[dest.local as usize] = true;
                    if dest.proj.is_empty() {
                        if !matches!(
                            rvalue,
                            Rvalue::Aggregate { variant: None, .. }
                                | Rvalue::Use(Operand::Copy(_) | Operand::Move(_))
                        ) {
                            keep.push(dest.local);
                        }
                    } else {
                        value_use(dest, &mut keep);
                    }
                    match rvalue {
                        // a copy of the whole becomes copies of the fields
                        Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) => {
                            used[p.local as usize] = true;
                            if !p.proj.is_empty() {
                                value_use(p, &mut keep);
                            }
                        }
                        Rvalue::Ref(p) | Rvalue::Discriminant(p) | Rvalue::Len(p) => {
                            address_use(p, &mut keep)
                        }
                        Rvalue::DataPtr(Operand::Copy(p) | Operand::Move(p))
                        | Rvalue::Unsize(Operand::Copy(p) | Operand::Move(p), ..) => {
                            address_use(p, &mut keep)
                        }
                        other => other.for_each_operand(&mut |o| operand_use(o, &mut keep)),
                    }
                }
            }
        }
        match &block.term {
            Term::Switch { value, .. } => operand_use(value, &mut keep),
            Term::Call { callee, args, dest, .. } => {
                if let Callee::Ptr(o) | Callee::Value(o) = callee {
                    operand_use(o, &mut keep);
                }
                args.iter().for_each(|a| operand_use(a, &mut keep));
                value_use(dest, &mut keep);
            }
            Term::Drop { place, .. } => address_use(place, &mut keep),
            Term::Goto(_) | Term::Return | Term::Unreachable => {}
        }
    }
    for local in keep {
        fields[local as usize] = None;
    }
    // a local nothing writes is one an earlier round took apart
    for (i, used) in used.iter().enumerate() {
        if !used {
            fields[i] = None;
        }
    }
    fields
}

/// A use of the value at `place`: only one field of a local may be read or written so.
fn value_use(place: &Place, keep: &mut Vec<LocalIdx>) {
    if !matches!(place.proj.first(), Some(Proj::Field(_))) {
        keep.push(place.local);
    }
}

/// A use of the address of `place`, which needs the local in memory.
fn address_use(place: &Place, keep: &mut Vec<LocalIdx>) {
    if !matches!(place.proj.first(), Some(Proj::Deref)) {
        keep.push(place.local);
    }
}

fn operand_use(operand: &Operand, keep: &mut Vec<LocalIdx>) {
    if let Operand::Copy(p) | Operand::Move(p) = operand {
        value_use(p, keep);
    }
}

fn rewrite(body: &mut Body, fields: &[Option<Vec<Ty>>]) {
    let mut first = vec![None; fields.len()];
    for (i, tys) in fields.iter().enumerate() {
        let Some(tys) = tys else { continue };
        first[i] = Some(body.locals.len() as LocalIdx);
        let span = body.locals[i].span;
        // the debugger must not show the local that nothing writes any more
        body.locals[i].name = None;
        body.locals.extend(tys.iter().map(|ty| LocalDecl { ty: ty.clone(), name: None, span }));
    }
    let split = |local: LocalIdx| fields.get(local as usize).and_then(Option::as_ref);

    for b in 0..body.blocks.len() {
        let stmts = std::mem::take(&mut body.blocks[b].stmts);
        let spans = std::mem::take(&mut body.blocks[b].spans);
        let mut out = Vec::with_capacity(stmts.len());
        let mut out_spans = Vec::with_capacity(spans.len());
        for (stmt, span) in stmts.into_iter().zip(spans) {
            expand(stmt, &split, &mut body.locals, &mut out);
            out_spans.resize(out.len(), span);
        }
        body.blocks[b].stmts = out;
        body.blocks[b].spans = out_spans;
    }

    let remap = |place: &mut Place| {
        if let Some(Some(first)) = first.get(place.local as usize)
            && let Some(&Proj::Field(i)) = place.proj.first()
        {
            place.local = first + i;
            place.proj.remove(0);
        }
    };
    let remap_operand = |operand: &mut Operand| {
        if let Operand::Copy(p) | Operand::Move(p) = operand {
            remap(p);
        }
    };
    for block in &mut body.blocks {
        for stmt in &mut block.stmts {
            if let Stmt::Assign(dest, rvalue) = stmt {
                remap(dest);
                if let Some(p) = rvalue.place_mut() {
                    remap(p);
                }
                rvalue.for_each_operand_mut(&mut |o| remap_operand(o));
            }
        }
        match &mut block.term {
            Term::Switch { value, .. } => remap_operand(value),
            Term::Call { callee, args, dest, .. } => {
                if let Callee::Ptr(o) | Callee::Value(o) = callee {
                    remap_operand(o);
                }
                args.iter_mut().for_each(remap_operand);
                remap(dest);
            }
            Term::Drop { place, .. } => remap(place),
            Term::Goto(_) | Term::Return | Term::Unreachable => {}
        }
    }
}

/// Turn a statement that uses the whole of a local being taken apart into one for each of
/// its fields.
fn expand<'f>(
    stmt: Stmt,
    split: &impl Fn(LocalIdx) -> Option<&'f Vec<Ty>>,
    locals: &mut Vec<LocalDecl>,
    out: &mut Vec<Stmt>,
) {
    let whole = |p: &Place| if p.proj.is_empty() { split(p.local) } else { None };
    let field = |p: &Place, i: usize| p.with(Proj::Field(i as u32));
    match stmt {
        Stmt::Forget(local) if split(local).is_some() => {}
        Stmt::Assign(dest, Rvalue::Use(operand @ (Operand::Copy(_) | Operand::Move(_))))
            if whole(&dest).is_some()
                || matches!(&operand, Operand::Copy(p) | Operand::Move(p) if whole(p).is_some()) =>
        {
            let (src, moved) = match operand {
                Operand::Move(src) => (src, true),
                Operand::Copy(src) => (src, false),
                Operand::Const(_) => unreachable!("matched a place"),
            };
            if dest == src {
                return;
            }
            let tys = whole(&dest).or_else(|| whole(&src)).expect("checked by the guard");
            // `node = *node.next` reads every field through the pointer it is about to write
            let through_temps = whole(&dest).is_some() && src.local == dest.local;
            let values = (0..tys.len()).map(|i| Operand::Copy(field(&src, i))).collect();
            assign_fields(&dest, values, tys, through_temps, locals, out);
            // a move out of a local that stays whole still ends it
            if moved && src.proj.is_empty() && split(src.local).is_none() {
                out.push(Stmt::Forget(src.local));
            }
        }
        Stmt::Assign(dest, Rvalue::Aggregate { fields: values, .. }) if whole(&dest).is_some() => {
            let tys = whole(&dest).expect("checked by the guard");
            // `p = Point { x: p.y, y: p.x }` reads them all before it writes any
            let through_temps = values
                .iter()
                .any(|v| matches!(v, Operand::Copy(p) | Operand::Move(p) if p.local == dest.local));
            assign_fields(&dest, values, tys, through_temps, locals, out);
        }
        other => out.push(other),
    }
}

/// Assign `values` to the fields of `dest`, all of them read before any is written when
/// `through_temps` says one could see what another wrote.
fn assign_fields(
    dest: &Place,
    mut values: Vec<Operand>,
    tys: &[Ty],
    through_temps: bool,
    locals: &mut Vec<LocalDecl>,
    out: &mut Vec<Stmt>,
) {
    if through_temps {
        let span = locals[dest.local as usize].span;
        for (value, ty) in values.iter_mut().zip(tys) {
            let temp = Place::local(locals.len() as LocalIdx);
            locals.push(LocalDecl { ty: ty.clone(), name: None, span });
            let read = std::mem::replace(value, Operand::Copy(temp.clone()));
            out.push(Stmt::Assign(temp, Rvalue::Use(read)));
        }
    }
    for (i, value) in values.into_iter().enumerate() {
        out.push(Stmt::Assign(dest.with(Proj::Field(i as u32)), Rvalue::Use(value)));
    }
}
