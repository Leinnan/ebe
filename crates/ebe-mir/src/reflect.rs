//! The descriptions of types that `type_info` returns: one read-only `core::reflect::TypeInfo`
//! per concrete type, built here as a constant and written out by the code generator.
//!
//! The description is assembled by field name against the declarations in `core/reflect`, so
//! the two cannot drift apart silently: a field this module does not fill, or one it fills
//! that is not declared, is an error.

use ebe_sema::item_tree::{MetaAttr, VariantKind};
use ebe_sema::scope::{AdtDef, AdtKind, Env, FieldDef};
use ebe_sema::traits::implements;
use ebe_sema::ty::{DefId, TraitRef, Ty};

use crate::mir::{ConstValue, Static};
use crate::mono::{Instance, fnv, needs_drop};

/// The declarations of `core::reflect` that descriptions are made of, and the functions
/// they point at.
#[derive(Debug, Clone)]
pub struct ReflectLang {
    type_info: DefId,
    field: DefId,
    variant: DefId,
    attr: DefId,
    arg: DefId,
    ops: DefId,
    kind: DefId,
    variant_kind: DefId,
    vec: Option<DefId>,
    string: Option<DefId>,
    map: Option<DefId>,
    option: Option<DefId>,
    default: Option<DefId>,
    op_drop: DefId,
    op_clone: DefId,
    op_fmt: DefId,
    op_list_new: DefId,
    op_list_len: DefId,
    op_list_data: DefId,
    op_list_push: DefId,
    op_map_new: DefId,
    op_map_len: DefId,
    op_map_entries: DefId,
    op_map_get: DefId,
    op_map_insert: DefId,
    op_default: DefId,
}

impl ReflectLang {
    pub fn find(env: &Env) -> Result<ReflectLang, String> {
        let ty = |name: &str| {
            env.reflect_type(name).ok_or_else(|| format!("the core library is missing `reflect::{name}`"))
        };
        let f = |name: &str| {
            env.reflect_fn(name).ok_or_else(|| format!("the core library is missing `reflect::{name}`"))
        };
        Ok(ReflectLang {
            type_info: ty("TypeInfo")?,
            field: ty("Field")?,
            variant: ty("Variant")?,
            attr: ty("Attr")?,
            arg: ty("Arg")?,
            ops: ty("Ops")?,
            kind: ty("Kind")?,
            variant_kind: ty("VariantKind")?,
            vec: env.core_type("Vec"),
            string: env.core_type("String"),
            map: env.core_type("Map"),
            option: env.core_type("Option"),
            default: env.core_type("Default"),
            op_drop: f("op_drop")?,
            op_clone: f("op_clone")?,
            op_fmt: f("op_fmt")?,
            op_list_new: f("op_list_new")?,
            op_list_len: f("op_list_len")?,
            op_list_data: f("op_list_data")?,
            op_list_push: f("op_list_push")?,
            op_map_new: f("op_map_new")?,
            op_map_len: f("op_map_len")?,
            op_map_entries: f("op_map_entries")?,
            op_map_get: f("op_map_get")?,
            op_map_insert: f("op_map_insert")?,
            op_default: f("op_default")?,
        })
    }
}

/// The tables and functions a constant refers to.
pub fn references(value: &ConstValue, out: &mut Vec<Instance>) {
    match value {
        ConstValue::TypeInfo(ty) => out.push(Instance::TypeInfo(ty.clone())),
        ConstValue::FnAddr(inst) => out.push(inst.clone()),
        ConstValue::Slice(values) | ConstValue::Struct(values) | ConstValue::Variant(_, values) => {
            values.iter().for_each(|v| references(v, out))
        }
        ConstValue::Int(_)
        | ConstValue::Float(_)
        | ConstValue::Bool(_)
        | ConstValue::Str(_)
        | ConstValue::Null
        | ConstValue::Zeroed
        | ConstValue::SizeOf(_)
        | ConstValue::AlignOf(_)
        | ConstValue::OffsetOf(..)
        | ConstValue::Include { .. } => {}
    }
}

struct Cx<'a> {
    env: &'a Env,
    lang: &'a ReflectLang,
}

fn text(s: &str) -> ConstValue {
    ConstValue::Str(s.to_string())
}

fn doc(doc: &Option<String>) -> ConstValue {
    text(doc.as_deref().unwrap_or(""))
}

impl Cx<'_> {
    fn adt(&self, id: DefId) -> Result<&AdtDef, String> {
        self.env.adt(id).ok_or_else(|| "internal error: `core::reflect` lost a type".to_string())
    }

    /// A value of the struct `id`, from its fields by name.
    fn record(&self, id: DefId, mut values: Vec<(&str, ConstValue)>) -> Result<ConstValue, String> {
        let adt = self.adt(id)?;
        let mut fields = Vec::new();
        for f in adt.struct_fields() {
            let Some(at) = values.iter().position(|(name, _)| *name == f.name) else {
                return Err(format!(
                    "internal error: the compiler does not fill `reflect::{}::{}`",
                    adt.name, f.name
                ));
            };
            fields.push(values.swap_remove(at).1);
        }
        if let Some((name, _)) = values.first() {
            return Err(format!("internal error: `reflect::{}` has no field `{name}`", adt.name));
        }
        Ok(ConstValue::Struct(fields))
    }

    /// A variant without fields of the enum `id`.
    fn unit_variant(&self, id: DefId, name: &str) -> Result<ConstValue, String> {
        let adt = self.adt(id)?;
        match adt.variants().iter().position(|v| v.name == name) {
            Some(index) => Ok(ConstValue::Variant(index as u32, Vec::new())),
            None => Err(format!("internal error: `reflect::{}` has no variant `{name}`", adt.name)),
        }
    }

    fn attrs(&self, attrs: &[MetaAttr]) -> Result<ConstValue, String> {
        let mut out = Vec::new();
        for attr in attrs {
            let mut args = Vec::new();
            for (key, value) in &attr.args {
                args.push(self.record(self.lang.arg, vec![("key", text(key)), ("value", text(value))])?);
            }
            out.push(self.record(
                self.lang.attr,
                vec![("name", text(&attr.name)), ("args", ConstValue::Slice(args))],
            )?);
        }
        Ok(ConstValue::Slice(out))
    }

    /// The fields of a struct (`variant == None`) or of one variant of the enum `ty`.
    fn fields(
        &self,
        ty: &Ty,
        targs: &[Ty],
        variant: Option<u32>,
        fields: &[FieldDef],
    ) -> Result<ConstValue, String> {
        let mut out = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            out.push(self.record(
                self.lang.field,
                vec![
                    ("name", text(&f.name)),
                    ("ty", ConstValue::TypeInfo(f.ty.subst(targs))),
                    ("offset", ConstValue::OffsetOf(ty.clone(), variant, i as u32)),
                    ("is_pub", ConstValue::Bool(f.is_pub)),
                    ("doc", doc(&f.doc)),
                    ("attrs", self.attrs(&f.attrs)?),
                ],
            )?);
        }
        Ok(ConstValue::Slice(out))
    }

    fn variants(&self, ty: &Ty, targs: &[Ty], adt: &AdtDef) -> Result<ConstValue, String> {
        let mut out = Vec::new();
        for (i, v) in adt.variants().iter().enumerate() {
            let kind = match v.kind {
                VariantKind::Unit => "Unit",
                VariantKind::Tuple => "Tuple",
                VariantKind::Record => "Record",
            };
            out.push(self.record(
                self.lang.variant,
                vec![
                    ("name", text(&v.name)),
                    ("value", ConstValue::Int(v.value)),
                    ("kind", self.unit_variant(self.lang.variant_kind, kind)?),
                    ("fields", self.fields(ty, targs, Some(i as u32), &v.fields)?),
                    ("doc", doc(&v.doc)),
                    ("attrs", self.attrs(&v.attrs)?),
                ],
            )?);
        }
        Ok(ConstValue::Slice(out))
    }
}

/// What the kinds of type differ in.
struct Shape {
    kind: &'static str,
    fields: ConstValue,
    variants: ConstValue,
    args: Vec<Ty>,
    len: u64,
    doc: ConstValue,
    attrs: ConstValue,
}

/// The description of the concrete type `ty`.
pub fn type_info(ty: &Ty, env: &Env, lang: &ReflectLang) -> Result<Static, String> {
    let cx = Cx { env, lang };
    let none = || ConstValue::Slice(Vec::new());
    let plain = |kind: &'static str, args: Vec<Ty>| Shape {
        kind,
        fields: none(),
        variants: none(),
        args,
        len: 0,
        doc: text(""),
        attrs: ConstValue::Slice(Vec::new()),
    };
    let shape = match ty {
        Ty::Bool => plain("Bool", Vec::new()),
        Ty::Int(i) if i.signed() => plain("Int", Vec::new()),
        Ty::Int(_) => plain("Uint", Vec::new()),
        Ty::Float(_) => plain("Float", Vec::new()),
        Ty::Char => plain("Char", Vec::new()),
        Ty::Str => plain("Str", Vec::new()),
        Ty::Unit => plain("Unit", Vec::new()),
        Ty::Ptr(_) => plain("Pointer", Vec::new()),
        Ty::FnPtr(..) | Ty::Never => plain("Opaque", Vec::new()),
        // what is behind a pointer to a `dyn` value is not known here
        Ty::Ref(inner, _) if matches!(**inner, Ty::Dyn(_)) => plain("Opaque", Vec::new()),
        Ty::Ref(inner, _) => plain("Ref", vec![(**inner).clone()]),
        Ty::Slice(elem, _) => plain("Slice", vec![(**elem).clone()]),
        Ty::Array(elem, n) => Shape { len: *n, ..plain("Array", vec![(**elem).clone()]) },
        Ty::Adt(id, targs) => {
            let adt = env.adt(*id).ok_or("internal error: description of an unknown type")?;
            let is = |known: Option<DefId>| known == Some(*id);
            if env.closure_sig(ty).is_some() {
                plain("Opaque", Vec::new())
            } else if is(lang.vec) {
                plain("List", targs.clone())
            } else if is(lang.string) {
                plain("String", Vec::new())
            } else if is(lang.map) {
                plain("Map", targs.clone())
            } else {
                let shape = match &adt.kind {
                    AdtKind::Struct(fields) => Shape {
                        fields: cx.fields(ty, targs, None, fields)?,
                        ..plain(if env.tuple_elems(ty).is_some() { "Tuple" } else { "Struct" }, targs.clone())
                    },
                    AdtKind::Enum(_) => Shape {
                        variants: cx.variants(ty, targs, adt)?,
                        ..plain(if is(lang.option) { "Option" } else { "Enum" }, targs.clone())
                    },
                };
                Shape { doc: doc(&adt.doc), attrs: cx.attrs(&adt.attrs)?, ..shape }
            }
        }
        Ty::Param(_) | Ty::Infer(_) | Ty::Proj(_) | Ty::Dyn(_) | Ty::Error => {
            return Err("internal error: description of a type that is not known".into());
        }
    };

    let op = |f: DefId, targs: Vec<Ty>| ConstValue::FnAddr(Instance::Fn(f, targs));
    let own = || vec![ty.clone()];
    let mut ops = vec![
        ("drop", ConstValue::Null),
        ("clone", ConstValue::Null),
        ("fmt", ConstValue::Null),
        ("list_new", ConstValue::Null),
        ("list_len", ConstValue::Null),
        ("list_data", ConstValue::Null),
        ("list_push", ConstValue::Null),
        ("map_new", ConstValue::Null),
        ("map_len", ConstValue::Null),
        ("map_entries", ConstValue::Null),
        ("map_get", ConstValue::Null),
        ("map_insert", ConstValue::Null),
        ("default", ConstValue::Null),
    ];
    let mut set = |name: &str, value: ConstValue| {
        if let Some(slot) = ops.iter_mut().find(|(n, _)| *n == name) {
            slot.1 = value;
        }
    };
    if *ty != Ty::Never {
        if needs_drop(ty, env) {
            set("drop", op(lang.op_drop, own()));
        }
        if env.clone_blocker(ty).is_none() {
            set("clone", op(lang.op_clone, own()));
        }
        set("fmt", op(lang.op_fmt, own()));
        if let Some(trait_id) = lang.default
            && implements(env, &[], None, ty, &TraitRef { trait_id, args: Vec::new() })
        {
            set("default", op(lang.op_default, own()));
        }
    }
    match shape.kind {
        "List" => {
            set("list_new", op(lang.op_list_new, shape.args.clone()));
            set("list_len", op(lang.op_list_len, shape.args.clone()));
            set("list_data", op(lang.op_list_data, shape.args.clone()));
            set("list_push", op(lang.op_list_push, shape.args.clone()));
        }
        "Map" => {
            set("map_new", op(lang.op_map_new, shape.args.clone()));
            set("map_len", op(lang.op_map_len, shape.args.clone()));
            set("map_entries", op(lang.op_map_entries, shape.args.clone()));
            set("map_get", op(lang.op_map_get, shape.args.clone()));
            set("map_insert", op(lang.op_map_insert, shape.args.clone()));
        }
        _ => {}
    }

    let path = env.display_path(ty);
    let value = cx.record(
        lang.type_info,
        vec![
            ("name", text(&env.display(ty, &[]))),
            ("id", ConstValue::Int(fnv(&env.type_key(ty)) as i128)),
            ("path", text(&path)),
            ("kind", cx.unit_variant(lang.kind, shape.kind)?),
            ("size", ConstValue::SizeOf(ty.clone())),
            ("align", ConstValue::AlignOf(ty.clone())),
            ("fields", shape.fields),
            ("variants", shape.variants),
            ("args", ConstValue::Slice(shape.args.into_iter().map(ConstValue::TypeInfo).collect())),
            ("len", ConstValue::Int(shape.len as i128)),
            ("doc", shape.doc),
            ("attrs", shape.attrs),
            ("ops", cx.record(lang.ops, ops)?),
        ],
    )?;
    Ok(Static {
        symbol: Instance::TypeInfo(ty.clone()).symbol(env),
        ty: Ty::Adt(lang.type_info, Vec::new()),
        value,
    })
}
