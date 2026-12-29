//! Unification table for local type inference.

use crate::ty::{FloatTy, IntTy, Ty};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    General,
    /// Type of an unsuffixed integer literal; defaults to `i32`.
    Int,
    /// Type of an unsuffixed float literal; defaults to `f64`.
    Float,
}

#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    vars_len: usize,
    undo_len: usize,
}

#[derive(Default)]
pub struct InferTable {
    vars: Vec<(VarKind, Option<Ty>)>,
    undo: Vec<(u32, Option<Ty>)>,
    snapshot_depth: u32,
    bindings: u64,
}

impl InferTable {
    pub fn fresh(&mut self, kind: VarKind) -> Ty {
        self.vars.push((kind, None));
        Ty::Infer(self.vars.len() as u32 - 1)
    }

    /// Save the current state so a speculative unification can be undone without cloning the
    /// entire variable table.
    pub fn snapshot(&mut self) -> Snapshot {
        self.snapshot_depth += 1;
        Snapshot { vars_len: self.vars.len(), undo_len: self.undo.len() }
    }

    /// Forget everything bound and every variable made since `snapshot`.
    pub fn restore(&mut self, snapshot: Snapshot) {
        while self.undo.len() > snapshot.undo_len {
            let (var, prev) = self.undo.pop().unwrap();
            self.vars[var as usize].1 = prev;
        }
        self.vars.truncate(snapshot.vars_len);
        self.snapshot_depth -= 1;
    }

    /// Keep everything bound since `snapshot`.
    pub fn commit(&mut self, _snapshot: Snapshot) {
        self.snapshot_depth -= 1;
        if self.snapshot_depth == 0 {
            self.undo.clear();
        }
    }

    /// How many times a variable has been bound: it grows whenever something is learnt.
    pub fn bindings(&self) -> u64 {
        self.bindings
    }

    /// Whether `ty` has a variable in it that is not bound yet.
    pub fn is_open(&self, ty: &Ty) -> bool {
        match self.shallow_ref(ty) {
            Ty::Infer(_) => true,
            head if !head.has_infer() => false,
            head => {
                let mut open = false;
                head.walk(&mut |t| {
                    open = open || matches!(t, Ty::Infer(v) if self.is_open(&Ty::Infer(*v)))
                });
                open
            }
        }
    }

    fn set_binding(&mut self, var: u32, val: Ty) {
        self.bindings += 1;
        let prev = self.vars[var as usize].1.replace(val);
        if self.snapshot_depth > 0 {
            self.undo.push((var, prev));
        }
    }

    /// Follow bound variables at the top level without cloning.
    /// What kind of variable `ty` is, if it is a variable still open.
    pub fn open_kind(&self, ty: &Ty) -> Option<VarKind> {
        match self.shallow(ty) {
            Ty::Infer(v) => Some(self.vars[v as usize].0),
            _ => None,
        }
    }

    pub fn shallow_ref<'a>(&'a self, ty: &'a Ty) -> &'a Ty {
        let mut cur = ty;
        loop {
            match cur {
                Ty::Infer(v) => match &self.vars[*v as usize].1 {
                    Some(bound) => cur = bound,
                    None => return cur,
                },
                _ => return cur,
            }
        }
    }

    /// Follow bound variables at the top level only.
    pub fn shallow(&self, ty: &Ty) -> Ty {
        self.shallow_ref(ty).clone()
    }

    /// Fully substitute bound variables.
    pub fn resolve(&self, ty: &Ty) -> Ty {
        let head = self.shallow_ref(ty);
        if !head.has_infer() {
            return head.clone();
        }
        head.map_parts(&mut |t| self.resolve(t))
    }

    /// Fully substitute bound variables, turning any remaining unbound variable into `()`.
    pub fn resolve_or_unit(&self, ty: &Ty) -> Ty {
        let head = self.shallow_ref(ty);
        match head {
            Ty::Infer(_) => Ty::Unit,
            other if !other.has_infer() => other.clone(),
            other => other.map_parts(&mut |t| self.resolve_or_unit(t)),
        }
    }

    fn occurs(&self, var: u32, ty: &Ty) -> bool {
        match self.shallow_ref(ty) {
            Ty::Infer(v) => *v == var,
            Ty::Adt(_, targs) => targs.iter().any(|t| self.occurs(var, t)),
            Ty::Ref(t, _) | Ty::Ptr(t) | Ty::Array(t, _) | Ty::Slice(t, _) => self.occurs(var, t),
            Ty::FnPtr(ps, r) => ps.iter().any(|t| self.occurs(var, t)) || self.occurs(var, r),
            Ty::Proj(p) => {
                self.occurs(var, &p.self_ty) || p.trait_ref.args.iter().any(|t| self.occurs(var, t))
            }
            Ty::Dyn(d) => {
                d.trait_ref.args.iter().any(|t| self.occurs(var, t))
                    || d.assoc.iter().any(|t| self.occurs(var, t))
            }
            Ty::Opaque(o) => o.args.iter().any(|t| self.occurs(var, t)),
            _ => false,
        }
    }

    fn bind(&mut self, var: u32, ty: Ty) -> bool {
        let kind = self.vars[var as usize].0;
        let ok = match (kind, &ty) {
            (_, Ty::Error) => true,
            // variable-to-variable links are kind-checked by `unify`
            (_, Ty::Infer(_)) => true,
            (VarKind::General, _) => true,
            (VarKind::Int, Ty::Int(_)) => true,
            (VarKind::Float, Ty::Float(_)) => true,
            _ => false,
        };
        if !ok || self.occurs(var, &ty) {
            return false;
        }
        self.set_binding(var, ty);
        true
    }

    pub fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        // Avoid cloning `a` and `b` when neither is a bound inference variable.
        let a_owned;
        let a = match a {
            Ty::Infer(_) => {
                a_owned = self.shallow(a);
                &a_owned
            }
            _ => a,
        };
        let b_owned;
        let b = match b {
            Ty::Infer(_) => {
                b_owned = self.shallow(b);
                &b_owned
            }
            _ => b,
        };
        match (a, b) {
            (Ty::Infer(x), Ty::Infer(y)) => {
                if x == y {
                    return true;
                }
                let (kx, ky) = (self.vars[*x as usize].0, self.vars[*y as usize].0);
                if kx == VarKind::General {
                    self.bind(*x, b.clone())
                } else if ky == VarKind::General || kx == ky {
                    self.bind(*y, a.clone())
                } else {
                    false
                }
            }
            (Ty::Never, _) | (_, Ty::Never) => true,
            (Ty::Infer(x), other) | (other, Ty::Infer(x)) => self.bind(*x, other.clone()),
            (Ty::Error, _) | (_, Ty::Error) => true,
            (Ty::Adt(i, xs), Ty::Adt(j, ys)) => {
                i == j && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y))
            }
            (Ty::Ref(x, m), Ty::Ref(y, n)) => m == n && self.unify(x, y),
            (Ty::Ptr(x), Ty::Ptr(y)) => self.unify(x, y),
            (Ty::Slice(x, m), Ty::Slice(y, n)) => m == n && self.unify(x, y),
            (Ty::Array(x, n), Ty::Array(y, m)) => n == m && self.unify(x, y),
            (Ty::FnPtr(xs, xr), Ty::FnPtr(ys, yr)) => {
                xs.len() == ys.len()
                    && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y))
                    && self.unify(xr, yr)
            }
            // the same associated type of the same trait, for types that are the same
            (Ty::Proj(x), Ty::Proj(y)) => {
                x.assoc == y.assoc
                    && x.trait_ref.trait_id == y.trait_ref.trait_id
                    && x.trait_ref.args.len() == y.trait_ref.args.len()
                    && self.unify(&x.self_ty, &y.self_ty)
                    && x.trait_ref.args.iter().zip(&y.trait_ref.args).all(|(x, y)| self.unify(x, y))
            }
            (Ty::Dyn(x), Ty::Dyn(y)) => {
                x.trait_ref.trait_id == y.trait_ref.trait_id
                    && x.trait_ref.args.len() == y.trait_ref.args.len()
                    && x.assoc.len() == y.assoc.len()
                    && x.trait_ref.args.iter().zip(&y.trait_ref.args).all(|(x, y)| self.unify(x, y))
                    && x.assoc.iter().zip(&y.assoc).all(|(x, y)| self.unify(x, y))
            }
            (Ty::Opaque(x), Ty::Opaque(y)) => {
                x.def == y.def
                    && x.index == y.index
                    && x.args.len() == y.args.len()
                    && x.args.iter().zip(&y.args).all(|(x, y)| self.unify(x, y))
            }
            _ => a == b,
        }
    }

    /// Whether `ty` is the type of a literal number that nothing has given a type yet.
    pub fn is_number_var(&self, ty: &Ty) -> bool {
        matches!(*self.shallow_ref(ty), Ty::Infer(v) if !matches!(self.vars[v as usize].0, VarKind::General))
    }

    /// Settle the type of a literal that is still open on its default, `i32` or `f64`.
    /// Returns what `ty` is afterwards.
    pub fn default_literal(&mut self, ty: &Ty) -> Ty {
        if let Ty::Infer(v) = *self.shallow_ref(ty) {
            let default = match self.vars[v as usize].0 {
                VarKind::Int => Ty::Int(IntTy::I32),
                VarKind::Float => Ty::Float(FloatTy::F64),
                VarKind::General => return Ty::Infer(v),
            };
            self.set_binding(v, default.clone());
            return default;
        }
        self.shallow(ty)
    }

    /// A type as a message should show it: a literal whose type is still open is shown as
    /// the type it would default to (`i32`, `f64`) rather than as an unknown.
    pub fn for_display(&self, ty: &Ty) -> Ty {
        fn go(table: &InferTable, ty: &Ty) -> Ty {
            match table.shallow_ref(ty) {
                Ty::Infer(v) => match table.vars[*v as usize].0 {
                    VarKind::Int => Ty::Int(IntTy::I32),
                    VarKind::Float => Ty::Float(FloatTy::F64),
                    VarKind::General => Ty::Infer(*v),
                },
                other => other.map_parts(&mut |t| go(table, t)),
            }
        }
        go(self, ty)
    }

    /// Give every unbound literal variable its default type.
    pub fn apply_defaults(&mut self) {
        for i in 0..self.vars.len() {
            if self.vars[i].1.is_none() {
                match self.vars[i].0 {
                    VarKind::Int => self.set_binding(i as u32, Ty::Int(IntTy::I32)),
                    VarKind::Float => self.set_binding(i as u32, Ty::Float(FloatTy::F64)),
                    VarKind::General => {}
                }
            }
        }
    }
}
