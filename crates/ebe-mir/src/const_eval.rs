//! Deterministic, fuel-bounded MIR constant evaluator (CTFE).
//!
//! Evaluates monomorphized MIR bodies for:
//! - `const` items that call `const fn` or contain blocks/loops (`ConstSig::eval_in_mir`),
//! - `const { ... }` block expressions (`Const::ConstBlock`),
//! - `const_assert(cond, msg)` compile-time assertions,
//! - pure-const `static` initializers promoted to read-only static data.

use std::cell::RefCell;
use std::collections::HashMap;

use ebe_sema::hir::{BinOp, IntOp, UnOp};
use ebe_sema::layout::Layouts;
use ebe_sema::scope::{AdtKind, ConstFailure, Env};
use ebe_sema::ty::{DefId, FloatTy, IntTy, Ty};

use crate::mir::{
    BlockIdx, Body, Callee, Const, ConstValue, Glue, LocalIdx, Operand, Place, Proj, RETURN,
    Rvalue, Stmt, Term,
};
use crate::mono::{Instance, needs_drop, type_const};

/// Maximum number of MIR steps (statements + terminators) per constant evaluation.
pub const MAX_STEPS: usize = 1_000_000;
/// Maximum call stack depth during constant evaluation.
pub const MAX_CALL_DEPTH: usize = 128;

/// How the message of a result that does not fit its type starts, as for a constant expression.
pub(crate) const OUT_OF_RANGE: &str = "constant out of range for";

/// Why `size_of` of a type whose declaration is in error cannot be asked.
const UNKNOWN_LAYOUT: &str = "the size of a type with errors is not known";

/// Whether an evaluation failed only because of an error that is reported elsewhere.
pub fn follows_from_errors(message: &str) -> bool {
    message == UNKNOWN_LAYOUT
        || message.starts_with("missing body")
        || message.ends_with("has no value")
}

/// Runtime value inside the MIR constant interpreter.
#[derive(Debug, Clone)]
pub enum Val {
    Uninit,
    Unit,
    Int(i128, IntTy),
    Float(u64, FloatTy),
    Bool(bool),
    Char(char),
    Str(String),
    Include {
        hash: [u8; 32],
        len: u64,
        text: bool,
    },
    Struct(Vec<Val>),
    Variant(u32, Vec<Val>),
    Array(Vec<Val>),
    Slice(Vec<Val>),
    /// Reference/pointer into a frame's local (`frame_idx`, `local`, `projections`).
    Ref {
        frame: usize,
        local: LocalIdx,
        path: Vec<PathStep>,
    },
    /// Pointer to a read-only `ConstData` static (evaluated on deref).
    ConstDataPtr(DefId),
    /// Pointer to a read-only `ConstBlock` static.
    ConstBlockPtr(DefId, Vec<Ty>),
    FnAddr(Instance),
    TypeInfo(Ty),
    SchemaInfo(Ty),
    ApiInfo(DefId),
    Null,
}

#[derive(Debug, Clone)]
pub enum PathStep {
    Field(u32),
    VariantField(u32, u32),
    Index(usize),
}

struct Frame {
    locals: Vec<Val>,
}

/// Evaluates a concrete (monomorphized) MIR body with zero arguments to a `ConstValue`.
#[allow(clippy::type_complexity)]
pub fn eval_body<'a>(
    body: &Body,
    env: &'a Env,
    resolve_fn: &mut dyn FnMut(DefId, &[Ty]) -> Result<Body, String>,
    resolve_const: &mut dyn FnMut(DefId) -> Result<ConstValue, String>,
    resolve_const_block: &mut dyn FnMut(DefId, &[Ty]) -> Result<ConstValue, String>,
    fault: &RefCell<Option<ConstFailure>>,
) -> Result<ConstValue, String> {
    let mut cx = EvalCx {
        env,
        layouts: Layouts::new(env),
        frames: Vec::new(),
        steps: 0,
        resolve_fn,
        resolve_const,
        resolve_const_block,
        const_cache: HashMap::new(),
        fault,
    };
    let val = cx.exec_body(body, Vec::new())?;
    let ret_ty = body.locals.first().map(|l| &l.ty).unwrap_or(&Ty::Unit);
    val_to_const(&val, ret_ty)
}

/// Evaluates a single `Const::ConstData` value into a `Val`.
fn const_to_val(cv: &ConstValue, ty: &Ty, env: &Env) -> Result<Val, String> {
    match (cv, ty) {
        (ConstValue::Zeroed, _) => Ok(zero_val(ty, env)),
        (ConstValue::Int(v), Ty::Int(int)) => Ok(Val::Int(*v, *int)),
        (ConstValue::Int(v), Ty::Char) => Ok(Val::Char(char::from_u32(*v as u32).unwrap_or('\0'))),
        (ConstValue::Float(bits), Ty::Float(f)) => Ok(Val::Float(*bits, *f)),
        (ConstValue::Bool(b), Ty::Bool) => Ok(Val::Bool(*b)),
        (ConstValue::Str(s), Ty::Str) => Ok(Val::Str(s.clone())),
        (ConstValue::Include { hash, len }, Ty::Str) => {
            Ok(Val::Include { hash: *hash, len: *len, text: true })
        }
        (ConstValue::Include { hash, len }, Ty::Slice(..)) => {
            Ok(Val::Include { hash: *hash, len: *len, text: false })
        }
        (ConstValue::Slice(items), Ty::Array(elem, _)) => {
            let vals: Result<Vec<Val>, String> =
                items.iter().map(|i| const_to_val(i, elem, env)).collect();
            Ok(Val::Array(vals?))
        }
        (ConstValue::Slice(items), Ty::Slice(elem, _)) => {
            let vals: Result<Vec<Val>, String> =
                items.iter().map(|i| const_to_val(i, elem, env)).collect();
            Ok(Val::Slice(vals?))
        }
        (ConstValue::Struct(fields), Ty::Unit) if fields.is_empty() => Ok(Val::Unit),
        (ConstValue::Struct(fields), Ty::Adt(id, args)) => {
            let def = env.adt(*id).ok_or("unknown struct in constant")?;
            let AdtKind::Struct(fdefs) = &def.kind else {
                return Err("expected struct in constant".into());
            };
            let vals: Result<Vec<Val>, String> = fields
                .iter()
                .zip(fdefs)
                .map(|(v, f)| const_to_val(v, &f.ty.subst(args), env))
                .collect();
            Ok(Val::Struct(vals?))
        }
        (ConstValue::Variant(v, fields), Ty::Adt(id, args)) => {
            let def = env.adt(*id).ok_or("unknown enum in constant")?;
            let AdtKind::Enum(variants) = &def.kind else {
                return Err("expected enum in constant".into());
            };
            let vdef = variants.get(*v as usize).ok_or("invalid variant in constant")?;
            let vals: Result<Vec<Val>, String> = fields
                .iter()
                .zip(&vdef.fields)
                .map(|(fv, f)| const_to_val(fv, &f.ty.subst(args), env))
                .collect();
            Ok(Val::Variant(*v, vals?))
        }
        (ConstValue::TypeInfo(t), _) => Ok(Val::TypeInfo(t.clone())),
        (ConstValue::SchemaInfo(t), _) => Ok(Val::SchemaInfo(t.clone())),
        (ConstValue::ApiInfo(id), _) => Ok(Val::ApiInfo(*id)),
        (ConstValue::FnAddr(inst), _) => Ok(Val::FnAddr(inst.clone())),
        (ConstValue::Null, _) => Ok(Val::Null),
        _ => Err(format!("unsupported constant value for type `{}`", env.display(ty, &[]))),
    }
}

fn zero_val(ty: &Ty, env: &Env) -> Val {
    match ty {
        Ty::Unit => Val::Unit,
        Ty::Int(int) => Val::Int(0, *int),
        Ty::Float(f) => Val::Float(0.0f64.to_bits(), *f),
        Ty::Bool => Val::Bool(false),
        Ty::Char => Val::Char('\0'),
        Ty::Str => Val::Str(String::new()),
        Ty::Array(elem, n) => Val::Array(vec![zero_val(elem, env); *n as usize]),
        Ty::Slice(_, _) => Val::Slice(Vec::new()),
        Ty::Ptr(_) => Val::Null,
        Ty::Adt(id, args) => match env.adt(*id).map(|a| &a.kind) {
            Some(AdtKind::Struct(fields)) => {
                Val::Struct(fields.iter().map(|f| zero_val(&f.ty.subst(args), env)).collect())
            }
            Some(AdtKind::Enum(variants)) => {
                let fields = variants
                    .first()
                    .map(|v| v.fields.iter().map(|f| zero_val(&f.ty.subst(args), env)).collect())
                    .unwrap_or_default();
                Val::Variant(0, fields)
            }
            None => Val::Uninit,
        },
        _ => Val::Uninit,
    }
}

fn val_to_const(val: &Val, ty: &Ty) -> Result<ConstValue, String> {
    match val {
        Val::Unit => Ok(ConstValue::Struct(Vec::new())),
        Val::Int(v, _) => Ok(ConstValue::Int(*v)),
        Val::Float(bits, _) => Ok(ConstValue::Float(*bits)),
        Val::Bool(b) => Ok(ConstValue::Bool(*b)),
        Val::Char(c) => Ok(ConstValue::Int(*c as i128)),
        Val::Str(s) => Ok(ConstValue::Str(s.clone())),
        Val::Include { hash, len, .. } => Ok(ConstValue::Include { hash: *hash, len: *len }),
        Val::Array(elems) | Val::Slice(elems) => {
            let elem_ty = match ty {
                Ty::Array(e, _) | Ty::Slice(e, _) => e.as_ref(),
                _ => &Ty::Unit,
            };
            let out: Result<Vec<ConstValue>, String> =
                elems.iter().map(|e| val_to_const(e, elem_ty)).collect();
            Ok(ConstValue::Slice(out?))
        }
        Val::Struct(fields) => {
            let out: Result<Vec<ConstValue>, String> =
                fields.iter().map(|f| val_to_const(f, &Ty::Unit)).collect();
            Ok(ConstValue::Struct(out?))
        }
        Val::Variant(v, fields) => {
            let out: Result<Vec<ConstValue>, String> =
                fields.iter().map(|f| val_to_const(f, &Ty::Unit)).collect();
            Ok(ConstValue::Variant(*v, out?))
        }
        Val::TypeInfo(t) => Ok(ConstValue::TypeInfo(t.clone())),
        Val::SchemaInfo(t) => Ok(ConstValue::SchemaInfo(t.clone())),
        Val::ApiInfo(id) => Ok(ConstValue::ApiInfo(*id)),
        Val::FnAddr(inst) => Ok(ConstValue::FnAddr(inst.clone())),
        Val::Null => Ok(ConstValue::Null),
        Val::Ref { .. } | Val::ConstDataPtr(_) | Val::ConstBlockPtr(..) => {
            Err("a constant cannot evaluate to a reference to local memory".into())
        }
        Val::Uninit => Err("constant evaluated to an uninitialized value".into()),
    }
}

fn wrap_int(value: i128, int: IntTy) -> i128 {
    let bits = int.bits();
    let low = (value as u128) & ((1u128 << bits) - 1);
    if int.signed() && (low >> (bits - 1)) == 1 {
        low as i128 - (1i128 << bits)
    } else {
        low as i128
    }
}

fn round_float(value: f64, f: FloatTy) -> f64 {
    match f {
        FloatTy::F32 => value as f32 as f64,
        FloatTy::F64 => value,
    }
}

#[allow(clippy::type_complexity)]
struct EvalCx<'a, 'b> {
    env: &'a Env,
    layouts: Layouts<'a>,
    frames: Vec<Frame>,
    steps: usize,
    resolve_fn: &'b mut dyn FnMut(DefId, &[Ty]) -> Result<Body, String>,
    resolve_const: &'b mut dyn FnMut(DefId) -> Result<ConstValue, String>,
    resolve_const_block: &'b mut dyn FnMut(DefId, &[Ty]) -> Result<ConstValue, String>,
    const_cache: HashMap<DefId, Val>,
    /// Where the innermost operation that failed is.
    fault: &'b RefCell<Option<ConstFailure>>,
}

impl EvalCx<'_, '_> {
    fn tick(&mut self) -> Result<(), String> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(format!(
                "constant evaluation exceeded the step limit ({MAX_STEPS} steps); possible infinite loop"
            ));
        }
        Ok(())
    }

    fn exec_body(&mut self, body: &Body, args: Vec<Val>) -> Result<Val, String> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(format!(
                "constant evaluation exceeded maximum call depth ({MAX_CALL_DEPTH}); possible infinite recursion"
            ));
        }
        let mut locals = vec![Val::Uninit; body.locals.len()];
        for (i, arg) in args.into_iter().enumerate() {
            if i + 1 < locals.len() {
                locals[i + 1] = arg;
            }
        }
        let frame_idx = self.frames.len();
        self.frames.push(Frame { locals });

        let mut bb: BlockIdx = 0;
        // the statement or terminator being run
        let mut reached = body.span;
        let result = loop {
            let Some(block) = body.blocks.get(bb as usize) else {
                break Err("internal error: invalid MIR block in constant evaluation".into());
            };
            let mut stmt_err = None;
            // the statement that `stmt_err` is of
            let mut failed = 0;
            reached = block.spans.first().copied().unwrap_or(block.term_span);
            for (at, stmt) in block.stmts.iter().enumerate() {
                failed = at;
                if let Err(e) = self.tick() {
                    stmt_err = Some(e);
                    break;
                }
                match stmt {
                    Stmt::Assign(place, rv) => match self.eval_rvalue(frame_idx, body, rv) {
                        Ok(val) => {
                            if let Err(e) = self.write_place(frame_idx, place, val) {
                                stmt_err = Some(e);
                                break;
                            }
                        }
                        Err(e) => {
                            stmt_err = Some(e);
                            break;
                        }
                    },
                    Stmt::Forget(_) | Stmt::StorageDead(_) => {}
                }
            }
            if let Some(e) = stmt_err {
                reached = block.spans.get(failed).copied().unwrap_or(reached);
                break Err(e);
            }
            reached = block.term_span;
            if let Err(e) = self.tick() {
                break Err(e);
            }
            match &block.term {
                Term::Goto(next) => bb = *next,
                Term::Return => {
                    let ret = self.frames[frame_idx]
                        .locals
                        .get(RETURN as usize)
                        .cloned()
                        .unwrap_or(Val::Unit);
                    break Ok(ret);
                }
                Term::Unreachable => {
                    break Err("reached unreachable code during constant evaluation".into());
                }
                Term::Drop { target, .. } => {
                    // Pure constant values have no Drop side effects.
                    bb = *target;
                }
                Term::Switch { value, cases, default } => {
                    let v = match self.eval_operand(frame_idx, value) {
                        Ok(v) => v,
                        Err(e) => break Err(e),
                    };
                    let discr = match v {
                        Val::Bool(b) => b as u64,
                        Val::Int(n, _) => n as u64,
                        Val::Char(c) => c as u64,
                        _ => break Err("invalid switch discriminant in constant evaluation".into()),
                    };
                    bb = cases.iter().find(|(c, _)| *c == discr).map_or(*default, |(_, t)| *t);
                }
                Term::Call { callee, args: arg_ops, dest, target } => {
                    let mut arg_vals = Vec::with_capacity(arg_ops.len());
                    let mut arg_err = None;
                    for op in arg_ops {
                        match self.eval_operand(frame_idx, op) {
                            Ok(v) => arg_vals.push(v),
                            Err(e) => {
                                arg_err = Some(e);
                                break;
                            }
                        }
                    }
                    if let Some(e) = arg_err {
                        break Err(e);
                    }
                    let call_res = self.eval_call(callee, arg_vals);
                    match call_res {
                        Ok(ret_val) => {
                            if let Some(next) = target {
                                if let Err(e) = self.write_place(frame_idx, dest, ret_val) {
                                    break Err(e);
                                }
                                bb = *next;
                            } else {
                                break Err("constant evaluation diverged".into());
                            }
                        }
                        Err(e) => break Err(e),
                    }
                }
            }
        };

        // the innermost frame to fail says where
        if let Err(message) = &result {
            let mut fault = self.fault.borrow_mut();
            if fault.is_none() {
                let at = Some((body.def.file, reached));
                let within =
                    self.env.fn_sig(body.def).map_or_else(String::new, |sig| sig.name.clone());
                *fault = Some(ConstFailure { message: message.clone(), at, within });
            }
        }
        self.frames.pop();
        result
    }

    fn eval_call(&mut self, callee: &Callee, args: Vec<Val>) -> Result<Val, String> {
        match callee {
            Callee::Fn(id, targs) => {
                // Detect panic / assert / bounds-panic calls and surface their message cleanly.
                if let Some(sig) = self.env.fn_sig(*id) {
                    if let Some(name) = &sig.builtin {
                        return eval_builtin(name, &args);
                    }
                    if sig.name.starts_with("panic")
                        || sig.name == "assert_failed"
                        || sig.name == "const_assert_failed"
                    {
                        let msg = args
                            .iter()
                            .find_map(|v| match v {
                                Val::Str(s) if !s.is_empty() => Some(s.as_str()),
                                _ => None,
                            })
                            .unwrap_or("assertion failed");
                        return Err(format!("constant evaluation panicked: {msg}"));
                    }
                    if !sig.is_const && self.env.static_sig(*id).is_none() {
                        return Err(format!(
                            "cannot call non-const function `{}` during constant evaluation",
                            sig.name
                        ));
                    }
                }
                let callee_body = (self.resolve_fn)(*id, targs)?;
                self.exec_body(&callee_body, args)
            }
            Callee::Glue(Glue::Eq, _) => {
                if args.len() != 2 {
                    return Err("invalid Eq glue call in constant evaluation".into());
                }
                let a = self.deref_val(&args[0])?;
                let b = self.deref_val(&args[1])?;
                Ok(Val::Bool(vals_eq(&a, &b)))
            }
            Callee::Glue(Glue::Clone, _) => {
                if args.len() != 1 {
                    return Err("invalid Clone glue call in constant evaluation".into());
                }
                self.deref_val(&args[0])
            }
            _ => Err("unsupported call kind in constant evaluation".into()),
        }
    }

    fn deref_val(&mut self, v: &Val) -> Result<Val, String> {
        match v {
            Val::Ref { frame, local, path } => self.read_ref(*frame, *local, path),
            Val::ConstDataPtr(id) => self.load_const_data(*id),
            Val::ConstBlockPtr(id, targs) => self.load_const_block(*id, targs),
            other => Ok(other.clone()),
        }
    }

    fn load_const_block(&mut self, id: DefId, targs: &[Ty]) -> Result<Val, String> {
        let cv = (self.resolve_const_block)(id, targs)?;
        // a constant says what type it is; for a `const` block the value shows it
        let ty = match self.env.const_sig(id) {
            Some(sig) => ebe_sema::traits::normalize(self.env, &[], None, &sig.ty.subst(targs)),
            None => match &cv {
                ConstValue::Bool(_) => Ty::Bool,
                ConstValue::Str(_) => Ty::Str,
                ConstValue::Int(_) => Ty::I64,
                ConstValue::Float(_) => Ty::Float(FloatTy::F64),
                _ => Ty::Unit,
            },
        };
        const_to_val(&cv, &ty, self.env)
    }

    fn load_const_data(&mut self, id: DefId) -> Result<Val, String> {
        if let Some(v) = self.const_cache.get(&id) {
            return Ok(v.clone());
        }
        let sig = self.env.const_sig(id).ok_or("unknown constant in constant evaluation")?;
        let cv = (self.resolve_const)(id)?;
        let val = const_to_val(&cv, &sig.ty, self.env)?;
        self.const_cache.insert(id, val.clone());
        Ok(val)
    }

    fn resolve_place_root(
        &mut self,
        frame: usize,
        place: &Place,
    ) -> Result<(usize, LocalIdx, Vec<PathStep>), String> {
        let mut cur_frame = frame;
        let mut cur_local = place.local;
        let mut path = Vec::new();
        for proj in &place.proj {
            match proj {
                Proj::Field(i) => path.push(PathStep::Field(*i)),
                Proj::VariantField(v, i) => path.push(PathStep::VariantField(*v, *i)),
                Proj::Index(idx_local) => {
                    let idx_val = self.frames[frame]
                        .locals
                        .get(*idx_local as usize)
                        .ok_or("invalid index local")?;
                    let idx = match idx_val {
                        Val::Int(n, _) if *n >= 0 => *n as usize,
                        _ => {
                            return Err(
                                "index in constant evaluation must be a non-negative integer"
                                    .into(),
                            );
                        }
                    };
                    path.push(PathStep::Index(idx));
                }
                Proj::Deref => {
                    let target = self.read_ref(cur_frame, cur_local, &path)?;
                    match target {
                        Val::Ref { frame: f, local: l, path: p } => {
                            cur_frame = f;
                            cur_local = l;
                            path = p;
                        }
                        _ => {
                            return Err(
                                "cannot dereference non-reference in constant evaluation".into()
                            );
                        }
                    }
                }
            }
        }
        Ok((cur_frame, cur_local, path))
    }

    fn read_ref(&self, frame: usize, local: LocalIdx, path: &[PathStep]) -> Result<Val, String> {
        let mut cur = self.frames[frame]
            .locals
            .get(local as usize)
            .ok_or("invalid local in constant evaluation")?;
        for step in path {
            cur = match (cur, step) {
                (Val::Struct(fields), PathStep::Field(i)) => {
                    fields.get(*i as usize).ok_or("field out of bounds")?
                }
                (Val::Variant(v, fields), PathStep::VariantField(ev, i)) if v == ev => {
                    fields.get(*i as usize).ok_or("variant field out of bounds")?
                }
                (Val::Array(elems) | Val::Slice(elems), PathStep::Index(i)) => elems
                    .get(*i)
                    .ok_or_else(|| format!("index {i} out of bounds for length {}", elems.len()))?,
                _ => return Err("invalid place projection in constant evaluation".into()),
            };
        }
        Ok(cur.clone())
    }

    fn read_place(&mut self, frame: usize, place: &Place) -> Result<Val, String> {
        // Handle dereferencing a ConstDataPtr / ConstBlockPtr directly
        if matches!(place.proj.first(), Some(Proj::Deref)) {
            let base = self.frames[frame].locals.get(place.local as usize).cloned();
            let data = match base {
                Some(Val::ConstDataPtr(id)) => Some(self.load_const_data(id)?),
                Some(Val::ConstBlockPtr(id, targs)) => Some(self.load_const_block(id, &targs)?),
                _ => None,
            };
            if let Some(mut cur) = data {
                for proj in &place.proj[1..] {
                    cur = self.step_val(frame, cur, proj)?;
                }
                return Ok(cur);
            }
        }
        let (f, l, path) = self.resolve_place_root(frame, place)?;
        self.read_ref(f, l, &path)
    }

    fn step_val(&self, frame: usize, val: Val, proj: &Proj) -> Result<Val, String> {
        match (val, proj) {
            (Val::Struct(mut fields), Proj::Field(i)) => {
                if (*i as usize) < fields.len() {
                    Ok(fields.swap_remove(*i as usize))
                } else {
                    Err("field out of bounds".into())
                }
            }
            (Val::Variant(v, mut fields), Proj::VariantField(ev, i)) if v == *ev => {
                if (*i as usize) < fields.len() {
                    Ok(fields.swap_remove(*i as usize))
                } else {
                    Err("variant field out of bounds".into())
                }
            }
            (Val::Array(elems) | Val::Slice(elems), Proj::Index(idx_local)) => {
                let idx = match self.frames[frame].locals.get(*idx_local as usize) {
                    Some(Val::Int(n, _)) if *n >= 0 => *n as usize,
                    _ => {
                        return Err(
                            "index in constant evaluation must be a non-negative integer".into()
                        );
                    }
                };
                elems
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| format!("index {idx} out of bounds for length {}", elems.len()))
            }
            _ => Err("invalid projection on constant data".into()),
        }
    }

    fn write_place(&mut self, frame: usize, place: &Place, val: Val) -> Result<(), String> {
        let (f, l, path) = self.resolve_place_root(frame, place)?;
        let mut slot = self.frames[f]
            .locals
            .get_mut(l as usize)
            .ok_or("invalid local in constant evaluation")?;
        for step in &path {
            slot = match (slot, step) {
                (Val::Struct(fields), PathStep::Field(i)) => {
                    fields.get_mut(*i as usize).ok_or("field out of bounds")?
                }
                (Val::Variant(v, fields), PathStep::VariantField(ev, i)) => {
                    if *v != *ev {
                        return Err("variant mismatch in constant evaluation".into());
                    }
                    fields.get_mut(*i as usize).ok_or("variant field out of bounds")?
                }
                (Val::Array(elems) | Val::Slice(elems), PathStep::Index(i)) => {
                    let len = elems.len();
                    elems
                        .get_mut(*i)
                        .ok_or_else(|| format!("index {i} out of bounds for length {len}"))?
                }
                _ => {
                    return Err(
                        "cannot write through this projection in constant evaluation".into()
                    );
                }
            };
        }
        *slot = val;
        Ok(())
    }

    fn eval_operand(&mut self, frame: usize, op: &Operand) -> Result<Val, String> {
        match op {
            Operand::Copy(p) | Operand::Move(p) => self.read_place(frame, p),
            Operand::Const(c) => self.eval_const(c),
        }
    }

    fn eval_const(&mut self, c: &Const) -> Result<Val, String> {
        Ok(match c {
            Const::Int(v, Ty::Int(int)) => Val::Int(*v, *int),
            Const::Int(v, _) => Val::Int(*v, IntTy::I64),
            Const::Float(bits, Ty::Float(f)) => Val::Float(*bits, *f),
            Const::Float(bits, _) => Val::Float(*bits, FloatTy::F64),
            Const::Bool(b) => Val::Bool(*b),
            Const::Char(ch) => Val::Char(*ch),
            Const::Str(s) => Val::Str(s.clone()),
            Const::Include { hash, len, text } => {
                Val::Include { hash: *hash, len: *len, text: *text }
            }
            Const::Unit => Val::Unit,
            Const::Null(_) => Val::Null,
            Const::SizeOf(ty) | Const::AlignOf(ty)
                if ebe_sema::layout::has_error(self.env, &Default::default(), ty) =>
            {
                return Err(UNKNOWN_LAYOUT.into());
            }
            Const::SizeOf(ty) => Val::Int(self.layouts.of(ty).size as i128, IntTy::Usize),
            Const::AlignOf(ty) => Val::Int(self.layouts.of(ty).align as i128, IntTy::Usize),
            Const::NeedsDrop(ty) => Val::Bool(needs_drop(ty, self.env)),
            Const::IsCopy(ty) => Val::Bool(self.env.is_copy(ty)),
            Const::TypeId(ty) => match type_const(true, ty, self.env) {
                Const::Int(v, _) => Val::Int(v, IntTy::U64),
                _ => unreachable!(),
            },
            Const::TypeName(ty) => match type_const(false, ty, self.env) {
                Const::Str(s) => Val::Str(s),
                _ => unreachable!(),
            },
            Const::TypeInfo(ty) => Val::TypeInfo(ty.clone()),
            Const::SchemaInfo(ty) => Val::SchemaInfo(ty.clone()),
            Const::ApiInfo(id) => Val::ApiInfo(*id),
            Const::ConstData(id) => Val::ConstDataPtr(*id),
            Const::ConstBlock(id, targs) => Val::ConstBlockPtr(*id, targs.clone()),
            Const::Fn(id, targs) => Val::FnAddr(Instance::Fn(*id, targs.clone())),
            Const::VariantCtor(adt, targs, v) => {
                Val::FnAddr(Instance::Ctor(*adt, targs.clone(), *v))
            }
            _ => return Err("unsupported constant in constant evaluation".into()),
        })
    }

    fn eval_rvalue(&mut self, frame: usize, body: &Body, rv: &Rvalue) -> Result<Val, String> {
        match rv {
            Rvalue::Use(op) => self.eval_operand(frame, op),
            Rvalue::Ref(place) => {
                let (f, l, path) = self.resolve_place_root(frame, place)?;
                Ok(Val::Ref { frame: f, local: l, path })
            }
            Rvalue::BinOp(op, lhs, rhs) => {
                let a = self.eval_operand(frame, lhs)?;
                let b = self.eval_operand(frame, rhs)?;
                eval_binop(*op, a, b)
            }
            Rvalue::UnOp(op, inner) => {
                let v = self.eval_operand(frame, inner)?;
                match (op, v) {
                    (UnOp::Neg, Val::Int(n, int)) => fit(n.checked_neg(), int),
                    (UnOp::Neg, Val::Float(bits, f)) => {
                        Ok(Val::Float((-f64::from_bits(bits)).to_bits(), f))
                    }
                    (UnOp::Not, Val::Bool(b)) => Ok(Val::Bool(!b)),
                    (UnOp::Not, Val::Int(n, int)) => Ok(Val::Int(wrap_int(!n, int), int)),
                    _ => Err("unsupported unary operation in constant evaluation".into()),
                }
            }
            Rvalue::Cast(op, _from, to) => {
                let v = self.eval_operand(frame, op)?;
                eval_cast(v, to)
            }
            Rvalue::Aggregate { variant, fields, .. } => {
                let mut vals = Vec::with_capacity(fields.len());
                for f in fields {
                    vals.push(self.eval_operand(frame, f)?);
                }
                Ok(match variant {
                    Some(v) => Val::Variant(*v, vals),
                    None => Val::Struct(vals),
                })
            }
            Rvalue::Array(items) => {
                let mut vals = Vec::with_capacity(items.len());
                for item in items {
                    vals.push(self.eval_operand(frame, item)?);
                }
                Ok(Val::Array(vals))
            }
            Rvalue::Repeat(item, n) => {
                let v = self.eval_operand(frame, item)?;
                Ok(Val::Array(vec![v; *n as usize]))
            }
            Rvalue::Discriminant(place) => {
                let v = self.read_place(frame, place)?;
                match v {
                    Val::Variant(tag, _) => Ok(Val::Int(tag as i128, IntTy::U32)),
                    _ => Err("cannot read discriminant of non-enum in constant evaluation".into()),
                }
            }
            Rvalue::Len(place) => {
                let v = self.read_place(frame, place)?;
                let len = match v {
                    Val::Array(elems) | Val::Slice(elems) => elems.len() as i128,
                    Val::Str(s) => s.len() as i128,
                    Val::Include { len, .. } => len as i128,
                    _ => {
                        let pty = crate::mir::place_ty(&body.locals, place, self.env);
                        match pty {
                            Ty::Array(_, n) => n as i128,
                            _ => {
                                return Err(
                                    "cannot take length of this value in constant evaluation"
                                        .into(),
                                );
                            }
                        }
                    }
                };
                Ok(Val::Int(len, IntTy::Usize))
            }
            Rvalue::Int { op, ty, args } => {
                let Ty::Int(int) = ty else {
                    return Err("expected integer type for IntOp in constant evaluation".into());
                };
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval_operand(frame, a)?);
                }
                eval_int_op(*op, *int, &vals)
            }
            _ => Err("unsupported operation in constant evaluation".into()),
        }
    }
}

/// The result of an operation on integers of type `int`; `None` for one outside `i128`.
fn fit(exact: Option<i128>, int: IntTy) -> Result<Val, String> {
    let (min, max) = int.range();
    match exact {
        Some(value) if min <= value && value <= max => Ok(Val::Int(wrap_int(value, int), int)),
        _ => Err(format!("{OUT_OF_RANGE} `{}`", int.name())),
    }
}

fn eval_binop(op: BinOp, a: Val, b: Val) -> Result<Val, String> {
    match (a, b) {
        (Val::Int(x, int), Val::Int(y, _)) => {
            let cmp = match op {
                BinOp::Eq => Some(x == y),
                BinOp::Ne => Some(x != y),
                BinOp::Lt => Some(x < y),
                BinOp::Le => Some(x <= y),
                BinOp::Gt => Some(x > y),
                BinOp::Ge => Some(x >= y),
                _ => None,
            };
            if let Some(res) = cmp {
                return Ok(Val::Bool(res));
            }
            let bits = int.bits();
            let exact = match op {
                BinOp::Add => Some(x.checked_add(y)),
                BinOp::Sub => Some(x.checked_sub(y)),
                BinOp::Mul => Some(x.checked_mul(y)),
                BinOp::Div if y != 0 => Some(x.checked_div(y)),
                // `MIN % -1` is zero, and yet the division it stands for does not fit
                BinOp::Rem if y == -1 && x == int.range().0 && int.signed() => Some(None),
                _ => None,
            };
            if let Some(exact) = exact {
                return fit(exact, int);
            }
            let res = match op {
                BinOp::Div if y == 0 => {
                    return Err("division by zero in constant evaluation".into());
                }
                BinOp::Rem if y == 0 => {
                    return Err("remainder by zero in constant evaluation".into());
                }
                BinOp::Rem => wrap_int(x.wrapping_rem(y), int),
                BinOp::BitAnd => wrap_int(x & y, int),
                BinOp::BitOr => wrap_int(x | y, int),
                BinOp::BitXor => wrap_int(x ^ y, int),
                BinOp::Shl => {
                    let sh = (y as u32) & (bits - 1);
                    wrap_int(((x as u128) << sh) as i128, int)
                }
                BinOp::Shr => {
                    let sh = (y as u32) & (bits - 1);
                    if int.signed() {
                        wrap_int(x >> sh, int)
                    } else {
                        let mask = (1u128 << bits) - 1;
                        wrap_int((((x as u128) & mask) >> sh) as i128, int)
                    }
                }
                _ => return Err("unsupported integer binary op in constant evaluation".into()),
            };
            Ok(Val::Int(res, int))
        }
        (Val::Float(xb, f), Val::Float(yb, _)) => {
            let (x, y) = (f64::from_bits(xb), f64::from_bits(yb));
            let cmp = match op {
                BinOp::Eq => Some(x == y),
                BinOp::Ne => Some(x != y),
                BinOp::Lt => Some(x < y),
                BinOp::Le => Some(x <= y),
                BinOp::Gt => Some(x > y),
                BinOp::Ge => Some(x >= y),
                _ => None,
            };
            if let Some(res) = cmp {
                return Ok(Val::Bool(res));
            }
            let res = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                BinOp::Rem => x % y,
                _ => return Err("unsupported float binary op in constant evaluation".into()),
            };
            Ok(Val::Float(round_float(res, f).to_bits(), f))
        }
        (Val::Bool(x), Val::Bool(y)) => Ok(Val::Bool(match op {
            BinOp::Eq => x == y,
            BinOp::Ne | BinOp::BitXor => x != y,
            BinOp::BitAnd => x && y,
            BinOp::BitOr => x || y,
            _ => return Err("unsupported bool binary op in constant evaluation".into()),
        })),
        (Val::Char(x), Val::Char(y)) => Ok(Val::Bool(match op {
            BinOp::Eq => x == y,
            BinOp::Ne => x != y,
            BinOp::Lt => x < y,
            BinOp::Le => x <= y,
            BinOp::Gt => x > y,
            BinOp::Ge => x >= y,
            _ => return Err("unsupported char binary op in constant evaluation".into()),
        })),
        (Val::Str(x), Val::Str(y)) => Ok(Val::Bool(match op {
            BinOp::Eq => x == y,
            BinOp::Ne => x != y,
            _ => return Err("unsupported str binary op in constant evaluation".into()),
        })),
        _ => Err("mismatched operand types in constant evaluation".into()),
    }
}

fn eval_cast(v: Val, to: &Ty) -> Result<Val, String> {
    match (v, to) {
        (Val::Int(n, _), Ty::Int(int)) => Ok(Val::Int(wrap_int(n, *int), *int)),
        (Val::Float(bits, _), Ty::Int(int)) => {
            let (min, max) = int.range();
            let f = f64::from_bits(bits);
            let whole = if f.is_nan() { 0 } else { f as i128 };
            Ok(Val::Int(whole.clamp(min, max), *int))
        }
        (Val::Bool(b), Ty::Int(int)) => Ok(Val::Int(b as i128, *int)),
        (Val::Char(c), Ty::Int(int)) => Ok(Val::Int(wrap_int(c as i128, *int), *int)),
        (Val::Variant(tag, _), Ty::Int(int)) => Ok(Val::Int(wrap_int(tag as i128, *int), *int)),
        (Val::Int(n, _), Ty::Float(f)) => Ok(Val::Float(round_float(n as f64, *f).to_bits(), *f)),
        (Val::Float(bits, _), Ty::Float(f)) => {
            Ok(Val::Float(round_float(f64::from_bits(bits), *f).to_bits(), *f))
        }
        (Val::Int(n, _), Ty::Char) => Ok(Val::Char(char::from_u32(n as u32).unwrap_or('\0'))),
        (v @ Val::Bool(_), Ty::Bool)
        | (v @ Val::Char(_), Ty::Char)
        | (v @ Val::Str(_), Ty::Str) => Ok(v),
        _ => Err("unsupported cast in constant evaluation".into()),
    }
}

fn eval_int_op(op: IntOp, int: IntTy, args: &[Val]) -> Result<Val, String> {
    let bits = int.bits();
    let mask = (1u128 << bits) - 1;
    let first = match args.first() {
        Some(Val::Int(v, _)) => (*v as u128) & mask,
        _ => return Err("expected integer operand for IntOp".into()),
    };
    let out = match op {
        IntOp::CountOnes => first.count_ones() as i128,
        IntOp::LeadingZeros => (first.leading_zeros() - (128 - bits)) as i128,
        IntOp::TrailingZeros => {
            if first == 0 {
                bits as i128
            } else {
                first.trailing_zeros() as i128
            }
        }
        IntOp::RotateLeft => {
            let n = match args.get(1) {
                Some(Val::Int(r, _)) => (*r as u32) % bits,
                _ => return Err("expected shift amount".into()),
            };
            let rot = ((first << n) | (first >> ((bits - n) % bits))) & mask;
            return Ok(Val::Int(wrap_int(rot as i128, int), int));
        }
        IntOp::RotateRight => {
            let n = match args.get(1) {
                Some(Val::Int(r, _)) => (*r as u32) % bits,
                _ => return Err("expected shift amount".into()),
            };
            let rot = ((first >> n) | (first << ((bits - n) % bits))) & mask;
            return Ok(Val::Int(wrap_int(rot as i128, int), int));
        }
        IntOp::SwapBytes => {
            let bytes = (bits / 8) as usize;
            let mut arr = first.to_le_bytes();
            arr[..bytes].reverse();
            let swapped = u128::from_le_bytes(arr) & mask;
            return Ok(Val::Int(wrap_int(swapped as i128, int), int));
        }
        IntOp::WrappingAdd | IntOp::WrappingSub | IntOp::WrappingMul => {
            let (Some(Val::Int(a, _)), Some(Val::Int(b, _))) = (args.first(), args.get(1)) else {
                return Err("expected integer operands for wrapping arithmetic".into());
            };
            // the low bits of the result are right even where `i128` itself wraps
            let exact = match op {
                IntOp::WrappingAdd => a.wrapping_add(*b),
                IntOp::WrappingSub => a.wrapping_sub(*b),
                _ => a.wrapping_mul(*b),
            };
            return Ok(Val::Int(wrap_int(exact, int), int));
        }
        IntOp::AddOverflows | IntOp::SubOverflows | IntOp::MulOverflows => {
            let (Some(Val::Int(a, _)), Some(Val::Int(b, _))) = (args.first(), args.get(1)) else {
                return Err("expected integer operands for overflow check".into());
            };
            let (min, max) = int.range();
            let exact = match op {
                IntOp::AddOverflows => a.checked_add(*b),
                IntOp::SubOverflows => a.checked_sub(*b),
                IntOp::MulOverflows => a.checked_mul(*b),
                _ => unreachable!(),
            };
            let overflows = match exact {
                Some(r) => r < min || r > max,
                None => true,
            };
            return Ok(Val::Bool(overflows));
        }
        IntOp::MulHigh => {
            let (Some(Val::Int(a, _)), Some(Val::Int(b, _))) = (args.first(), args.get(1)) else {
                return Err("expected integer operands for mul_high".into());
            };
            let hi = if int.signed() {
                (a * b) >> bits
            } else {
                let prod = ((*a as u128) & mask) * ((*b as u128) & mask);
                (prod >> bits) as i128
            };
            return Ok(Val::Int(wrap_int(hi, int), int));
        }
    };
    Ok(Val::Int(out, IntTy::U32))
}

fn vals_eq(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Unit, Val::Unit) => true,
        (Val::Int(x, _), Val::Int(y, _)) => x == y,
        (Val::Float(x, _), Val::Float(y, _)) => f64::from_bits(*x) == f64::from_bits(*y),
        (Val::Bool(x), Val::Bool(y)) => x == y,
        (Val::Char(x), Val::Char(y)) => x == y,
        (Val::Str(x), Val::Str(y)) => x == y,
        (Val::Struct(xs), Val::Struct(ys))
        | (Val::Array(xs), Val::Array(ys))
        | (Val::Slice(xs), Val::Slice(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| vals_eq(x, y))
        }
        (Val::Variant(vx, xs), Val::Variant(vy, ys)) => {
            vx == vy && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| vals_eq(x, y))
        }
        _ => false,
    }
}

/// A compiler-known floating-point operation, evaluated in software so the same source
/// produces the same constant on every build machine.
fn eval_builtin(name: &str, args: &[Val]) -> Result<Val, String> {
    fn number(name: &str, v: &Val) -> Result<(f64, FloatTy), String> {
        match v {
            Val::Float(bits, f) => Ok((f64::from_bits(*bits), *f)),
            _ => Err(format!("builtin `{name}` expects a floating-point argument")),
        }
    }
    fn unary(
        name: &str,
        args: &[Val],
        f: impl Fn(f64) -> f64,
        ff: impl Fn(f32) -> f32,
    ) -> Result<Val, String> {
        let (x, ty) = number(
            name,
            args.first().ok_or_else(|| format!("builtin `{name}` needs an argument"))?,
        )?;
        if args.len() != 1 {
            return Err(format!("builtin `{name}` takes one argument"));
        }
        Ok(match ty {
            FloatTy::F64 => Val::Float(f(x).to_bits(), ty),
            FloatTy::F32 => Val::Float((ff(x as f32) as f64).to_bits(), ty),
        })
    }
    fn binary(
        name: &str,
        args: &[Val],
        f: impl Fn(f64, f64) -> f64,
        ff: impl Fn(f32, f32) -> f32,
    ) -> Result<Val, String> {
        if args.len() != 2 {
            return Err(format!("builtin `{name}` takes two arguments"));
        }
        let (x, ty) = number(name, &args[0])?;
        let (y, ty2) = number(name, &args[1])?;
        if ty != ty2 {
            return Err(format!("builtin `{name}` arguments have different types"));
        }
        Ok(match ty {
            FloatTy::F64 => Val::Float(f(x, y).to_bits(), ty),
            FloatTy::F32 => Val::Float((ff(x as f32, y as f32) as f64).to_bits(), ty),
        })
    }
    fn ternary(
        name: &str,
        args: &[Val],
        f: impl Fn(f64, f64, f64) -> f64,
        ff: impl Fn(f32, f32, f32) -> f32,
    ) -> Result<Val, String> {
        if args.len() != 3 {
            return Err(format!("builtin `{name}` takes three arguments"));
        }
        let (x, ty) = number(name, &args[0])?;
        let (y, ty2) = number(name, &args[1])?;
        let (z, ty3) = number(name, &args[2])?;
        if ty != ty2 || ty != ty3 {
            return Err(format!("builtin `{name}` arguments have different types"));
        }
        Ok(match ty {
            FloatTy::F64 => Val::Float(f(x, y, z).to_bits(), ty),
            FloatTy::F32 => Val::Float((ff(x as f32, y as f32, z as f32) as f64).to_bits(), ty),
        })
    }
    match name {
        "sqrt" => unary(name, args, libm::sqrt, libm::sqrtf),
        "cbrt" => unary(name, args, libm::cbrt, libm::cbrtf),
        "exp" => unary(name, args, libm::exp, libm::expf),
        "log" => unary(name, args, libm::log, libm::logf),
        "log10" => unary(name, args, libm::log10, libm::log10f),
        "log2" => unary(name, args, libm::log2, libm::log2f),
        "sin" => unary(name, args, libm::sin, libm::sinf),
        "cos" => unary(name, args, libm::cos, libm::cosf),
        "tan" => unary(name, args, libm::tan, libm::tanf),
        "asin" => unary(name, args, libm::asin, libm::asinf),
        "acos" => unary(name, args, libm::acos, libm::acosf),
        "atan" => unary(name, args, libm::atan, libm::atanf),
        "floor" => unary(name, args, libm::floor, libm::floorf),
        "ceil" => unary(name, args, libm::ceil, libm::ceilf),
        "round" => unary(name, args, libm::round, libm::roundf),
        "trunc" => unary(name, args, libm::trunc, libm::truncf),
        "fabs" => unary(name, args, libm::fabs, libm::fabsf),
        "pow" => binary(name, args, libm::pow, libm::powf),
        "fma" => ternary(name, args, libm::fma, libm::fmaf),
        "atan2" => binary(name, args, libm::atan2, libm::atan2f),
        "hypot" => binary(name, args, libm::hypot, libm::hypotf),
        "fmod" => binary(name, args, libm::fmod, libm::fmodf),
        _ => Err(format!("builtin `{name}` is not supported in constant evaluation")),
    }
}
