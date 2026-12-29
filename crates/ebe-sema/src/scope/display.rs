use super::*;

impl Env {
    /// Human readable type, for diagnostics and hover.
    pub fn display(&self, ty: &Ty, generics: &[String]) -> String {
        self.display_with(ty, generics, Naming::Short)
    }

    /// Like `display`, with every struct and enum named by its package: `shapes::Circle`,
    /// `Vec<shapes::Circle>`. Types of the program's own root package and of `core` itself
    /// stand without one. The same type has the same path in every build.
    pub fn display_path(&self, ty: &Ty) -> String {
        self.display_with(ty, &[], Naming::Path)
    }

    /// The text a type's number (`type_id::<T>()`, `TypeInfo.id`) is made from: every struct,
    /// enum and trait named by its package, `core` and the root package (written `::`)
    /// included, so that no two types share it. The same type has the same key in every build.
    pub fn type_key(&self, ty: &Ty) -> String {
        self.display_with(ty, &[], Naming::Key)
    }

    fn display_with(&self, ty: &Ty, generics: &[String], naming: Naming) -> String {
        let mut out = String::new();
        self.write_ty(ty, generics, naming, &mut |text, _| out.push_str(text));
        out
    }

    /// The text `display` gives for a type, handed over piece by piece. The name of a struct
    /// or an enum comes as a piece of its own, together with the type it names, so that a
    /// reader of the pieces can tell which parts of the text refer to which declaration.
    pub fn display_pieces(
        &self,
        ty: &Ty,
        generics: &[String],
        out: &mut dyn FnMut(&str, Option<DefId>),
    ) {
        self.write_ty(ty, generics, Naming::Short, out);
    }

    fn write_ty(
        &self,
        ty: &Ty,
        generics: &[String],
        naming: Naming,
        out: &mut dyn FnMut(&str, Option<DefId>),
    ) {
        let list = |items: &[Ty], out: &mut dyn FnMut(&str, Option<DefId>)| {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out(", ", None);
                }
                self.write_ty(item, generics, naming, out);
            }
        };
        if let Some(elems) = self.tuple_elems(ty) {
            out("(", None);
            list(elems, out);
            out(")", None);
            return;
        }
        if let Some((params, ret)) = self.closure_sig(ty) {
            out(self.closure_kind(ty).map_or("", ClosureKind::prefix), None);
            out("|", None);
            list(params, out);
            out("|", None);
            if *ret != Ty::Unit {
                out(" -> ", None);
                self.write_ty(ret, generics, naming, out);
            }
            return;
        }
        match ty {
            Ty::Int(i) => out(i.name(), None),
            Ty::Float(f) => out(f.name(), None),
            Ty::Bool => out("bool", None),
            Ty::Char => out("char", None),
            Ty::Str => out("str", None),
            Ty::Unit => out("()", None),
            Ty::Never => out("!", None),
            Ty::Adt(id, args) => {
                match self.adt(*id) {
                    None => out("?", None),
                    Some(a) => out(&naming.name(&a.package, &a.name), Some(*id)),
                }
                if !args.is_empty() {
                    out("<", None);
                    list(args, out);
                    out(">", None);
                }
            }
            Ty::Ref(t, mutable) => {
                out(if *mutable { "&mut " } else { "&" }, None);
                self.write_ty(t, generics, naming, out);
            }
            Ty::Ptr(t) => {
                out("*", None);
                self.write_ty(t, generics, naming, out);
            }
            Ty::Array(t, n) => {
                out("[", None);
                self.write_ty(t, generics, naming, out);
                out(&format!("; {n}]"), None);
            }
            Ty::Slice(t, mutable) => {
                out(if *mutable { "[mut " } else { "[" }, None);
                self.write_ty(t, generics, naming, out);
                out("]", None);
            }
            Ty::FnPtr(ps, r) => {
                out("fn(", None);
                list(ps, out);
                out(")", None);
                if **r != Ty::Unit {
                    out(" -> ", None);
                    self.write_ty(r, generics, naming, out);
                }
            }
            Ty::Param(i) => match generics.get(*i as usize) {
                Some(name) => out(name, None),
                None => out(&format!("T{i}"), None),
            },
            Ty::Dyn(d) => {
                let tr = self.trait_def(d.trait_ref.trait_id);
                out("dyn ", None);
                let name =
                    tr.map_or_else(|| "?".to_string(), |t| naming.trait_name(&t.package, &t.name));
                out(&name, Some(d.trait_ref.trait_id));
                if !d.trait_ref.args.is_empty() || !d.assoc.is_empty() {
                    out("<", None);
                    list(&d.trait_ref.args, out);
                    for (i, ty) in d.assoc.iter().enumerate() {
                        if i > 0 || !d.trait_ref.args.is_empty() {
                            out(", ", None);
                        }
                        let name =
                            tr.and_then(|t| t.assoc_types.get(i)).map_or("?", String::as_str);
                        out(&format!("{name} = "), None);
                        self.write_ty(ty, generics, naming, out);
                    }
                    out(">", None);
                }
            }
            Ty::Opaque(o) => {
                out("impl ", None);
                let found = self.fn_sig(o.def).and_then(|s| s.opaques.get(o.index as usize));
                let bounds = found.map_or(&[][..], |o| &o.bounds);
                for (i, bound) in bounds.iter().enumerate() {
                    if i > 0 {
                        out(" + ", None);
                    }
                    let bound = bound.subst(&o.args);
                    let tr = self.trait_def(bound.trait_ref.trait_id);
                    let name = tr.map_or_else(
                        || "?".to_string(),
                        |t| naming.trait_name(&t.package, &t.name),
                    );
                    out(&name, Some(bound.trait_ref.trait_id));
                    if !bound.trait_ref.args.is_empty() || !bound.assoc_eq.is_empty() {
                        out("<", None);
                        list(&bound.trait_ref.args, out);
                        for (i, (index, ty)) in bound.assoc_eq.iter().enumerate() {
                            if i > 0 || !bound.trait_ref.args.is_empty() {
                                out(", ", None);
                            }
                            let name = tr
                                .and_then(|t| t.assoc_types.get(*index as usize))
                                .map_or("?", String::as_str);
                            out(&format!("{name} = "), None);
                            self.write_ty(ty, generics, naming, out);
                        }
                        out(">", None);
                    }
                }
            }
            Ty::Proj(p) => {
                self.write_ty(&p.self_ty, generics, naming, out);
                let name = self
                    .trait_def(p.trait_ref.trait_id)
                    .and_then(|t| t.assoc_types.get(p.assoc as usize))
                    .map_or("?", String::as_str);
                out(&format!("::{name}"), None);
            }
            Ty::Infer(_) => out("_", None),
            Ty::Error => out("{unknown}", None),
        }
    }

    /// A trait with its arguments, as it is written: `Add<f64>`.
    pub fn display_trait(&self, tr: &TraitRef, generics: &[String]) -> String {
        let name = self.trait_def(tr.trait_id).map_or("?", |t| t.name.as_str());
        if tr.args.is_empty() {
            return name.to_string();
        }
        let args: Vec<String> = tr.args.iter().map(|a| self.display(a, generics)).collect();
        format!("{name}<{}>", args.join(", "))
    }

    pub fn display_sig(&self, sig: &FnSig) -> String {
        let mut out = String::new();
        self.sig_pieces(sig, true, &mut |text, _| out.push_str(text));
        out
    }

    /// The text `display_sig` gives, handed over piece by piece as `display_pieces` hands
    /// over a type: the name of a struct, an enum or a trait comes as a piece of its own,
    /// with what it names. `with_parent` puts the type a method belongs to before its name.
    pub fn sig_pieces(
        &self,
        sig: &FnSig,
        with_parent: bool,
        out: &mut dyn FnMut(&str, Option<DefId>),
    ) {
        if sig.unchecked {
            out("unchecked ", None);
        }
        out("fn ", None);
        if with_parent && let Some(parent) = sig.parent.and_then(|p| self.adt(p)) {
            out(&parent.name, Some(parent.id));
            out("::", None);
        }
        out(&sig.name, None);
        let own_start = sig.impl_arity as usize;
        // the function's own bounds: with the parameter they are on when that is its own,
        // after `where` otherwise
        let own_bounds = &sig.bounds[(sig.own_bounds as usize).min(sig.bounds.len())..];
        let is_own = |ty: &Ty| matches!(ty, Ty::Param(i) if *i as usize >= own_start);
        if sig.generics.len() > own_start {
            out("<", None);
            for (i, name) in sig.generics[own_start..].iter().enumerate() {
                if i > 0 {
                    out(", ", None);
                }
                out(name, None);
                let param = Ty::Param((own_start + i) as u32);
                for (j, bound) in own_bounds.iter().filter(|b| b.ty == param).enumerate() {
                    out(if j == 0 { ": " } else { " + " }, None);
                    self.bound_pieces(bound, &sig.generics, out);
                }
            }
            out(">", None);
        }
        out("(", None);
        for (i, (name, ty)) in sig.params.iter().enumerate() {
            if i > 0 {
                out(", ", None);
            }
            match (i, sig.self_kind) {
                (0, Some(SelfKind::Value)) => out("self", None),
                (0, Some(SelfKind::Ref)) => out("&self", None),
                (0, Some(SelfKind::RefMut)) => out("&mut self", None),
                _ => {
                    out(&format!("{name}: "), None);
                    self.write_ty(ty, &sig.generics, Naming::Short, out);
                }
            }
        }
        if sig.variadic {
            out(if sig.params.is_empty() { "..." } else { ", ..." }, None);
        }
        out(")", None);
        if sig.ret != Ty::Unit {
            out(" -> ", None);
            self.write_ty(&sig.ret, &sig.generics, Naming::Short, out);
        }
        for (j, bound) in own_bounds.iter().filter(|b| !is_own(&b.ty)).enumerate() {
            out(if j == 0 { " where " } else { ", " }, None);
            self.write_ty(&bound.ty, &sig.generics, Naming::Short, out);
            out(": ", None);
            self.bound_pieces(bound, &sig.generics, out);
        }
    }

    /// What a bound asks of its type, piece by piece: `Iterator<Item = T>`, the trait's name
    /// a piece of its own.
    pub fn bound_pieces(
        &self,
        bound: &Bound,
        generics: &[String],
        out: &mut dyn FnMut(&str, Option<DefId>),
    ) {
        let tr = self.trait_def(bound.trait_ref.trait_id);
        out(tr.map_or("?", |t| t.name.as_str()), Some(bound.trait_ref.trait_id));
        if bound.trait_ref.args.is_empty() && bound.assoc_eq.is_empty() {
            return;
        }
        out("<", None);
        for (i, arg) in bound.trait_ref.args.iter().enumerate() {
            if i > 0 {
                out(", ", None);
            }
            self.write_ty(arg, generics, Naming::Short, out);
        }
        for (j, (i, ty)) in bound.assoc_eq.iter().enumerate() {
            if j > 0 || !bound.trait_ref.args.is_empty() {
                out(", ", None);
            }
            let name = tr.and_then(|t| t.assoc_types.get(*i as usize)).map_or("?", String::as_str);
            out(&format!("{name} = "), None);
            self.write_ty(ty, generics, Naming::Short, out);
        }
        out(">", None);
    }

    /// A trait with its arguments, piece by piece, its name a piece of its own: `Add<f64>`.
    /// Without associated types, the brackets close here.
    pub fn trait_ref_pieces(
        &self,
        tr: &TraitRef,
        generics: &[String],
        out: &mut dyn FnMut(&str, Option<DefId>),
    ) {
        out(self.trait_def(tr.trait_id).map_or("?", |t| t.name.as_str()), Some(tr.trait_id));
        if tr.args.is_empty() {
            return;
        }
        out("<", None);
        for (i, arg) in tr.args.iter().enumerate() {
            if i > 0 {
                out(", ", None);
            }
            self.write_ty(arg, generics, Naming::Short, out);
        }
        out(">", None);
    }
}

/// How a type's text names structs, enums and traits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Naming {
    /// By name alone, as diagnostics do.
    Short,
    /// By package, except types of the root package and of `core` itself.
    Path,
    /// By package always: the root package is the empty one, written `::Player`.
    Key,
}

impl Naming {
    fn name(self, package: &str, name: &str) -> String {
        match self {
            Naming::Short => name.to_string(),
            Naming::Path if package.is_empty() || package == CORE => name.to_string(),
            Naming::Path | Naming::Key => format!("{}::{}", package.replace('/', "::"), name),
        }
    }

    fn trait_name(self, package: &str, name: &str) -> String {
        if self == Naming::Key { self.name(package, name) } else { name.to_string() }
    }
}
