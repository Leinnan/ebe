//! Compiler-emitted read-only `core::schema::SchemaInfo` and `core::schema::ApiInfo` tables.
//!
//! Assembled by field name against `core/schema/schema.ebe`, matching `reflect.rs` so the
//! compiler and core library cannot drift apart.

use ebe_openapi::{ConstraintIr, NumBound};
use ebe_sema::item_tree::SchemaTagging;
use ebe_sema::scope::{AdtDef, AdtKind, ApiDef, Env, FieldDef};
use ebe_sema::ty::{DefId, Ty};

use crate::mir::{ConstValue, Static};
use crate::mono::Instance;

#[derive(Debug, Clone)]
pub struct SchemaLang {
    schema_info: DefId,
    field_schema: DefId,
    variant_schema: DefId,
    constraints: DefId,
    num_constraint: DefId,
    tagging_kind: DefId,
    api_info: DefId,
    api_route_info: DefId,
    api_param_info: DefId,
    api_response_info: DefId,
}

impl SchemaLang {
    pub fn find(env: &Env) -> Result<SchemaLang, String> {
        let ty = |name: &str| {
            env.schema_type(name).ok_or_else(|| format!("the core library is missing `schema::{name}`"))
        };
        Ok(SchemaLang {
            schema_info: ty("SchemaInfo")?,
            field_schema: ty("FieldSchema")?,
            variant_schema: ty("VariantSchema")?,
            constraints: ty("Constraints")?,
            num_constraint: ty("NumConstraint")?,
            tagging_kind: ty("TaggingKind")?,
            api_info: ty("ApiInfo")?,
            api_route_info: ty("ApiRouteInfo")?,
            api_param_info: ty("ApiParamInfo")?,
            api_response_info: ty("ApiResponseInfo")?,
        })
    }
}

struct Cx<'a> {
    env: &'a Env,
    lang: &'a SchemaLang,
}

fn text(s: &str) -> ConstValue {
    ConstValue::Str(s.to_string())
}

impl Cx<'_> {
    fn adt(&self, id: DefId) -> Result<&AdtDef, String> {
        self.env.adt(id).ok_or_else(|| "internal error: `core::schema` lost a type".to_string())
    }

    fn record(&self, id: DefId, mut values: Vec<(&str, ConstValue)>) -> Result<ConstValue, String> {
        let adt = self.adt(id)?;
        let mut fields = Vec::new();
        for f in adt.struct_fields() {
            let Some(at) = values.iter().position(|(name, _)| *name == f.name) else {
                return Err(format!(
                    "internal error: the compiler does not fill `schema::{}::{}`",
                    adt.name, f.name
                ));
            };
            fields.push(values.swap_remove(at).1);
        }
        if let Some((name, _)) = values.first() {
            return Err(format!("internal error: `schema::{}` has no field `{name}`", adt.name));
        }
        Ok(ConstValue::Struct(fields))
    }

    fn unit_variant(&self, id: DefId, name: &str) -> Result<ConstValue, String> {
        let adt = self.adt(id)?;
        match adt.variants().iter().position(|v| v.name == name) {
            Some(index) => Ok(ConstValue::Variant(index as u32, Vec::new())),
            None => Err(format!("internal error: `schema::{}` has no variant `{name}`", adt.name)),
        }
    }

    fn num_bound(&self, b: Option<NumBound>) -> Result<ConstValue, String> {
        match b {
            Some(nb) => self.record(
                self.lang.num_constraint,
                vec![
                    ("has_value", ConstValue::Bool(true)),
                    ("exclusive", ConstValue::Bool(nb.exclusive)),
                    ("value", ConstValue::Float(nb.value.as_f64().to_bits())),
                ],
            ),
            None => self.record(
                self.lang.num_constraint,
                vec![
                    ("has_value", ConstValue::Bool(false)),
                    ("exclusive", ConstValue::Bool(false)),
                    ("value", ConstValue::Float(0.0f64.to_bits())),
                ],
            ),
        }
    }

    fn constraints(&self, c: &ConstraintIr) -> Result<ConstValue, String> {
        let nfa_bytes: Vec<ConstValue> = c
            .pattern_nfa
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|&b| ConstValue::Int(b as i128))
            .collect();
        self.record(
            self.lang.constraints,
            vec![
                ("min", self.num_bound(c.min)?),
                ("max", self.num_bound(c.max)?),
                ("has_multiple_of", ConstValue::Bool(c.multiple_of.is_some())),
                (
                    "multiple_of",
                    ConstValue::Float(c.multiple_of.map_or(0.0, |n| n.as_f64()).to_bits()),
                ),
                ("has_min_len", ConstValue::Bool(c.min_len.is_some())),
                ("min_len", ConstValue::Int(c.min_len.unwrap_or(0) as i128)),
                ("has_max_len", ConstValue::Bool(c.max_len.is_some())),
                ("max_len", ConstValue::Int(c.max_len.unwrap_or(0) as i128)),
                ("pattern", text(c.pattern.as_deref().unwrap_or(""))),
                ("pattern_nfa", ConstValue::Slice(nfa_bytes)),
                ("format", text(c.format.as_deref().unwrap_or(""))),
                ("has_min_items", ConstValue::Bool(c.min_items.is_some())),
                ("min_items", ConstValue::Int(c.min_items.unwrap_or(0) as i128)),
                ("has_max_items", ConstValue::Bool(c.max_items.is_some())),
                ("max_items", ConstValue::Int(c.max_items.unwrap_or(0) as i128)),
                ("unique_items", ConstValue::Bool(c.unique_items)),
                ("has_min_props", ConstValue::Bool(c.min_props.is_some())),
                ("min_props", ConstValue::Int(c.min_props.unwrap_or(0) as i128)),
                ("has_max_props", ConstValue::Bool(c.max_props.is_some())),
                ("max_props", ConstValue::Int(c.max_props.unwrap_or(0) as i128)),
                ("default_json", text(c.default_json.as_deref().unwrap_or(""))),
                ("example_json", text(c.example_json.as_deref().unwrap_or(""))),
            ],
        )
    }

    fn fields(&self, fields: &[FieldDef], targs: &[Ty]) -> Result<ConstValue, String> {
        let mut out = Vec::new();
        for f in fields {
            let wire = if f.wire_name.is_empty() { f.name.as_str() } else { f.wire_name.as_str() };
            out.push(self.record(
                self.lang.field_schema,
                vec![
                    ("name", text(&f.name)),
                    ("wire_name", text(wire)),
                    ("alias", text(f.alias.as_deref().unwrap_or(""))),
                    ("ty", ConstValue::SchemaInfo(f.ty.subst(targs))),
                    ("constraints", self.constraints(&f.constraints)?),
                    ("read_only", ConstValue::Bool(f.read_only)),
                    ("write_only", ConstValue::Bool(f.write_only)),
                    ("flatten", ConstValue::Bool(f.flatten)),
                    ("skip", ConstValue::Bool(f.skip)),
                    ("deprecated", ConstValue::Bool(f.deprecated.is_some())),
                    ("deprecated_note", text(f.deprecated.as_deref().unwrap_or(""))),
                ],
            )?);
        }
        Ok(ConstValue::Slice(out))
    }
}

/// Build the read-only `core::schema::SchemaInfo` static for a concrete type `ty`.
pub fn schema_info(ty: &Ty, env: &Env, lang: &SchemaLang) -> Result<Static, String> {
    let cx = Cx { env, lang };
    let default_c = ConstraintIr::default();
    let (is_schema, is_newtype, strict, tagging, tag_name, content_name, constraints, fields, variants) =
        if let Ty::Adt(id, targs) = ty
            && let Some(adt) = env.adt(*id)
            && env.core_type("String") != Some(*id)
            && env.core_type("Option") != Some(*id)
            && env.core_type("Vec") != Some(*id)
            && env.core_type("Map") != Some(*id)
            && env.core_type("Set") != Some(*id)
            && env.core_type("SortedSet") != Some(*id)
            && env.core_type("SortedMap") != Some(*id)
            && env.core_type("Deque") != Some(*id)
            && env.core_type("Heap") != Some(*id)
            && env.core_type("Box") != Some(*id)
        {
            let meta = adt.schema.clone().unwrap_or_default();
            let (tag_kind, tag_str, content_str) = match &meta.tagging {
                SchemaTagging::External => ("External", "", ""),
                SchemaTagging::Internal { tag } => ("Internal", tag.as_str(), ""),
                SchemaTagging::Adjacent { tag, content } => ("Adjacent", tag.as_str(), content.as_str()),
                SchemaTagging::Untagged => ("Untagged", "", ""),
            };
            let (fs, vs) = match &adt.kind {
                AdtKind::Struct(fields) => (cx.fields(fields, targs)?, ConstValue::Slice(Vec::new())),
                AdtKind::Enum(variants) => {
                    let mut vout = Vec::new();
                    for v in variants {
                        let wire = if v.wire_name.is_empty() { v.name.as_str() } else { v.wire_name.as_str() };
                        vout.push(cx.record(
                            lang.variant_schema,
                            vec![
                                ("name", text(&v.name)),
                                ("wire_name", text(wire)),
                                ("fields", cx.fields(&v.fields, targs)?),
                                ("deprecated", ConstValue::Bool(v.deprecated.is_some())),
                                ("deprecated_note", text(v.deprecated.as_deref().unwrap_or(""))),
                            ],
                        )?);
                    }
                    (ConstValue::Slice(Vec::new()), ConstValue::Slice(vout))
                }
            };
            (
                meta.is_schema,
                meta.is_newtype,
                meta.strict,
                cx.unit_variant(lang.tagging_kind, tag_kind)?,
                tag_str.to_string(),
                content_str.to_string(),
                cx.constraints(&meta.constraints)?,
                fs,
                vs,
            )
        } else {
            (
                false,
                false,
                false,
                cx.unit_variant(lang.tagging_kind, "External")?,
                String::new(),
                String::new(),
                cx.constraints(&default_c)?,
                ConstValue::Slice(Vec::new()),
                ConstValue::Slice(Vec::new()),
            )
        };

    let value = cx.record(
        lang.schema_info,
        vec![
            ("type_info", ConstValue::TypeInfo(ty.clone())),
            ("is_schema", ConstValue::Bool(is_schema)),
            ("is_newtype", ConstValue::Bool(is_newtype)),
            ("strict", ConstValue::Bool(strict)),
            ("tagging", tagging),
            ("tag_name", text(&tag_name)),
            ("content_name", text(&content_name)),
            ("constraints", constraints),
            ("fields", fields),
            ("variants", variants),
        ],
    )?;

    Ok(Static {
        symbol: Instance::SchemaInfo(ty.clone()).symbol(env),
        ty: Ty::Adt(lang.schema_info, Vec::new()),
        value,
    })
}

/// Build the read-only `core::schema::ApiInfo` static for an `api` contract `DefId`.
pub fn api_info(id: DefId, env: &Env, lang: &SchemaLang) -> Result<Static, String> {
    let api: &ApiDef = env
        .api(id)
        .ok_or_else(|| "internal error: `api_info` called on a non-`api` definition".to_string())?;
    let cx = Cx { env, lang };

    let doc = ebe_sema::schema_check::export_api_doc(env, id)
        .ok_or_else(|| "internal error: could not export OpenAPI document".to_string())?;
    let openapi_json = ebe_openapi::emit::emit_json_compact(&doc);

    let servers: Vec<ConstValue> = api.servers.iter().map(|s| text(s)).collect();
    let mut routes = Vec::new();
    for r in &api.routes {
        let mut params = Vec::new();
        for p in &r.params {
            params.push(cx.record(
                lang.api_param_info,
                vec![
                    ("name", text(&p.name)),
                    ("wire_name", text(&p.wire_name)),
                    ("location", text(p.location.as_str())),
                    ("required", ConstValue::Bool(p.required)),
                    ("schema", ConstValue::SchemaInfo(p.ty.clone())),
                    ("constraints", cx.constraints(&p.constraints)?),
                ],
            )?);
        }
        let mut responses = Vec::new();
        for resp in &r.responses {
            let status_code = match resp.status {
                ebe_openapi::ResponseStatus::Code(c) => c as i128,
                ebe_openapi::ResponseStatus::Default => 0,
            };
            responses.push(cx.record(
                lang.api_response_info,
                vec![
                    ("status", ConstValue::Int(status_code)),
                    ("schema", ConstValue::SchemaInfo(resp.ty.clone())),
                ],
            )?);
        }
        let auth: Vec<ConstValue> = r.auth.iter().map(|a| text(a)).collect();
        let (has_body, body_required, body_ty) = match &r.body {
            Some(b) => (true, b.required, b.ty.clone()),
            None => (false, false, Ty::Unit),
        };
        routes.push(cx.record(
            lang.api_route_info,
            vec![
                ("op_id", text(&r.op_id)),
                ("method", text(r.method.as_upper())),
                ("path", text(&r.path)),
                ("params", ConstValue::Slice(params)),
                ("has_body", ConstValue::Bool(has_body)),
                ("body_required", ConstValue::Bool(body_required)),
                ("body_schema", ConstValue::SchemaInfo(body_ty)),
                ("responses", ConstValue::Slice(responses)),
                ("auth", ConstValue::Slice(auth)),
                ("doc", text(r.doc.as_deref().unwrap_or(""))),
                ("deprecated", ConstValue::Bool(r.deprecated.is_some())),
            ],
        )?);
    }

    let value = cx.record(
        lang.api_info,
        vec![
            ("name", text(&api.name)),
            ("title", text(&api.title)),
            ("version", text(&api.version)),
            ("servers", ConstValue::Slice(servers)),
            ("routes", ConstValue::Slice(routes)),
            ("openapi_json", text(&openapi_json)),
        ],
    )?;

    Ok(Static {
        symbol: Instance::ApiInfo(id).symbol(env),
        ty: Ty::Adt(lang.api_info, Vec::new()),
        value,
    })
}
