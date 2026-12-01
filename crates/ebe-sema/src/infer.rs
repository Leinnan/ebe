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

#[derive(Default)]
pub struct InferTable {
    vars: Vec<(VarKind, Option<Ty>)>,
}

impl InferTable {
    pub fn fresh(&mut self, kind: VarKind) -> Ty {
        self.vars.push((kind, None));
        Ty::Infer(self.vars.len() as u32 - 1)
    }

    /// The state of every variable, to go back to after a unification that was only a try.
    pub fn snapshot(&self) -> Vec<(VarKind, Option<Ty>)> {
        self.vars.clone()
    }

    /// Forget everything bound and every variable made since `snapshot`.
    pub fn restore(&mut self, snapshot: Vec<(VarKind, Option<Ty>)>) {
        self.vars = snapshot;
    }

    /// Follow bound variables at the top level only.
    pub fn shallow(&self, ty: &Ty) -> Ty {
        let mut cur = ty;
        loop {
            match cur {
                Ty::Infer(v) => match &self.vars[*v as usize].1 {
                    Some(bound) => cur = bound,
                    None => return cur.clone(),
                },
                _ => return cur.clone(),
            }
        }
    }

    /// Fully substitute bound variables.
    pub fn resolve(&self, ty: &Ty) -> Ty {
        self.shallow(ty).map_parts(&mut |t| self.resolve(t))
    }

    fn occurs(&self, var: u32, ty: &Ty) -> bool {
        let mut found = false;
        self.resolve(ty).walk(&mut |t| found |= *t == Ty::Infer(var));
        found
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
        self.vars[var as usize].1 = Some(ty);
        true
    }

    pub fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        let a = self.shallow(a);
        let b = self.shallow(b);
        match (&a, &b) {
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
            _ => a == b,
        }
    }

    /// Settle the type of a literal that is still open on its default, `i32` or `f64`.
    /// Returns what `ty` is afterwards.
    pub fn default_literal(&mut self, ty: &Ty) -> Ty {
        if let Ty::Infer(v) = self.shallow(ty) {
            let default = match self.vars[v as usize].0 {
                VarKind::Int => Ty::Int(IntTy::I32),
                VarKind::Float => Ty::Float(FloatTy::F64),
                VarKind::General => return Ty::Infer(v),
            };
            self.vars[v as usize].1 = Some(default.clone());
            return default;
        }
        self.shallow(ty)
    }

    /// A type as a message should show it: a literal whose type is still open is shown as
    /// the type it would default to (`i32`, `f64`) rather than as an unknown.
    pub fn for_display(&self, ty: &Ty) -> Ty {
        fn go(table: &InferTable, ty: &Ty) -> Ty {
            match ty {
                Ty::Infer(v) => match table.vars[*v as usize].0 {
                    VarKind::Int => Ty::Int(IntTy::I32),
                    VarKind::Float => Ty::Float(FloatTy::F64),
                    VarKind::General => Ty::Infer(*v),
                },
                other => other.map_parts(&mut |t| go(table, t)),
            }
        }
        go(self, &self.resolve(ty))
    }

    /// Give every unbound literal variable its default type.
    pub fn apply_defaults(&mut self) {
        for i in 0..self.vars.len() {
            if self.vars[i].1.is_none() {
                match self.vars[i].0 {
                    VarKind::Int => self.vars[i].1 = Some(Ty::Int(IntTy::I32)),
                    VarKind::Float => self.vars[i].1 = Some(Ty::Float(FloatTy::F64)),
                    VarKind::General => {}
                }
            }
        }
    }
}
