//! Canonical deterministic OpenAPI 3.1.0 JSON and YAML emitter.

use std::collections::BTreeMap;

use crate::ir::*;
use crate::value::write_json_string;

/// Emit an `OpenApiDoc` as pretty-printed OpenAPI 3.1.0 JSON.
pub fn emit_json(doc: &OpenApiDoc) -> String {
    let val = build_doc_value(doc);
    let mut out = String::new();
    write_pretty_json(&val, 0, &mut out);
    out.push('\n');
    out
}

/// Emit an `OpenApiDoc` as compact OpenAPI 3.1.0 JSON (ideal for embedding in binaries).
pub fn emit_json_compact(doc: &OpenApiDoc) -> String {
    let val = build_doc_value(doc);
    let mut out = String::new();
    write_compact_json(&val, &mut out);
    out
}

/// Emit an `OpenApiDoc` as clean OpenAPI 3.1.0 YAML.
pub fn emit_yaml(doc: &OpenApiDoc) -> String {
    let val = build_doc_value(doc);
    let mut out = String::new();
    write_yaml(&val, 0, &mut out);
    out
}

/// Emit a single standalone JSON Schema 2020-12 document with `$defs`.
pub fn emit_schema_json(root: &SchemaTypeIr, defs: &BTreeMap<String, NamedSchemaIr>) -> String {
    let mut obj = Vec::new();
    obj.push((
        "$schema".to_string(),
        JVal::Str("https://json-schema.org/draft/2020-12/schema".to_string()),
    ));
    let root_val = schema_type_to_jval(root, "#/$defs/");
    if let JVal::Obj(entries) = root_val {
        obj.extend(entries);
    }
    if !defs.is_empty() {
        let mut defs_obj = Vec::new();
        for (name, schema) in defs {
            defs_obj.push((name.clone(), named_schema_to_jval(schema, "#/$defs/")));
        }
        obj.push(("$defs".to_string(), JVal::Obj(defs_obj)));
    }
    let mut out = String::new();
    write_pretty_json(&JVal::Obj(obj), 0, &mut out);
    out.push('\n');
    out
}

#[derive(Debug, Clone)]
enum JVal {
    Bool(bool),
    Int(i128),
    Raw(String),
    Str(String),
    Arr(Vec<JVal>),
    Obj(Vec<(String, JVal)>),
}

fn build_doc_value(doc: &OpenApiDoc) -> JVal {
    let mut root = Vec::new();
    let version = if doc.openapi.is_empty() { "3.1.0" } else { doc.openapi.as_str() };
    root.push(("openapi".to_string(), JVal::Str(version.to_string())));

    // info
    let mut info = Vec::new();
    info.push(("title".to_string(), JVal::Str(doc.info.title.clone())));
    info.push(("version".to_string(), JVal::Str(doc.info.version.clone())));
    if let Some(desc) = &doc.info.description
        && !desc.is_empty()
    {
        info.push(("description".to_string(), JVal::Str(desc.clone())));
    }
    root.push(("info".to_string(), JVal::Obj(info)));

    // servers
    if !doc.servers.is_empty() {
        let servers = doc
            .servers
            .iter()
            .map(|s| {
                let mut o = vec![("url".to_string(), JVal::Str(s.url.clone()))];
                if let Some(d) = &s.description {
                    o.push(("description".to_string(), JVal::Str(d.clone())));
                }
                JVal::Obj(o)
            })
            .collect();
        root.push(("servers".to_string(), JVal::Arr(servers)));
    }

    // paths (grouped by path string, sorted deterministically)
    let mut by_path: BTreeMap<&str, Vec<&OperationIr>> = BTreeMap::new();
    for op in &doc.operations {
        by_path.entry(op.path.as_str()).or_default().push(op);
    }
    let mut paths_obj = Vec::new();
    for (path, ops) in by_path {
        let mut path_item = Vec::new();
        for op in ops {
            path_item.push((op.method.as_lower().to_string(), op_to_jval(op)));
        }
        paths_obj.push((path.to_string(), JVal::Obj(path_item)));
    }
    root.push(("paths".to_string(), JVal::Obj(paths_obj)));

    // components
    let mut components = Vec::new();
    if !doc.schemas.is_empty() {
        let mut schemas = Vec::new();
        for (name, schema) in &doc.schemas {
            schemas.push((name.clone(), named_schema_to_jval(schema, "#/components/schemas/")));
        }
        components.push(("schemas".to_string(), JVal::Obj(schemas)));
    }
    if !doc.security_schemes.is_empty() {
        let mut schemes = Vec::new();
        for (name, scheme) in &doc.security_schemes {
            schemes.push((name.clone(), security_scheme_to_jval(scheme)));
        }
        components.push(("securitySchemes".to_string(), JVal::Obj(schemes)));
    }
    if !components.is_empty() {
        root.push(("components".to_string(), JVal::Obj(components)));
    }

    JVal::Obj(root)
}

fn security_scheme_to_jval(s: &SecuritySchemeIr) -> JVal {
    let mut o = Vec::new();
    match s {
        SecuritySchemeIr::Http { scheme, bearer_format, description } => {
            o.push(("type".to_string(), JVal::Str("http".to_string())));
            o.push(("scheme".to_string(), JVal::Str(scheme.clone())));
            if let Some(bf) = bearer_format {
                o.push(("bearerFormat".to_string(), JVal::Str(bf.clone())));
            }
            if let Some(d) = description {
                o.push(("description".to_string(), JVal::Str(d.clone())));
            }
        }
        SecuritySchemeIr::ApiKey { name, location, description } => {
            o.push(("type".to_string(), JVal::Str("apiKey".to_string())));
            o.push(("name".to_string(), JVal::Str(name.clone())));
            o.push(("in".to_string(), JVal::Str(location.as_str().to_string())));
            if let Some(d) = description {
                o.push(("description".to_string(), JVal::Str(d.clone())));
            }
        }
    }
    JVal::Obj(o)
}

fn op_to_jval(op: &OperationIr) -> JVal {
    let mut o = Vec::new();
    o.push(("operationId".to_string(), JVal::Str(op.id.clone())));
    if let Some(doc) = &op.doc
        && !doc.trim().is_empty()
    {
        o.push(("summary".to_string(), JVal::Str(doc.trim().to_string())));
    }
    if op.deprecated.is_some() {
        o.push(("deprecated".to_string(), JVal::Bool(true)));
    }
    if !op.auth.is_empty() {
        let sec = op
            .auth
            .iter()
            .map(|name| JVal::Obj(vec![(name.clone(), JVal::Arr(Vec::new()))]))
            .collect();
        o.push(("security".to_string(), JVal::Arr(sec)));
    }
    if !op.params.is_empty() {
        let params = op
            .params
            .iter()
            .map(|p| {
                let mut po = Vec::new();
                po.push(("name".to_string(), JVal::Str(p.wire_name.clone())));
                po.push(("in".to_string(), JVal::Str(p.location.as_str().to_string())));
                if p.required || p.location == ParamIn::Path {
                    po.push(("required".to_string(), JVal::Bool(true)));
                }
                if let Some(d) = &p.doc
                    && !d.trim().is_empty()
                {
                    po.push(("description".to_string(), JVal::Str(d.trim().to_string())));
                }
                if p.deprecated.is_some() {
                    po.push(("deprecated".to_string(), JVal::Bool(true)));
                }
                po.push((
                    "schema".to_string(),
                    schema_type_to_jval(&p.ty, "#/components/schemas/"),
                ));
                JVal::Obj(po)
            })
            .collect();
        o.push(("parameters".to_string(), JVal::Arr(params)));
    }
    if let Some(body) = &op.body {
        let mut bo = Vec::new();
        if let Some(d) = &body.doc
            && !d.trim().is_empty()
        {
            bo.push(("description".to_string(), JVal::Str(d.trim().to_string())));
        }
        bo.push(("required".to_string(), JVal::Bool(body.required)));
        let media = JVal::Obj(vec![(
            "schema".to_string(),
            schema_type_to_jval(&body.ty, "#/components/schemas/"),
        )]);
        bo.push(("content".to_string(), JVal::Obj(vec![(body.content_type.clone(), media)])));
        o.push(("requestBody".to_string(), JVal::Obj(bo)));
    }

    let mut responses = Vec::new();
    for r in &op.responses {
        let mut ro = Vec::new();
        let desc =
            r.description.clone().unwrap_or_else(|| default_status_desc(r.status).to_string());
        ro.push(("description".to_string(), JVal::Str(desc)));
        if !matches!(r.ty.kind, SchemaKindIr::Scalar(ScalarKindIr::Unit)) {
            let ct = r.content_type.clone().unwrap_or_else(|| "application/json".to_string());
            let media = JVal::Obj(vec![(
                "schema".to_string(),
                schema_type_to_jval(&r.ty, "#/components/schemas/"),
            )]);
            ro.push(("content".to_string(), JVal::Obj(vec![(ct, media)])));
        }
        responses.push((r.status.as_key(), JVal::Obj(ro)));
    }
    o.push(("responses".to_string(), JVal::Obj(responses)));
    JVal::Obj(o)
}

fn default_status_desc(status: ResponseStatus) -> &'static str {
    match status {
        ResponseStatus::Code(200) => "OK",
        ResponseStatus::Code(201) => "Created",
        ResponseStatus::Code(202) => "Accepted",
        ResponseStatus::Code(204) => "No Content",
        ResponseStatus::Code(400) => "Bad Request",
        ResponseStatus::Code(401) => "Unauthorized",
        ResponseStatus::Code(403) => "Forbidden",
        ResponseStatus::Code(404) => "Not Found",
        ResponseStatus::Code(409) => "Conflict",
        ResponseStatus::Code(422) => "Unprocessable Entity",
        ResponseStatus::Code(500) => "Internal Server Error",
        _ => "Response",
    }
}

fn named_schema_to_jval(s: &NamedSchemaIr, ref_prefix: &str) -> JVal {
    let mut entries = match &s.kind {
        SchemaKindIr::Newtype { inner } => match schema_type_to_jval(inner, ref_prefix) {
            JVal::Obj(es) => es,
            _ => Vec::new(),
        },
        other => match schema_kind_to_jval(other, false, ref_prefix) {
            JVal::Obj(es) => es,
            _ => Vec::new(),
        },
    };
    if let Some(doc) = &s.doc
        && !doc.trim().is_empty()
    {
        entries.push(("description".to_string(), JVal::Str(doc.trim().to_string())));
    }
    if s.deprecated.is_some() {
        entries.push(("deprecated".to_string(), JVal::Bool(true)));
    }
    append_constraints(&mut entries, &s.constraints);
    JVal::Obj(entries)
}

fn schema_type_to_jval(ty: &SchemaTypeIr, ref_prefix: &str) -> JVal {
    let base = schema_kind_to_jval(&ty.kind, ty.nullable, ref_prefix);
    if ty.constraints.is_empty() {
        return base;
    }
    match base {
        JVal::Obj(mut entries) => {
            append_constraints(&mut entries, &ty.constraints);
            JVal::Obj(entries)
        }
        other => other,
    }
}

fn schema_kind_to_jval(kind: &SchemaKindIr, nullable: bool, ref_prefix: &str) -> JVal {
    match kind {
        SchemaKindIr::Ref { name, .. } => {
            let r = JVal::Obj(vec![("$ref".to_string(), JVal::Str(format!("{ref_prefix}{name}")))]);
            if nullable {
                JVal::Obj(vec![(
                    "anyOf".to_string(),
                    JVal::Arr(vec![
                        r,
                        JVal::Obj(vec![("type".to_string(), JVal::Str("null".to_string()))]),
                    ]),
                )])
            } else {
                r
            }
        }
        SchemaKindIr::Newtype { inner } => schema_type_to_jval(inner, ref_prefix),
        SchemaKindIr::Scalar(sc) => scalar_to_jval(*sc, nullable),
        SchemaKindIr::Array { items, fixed_len } => {
            let mut o = Vec::new();
            o.push(("type".to_string(), type_field("array", nullable)));
            o.push(("items".to_string(), schema_type_to_jval(items, ref_prefix)));
            if let Some(n) = fixed_len {
                o.push(("minItems".to_string(), JVal::Int(*n as i128)));
                o.push(("maxItems".to_string(), JVal::Int(*n as i128)));
            }
            JVal::Obj(o)
        }
        SchemaKindIr::Map { values } => {
            let o = vec![
                ("type".to_string(), type_field("object", nullable)),
                ("additionalProperties".to_string(), schema_type_to_jval(values, ref_prefix)),
            ];
            JVal::Obj(o)
        }
        SchemaKindIr::Tuple { items } => {
            let mut o = Vec::new();
            o.push(("type".to_string(), type_field("array", nullable)));
            let prefix = items.iter().map(|i| schema_type_to_jval(i, ref_prefix)).collect();
            o.push(("prefixItems".to_string(), JVal::Arr(prefix)));
            o.push(("minItems".to_string(), JVal::Int(items.len() as i128)));
            o.push(("maxItems".to_string(), JVal::Int(items.len() as i128)));
            JVal::Obj(o)
        }
        SchemaKindIr::Object { fields, additional_properties, .. } => {
            fields_object_jval(fields, additional_properties, nullable, ref_prefix)
        }
        SchemaKindIr::Enum { tagging, variants, .. } => {
            enum_to_jval(tagging, variants, nullable, ref_prefix)
        }
    }
}

fn fields_object_jval(
    fields: &[FieldIr],
    additional_properties: &AdditionalPropsIr,
    nullable: bool,
    ref_prefix: &str,
) -> JVal {
    let mut o = Vec::new();
    o.push(("type".to_string(), type_field("object", nullable)));
    let mut props = Vec::new();
    let mut req = Vec::new();
    for f in fields {
        if f.skip {
            continue;
        }
        let mut f_ty = f.ty.clone();
        if matches!(
            f.presence,
            PresenceIr::RequiredNullable | PresenceIr::Optional | PresenceIr::Patch
        ) {
            f_ty.nullable = true;
        }
        let mut fval = match schema_type_to_jval(&f_ty, ref_prefix) {
            JVal::Obj(es) => es,
            _ => Vec::new(),
        };
        if let Some(doc) = &f.doc
            && !doc.trim().is_empty()
        {
            fval.push(("description".to_string(), JVal::Str(doc.trim().to_string())));
        }
        if f.deprecated.is_some() {
            fval.push(("deprecated".to_string(), JVal::Bool(true)));
        }
        if f.read_only {
            fval.push(("readOnly".to_string(), JVal::Bool(true)));
        }
        if f.write_only {
            fval.push(("writeOnly".to_string(), JVal::Bool(true)));
        }
        if let Some(def) = &f.default_json {
            fval.push(("default".to_string(), JVal::Raw(def.clone())));
        }
        props.push((f.wire_name.clone(), JVal::Obj(fval)));
        if matches!(f.presence, PresenceIr::Required | PresenceIr::RequiredNullable)
            && f.default_json.is_none()
        {
            req.push(JVal::Str(f.wire_name.clone()));
        }
    }
    o.push(("properties".to_string(), JVal::Obj(props)));
    if !req.is_empty() {
        o.push(("required".to_string(), JVal::Arr(req)));
    }
    match additional_properties {
        AdditionalPropsIr::AllowAny => {}
        AdditionalPropsIr::Deny => o.push(("additionalProperties".to_string(), JVal::Bool(false))),
        AdditionalPropsIr::Typed(v) => {
            o.push(("additionalProperties".to_string(), schema_type_to_jval(v, ref_prefix)));
        }
    }
    JVal::Obj(o)
}

fn enum_to_jval(
    tagging: &EnumTaggingIr,
    variants: &[VariantIr],
    nullable: bool,
    ref_prefix: &str,
) -> JVal {
    let all_unit = variants.iter().all(|v| matches!(v.payload, VariantPayloadIr::Unit));
    if all_unit && matches!(tagging, EnumTaggingIr::External) {
        let mut o = Vec::new();
        o.push(("type".to_string(), type_field("string", nullable)));
        let names = variants.iter().map(|v| JVal::Str(v.wire_name.clone())).collect();
        o.push(("enum".to_string(), JVal::Arr(names)));
        return JVal::Obj(o);
    }

    let mut choices = Vec::new();
    for v in variants {
        let choice = match tagging {
            EnumTaggingIr::External => match &v.payload {
                VariantPayloadIr::Unit => {
                    JVal::Obj(vec![("const".to_string(), JVal::Str(v.wire_name.clone()))])
                }
                VariantPayloadIr::Tuple(items) => {
                    let inner = if items.len() == 1 {
                        schema_type_to_jval(&items[0], ref_prefix)
                    } else {
                        schema_kind_to_jval(
                            &SchemaKindIr::Tuple { items: items.clone() },
                            false,
                            ref_prefix,
                        )
                    };
                    JVal::Obj(vec![
                        ("type".to_string(), JVal::Str("object".to_string())),
                        ("properties".to_string(), JVal::Obj(vec![(v.wire_name.clone(), inner)])),
                        ("required".to_string(), JVal::Arr(vec![JVal::Str(v.wire_name.clone())])),
                        ("additionalProperties".to_string(), JVal::Bool(false)),
                    ])
                }
                VariantPayloadIr::Record(fields) => {
                    let inner =
                        fields_object_jval(fields, &AdditionalPropsIr::Deny, false, ref_prefix);
                    JVal::Obj(vec![
                        ("type".to_string(), JVal::Str("object".to_string())),
                        ("properties".to_string(), JVal::Obj(vec![(v.wire_name.clone(), inner)])),
                        ("required".to_string(), JVal::Arr(vec![JVal::Str(v.wire_name.clone())])),
                        ("additionalProperties".to_string(), JVal::Bool(false)),
                    ])
                }
            },
            EnumTaggingIr::Internal { tag } => {
                let mut props = vec![(
                    tag.clone(),
                    JVal::Obj(vec![("const".to_string(), JVal::Str(v.wire_name.clone()))]),
                )];
                let mut req = vec![JVal::Str(tag.clone())];
                if let VariantPayloadIr::Record(fields) = &v.payload
                    && let JVal::Obj(entries) =
                        fields_object_jval(fields, &AdditionalPropsIr::AllowAny, false, ref_prefix)
                {
                    for (k, val) in entries {
                        if k == "properties"
                            && let JVal::Obj(ps) = val
                        {
                            props.extend(ps);
                        } else if k == "required"
                            && let JVal::Arr(rs) = val
                        {
                            req.extend(rs);
                        }
                    }
                }
                JVal::Obj(vec![
                    ("type".to_string(), JVal::Str("object".to_string())),
                    ("properties".to_string(), JVal::Obj(props)),
                    ("required".to_string(), JVal::Arr(req)),
                    ("additionalProperties".to_string(), JVal::Bool(false)),
                ])
            }
            EnumTaggingIr::Adjacent { tag, content } => {
                let mut props = vec![(
                    tag.clone(),
                    JVal::Obj(vec![("const".to_string(), JVal::Str(v.wire_name.clone()))]),
                )];
                let mut req = vec![JVal::Str(tag.clone())];
                match &v.payload {
                    VariantPayloadIr::Unit => {}
                    VariantPayloadIr::Tuple(items) => {
                        let inner = if items.len() == 1 {
                            schema_type_to_jval(&items[0], ref_prefix)
                        } else {
                            schema_kind_to_jval(
                                &SchemaKindIr::Tuple { items: items.clone() },
                                false,
                                ref_prefix,
                            )
                        };
                        props.push((content.clone(), inner));
                        req.push(JVal::Str(content.clone()));
                    }
                    VariantPayloadIr::Record(fields) => {
                        props.push((
                            content.clone(),
                            fields_object_jval(fields, &AdditionalPropsIr::Deny, false, ref_prefix),
                        ));
                        req.push(JVal::Str(content.clone()));
                    }
                }
                JVal::Obj(vec![
                    ("type".to_string(), JVal::Str("object".to_string())),
                    ("properties".to_string(), JVal::Obj(props)),
                    ("required".to_string(), JVal::Arr(req)),
                    ("additionalProperties".to_string(), JVal::Bool(false)),
                ])
            }
            EnumTaggingIr::Untagged => match &v.payload {
                VariantPayloadIr::Unit => {
                    JVal::Obj(vec![("type".to_string(), JVal::Str("null".to_string()))])
                }
                VariantPayloadIr::Tuple(items) => {
                    if items.len() == 1 {
                        schema_type_to_jval(&items[0], ref_prefix)
                    } else {
                        schema_kind_to_jval(
                            &SchemaKindIr::Tuple { items: items.clone() },
                            false,
                            ref_prefix,
                        )
                    }
                }
                VariantPayloadIr::Record(fields) => {
                    fields_object_jval(fields, &AdditionalPropsIr::AllowAny, false, ref_prefix)
                }
            },
        };
        choices.push(choice);
    }

    if nullable {
        choices.push(JVal::Obj(vec![("type".to_string(), JVal::Str("null".to_string()))]));
    }
    let key = if matches!(tagging, EnumTaggingIr::Untagged) { "anyOf" } else { "oneOf" };
    let mut out = vec![(key.to_string(), JVal::Arr(choices))];
    if let EnumTaggingIr::Internal { tag } | EnumTaggingIr::Adjacent { tag, .. } = tagging {
        out.push((
            "discriminator".to_string(),
            JVal::Obj(vec![("propertyName".to_string(), JVal::Str(tag.clone()))]),
        ));
    }
    JVal::Obj(out)
}

fn type_field(primary: &str, nullable: bool) -> JVal {
    if nullable {
        JVal::Arr(vec![JVal::Str(primary.to_string()), JVal::Str("null".to_string())])
    } else {
        JVal::Str(primary.to_string())
    }
}

fn scalar_to_jval(sc: ScalarKindIr, nullable: bool) -> JVal {
    let mut o = Vec::new();
    match sc {
        ScalarKindIr::Bool => o.push(("type".to_string(), type_field("boolean", nullable))),
        ScalarKindIr::I8 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(-128)));
            o.push(("maximum".to_string(), JVal::Int(127)));
        }
        ScalarKindIr::I16 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(-32768)));
            o.push(("maximum".to_string(), JVal::Int(32767)));
        }
        ScalarKindIr::I32 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("format".to_string(), JVal::Str("int32".to_string())));
        }
        ScalarKindIr::I64 | ScalarKindIr::Isize => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("format".to_string(), JVal::Str("int64".to_string())));
        }
        ScalarKindIr::U8 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(0)));
            o.push(("maximum".to_string(), JVal::Int(255)));
        }
        ScalarKindIr::U16 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(0)));
            o.push(("maximum".to_string(), JVal::Int(65535)));
        }
        ScalarKindIr::U32 => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(0)));
            o.push(("maximum".to_string(), JVal::Int(u32::MAX as i128)));
        }
        ScalarKindIr::U64 | ScalarKindIr::Usize => {
            o.push(("type".to_string(), type_field("integer", nullable)));
            o.push(("minimum".to_string(), JVal::Int(0)));
        }
        ScalarKindIr::F32 => {
            o.push(("type".to_string(), type_field("number", nullable)));
            o.push(("format".to_string(), JVal::Str("float".to_string())));
        }
        ScalarKindIr::F64 => {
            o.push(("type".to_string(), type_field("number", nullable)));
            o.push(("format".to_string(), JVal::Str("double".to_string())));
        }
        ScalarKindIr::Char => {
            o.push(("type".to_string(), type_field("string", nullable)));
            o.push(("minLength".to_string(), JVal::Int(1)));
            o.push(("maxLength".to_string(), JVal::Int(1)));
        }
        ScalarKindIr::String => o.push(("type".to_string(), type_field("string", nullable))),
        ScalarKindIr::Unit => o.push(("type".to_string(), JVal::Str("null".to_string()))),
        ScalarKindIr::JsonValue => {}
    }
    JVal::Obj(o)
}

fn set_or_push(entries: &mut Vec<(String, JVal)>, key: &str, val: JVal) {
    if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == key) {
        *existing = val;
    } else {
        entries.push((key.to_string(), val));
    }
}

fn append_constraints(entries: &mut Vec<(String, JVal)>, c: &ConstraintIr) {
    if let Some(min) = c.min {
        let key = if min.exclusive { "exclusiveMinimum" } else { "minimum" };
        set_or_push(entries, key, JVal::Raw(min.value.display_json()));
    }
    if let Some(max) = c.max {
        let key = if max.exclusive { "exclusiveMaximum" } else { "maximum" };
        set_or_push(entries, key, JVal::Raw(max.value.display_json()));
    }
    if let Some(m) = c.multiple_of {
        set_or_push(entries, "multipleOf", JVal::Raw(m.display_json()));
    }
    if let Some(n) = c.min_len {
        set_or_push(entries, "minLength", JVal::Int(n as i128));
    }
    if let Some(n) = c.max_len {
        set_or_push(entries, "maxLength", JVal::Int(n as i128));
    }
    if let Some(pat) = &c.pattern {
        set_or_push(entries, "pattern", JVal::Str(pat.clone()));
    }
    if let Some(fmt) = &c.format {
        set_or_push(entries, "format", JVal::Str(fmt.clone()));
    }
    if let Some(n) = c.min_items {
        set_or_push(entries, "minItems", JVal::Int(n as i128));
    }
    if let Some(n) = c.max_items {
        set_or_push(entries, "maxItems", JVal::Int(n as i128));
    }
    if c.unique_items {
        set_or_push(entries, "uniqueItems", JVal::Bool(true));
    }
    if let Some(n) = c.min_props {
        set_or_push(entries, "minProperties", JVal::Int(n as i128));
    }
    if let Some(n) = c.max_props {
        set_or_push(entries, "maxProperties", JVal::Int(n as i128));
    }
    if c.read_only {
        set_or_push(entries, "readOnly", JVal::Bool(true));
    }
    if c.write_only {
        set_or_push(entries, "writeOnly", JVal::Bool(true));
    }
    if let Some(def) = &c.default_json {
        set_or_push(entries, "default", JVal::Raw(def.clone()));
    }
    if let Some(ex) = &c.example_json {
        set_or_push(entries, "examples", JVal::Arr(vec![JVal::Raw(ex.clone())]));
    }
}

fn write_compact_json(v: &JVal, out: &mut String) {
    match v {
        JVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JVal::Int(i) => out.push_str(&i.to_string()),
        JVal::Raw(r) => out.push_str(r),
        JVal::Str(s) => write_json_string(s, out),
        JVal::Arr(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact_json(it, out);
            }
            out.push(']');
        }
        JVal::Obj(entries) => {
            out.push('{');
            for (i, (k, val)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_string(k, out);
                out.push(':');
                write_compact_json(val, out);
            }
            out.push('}');
        }
    }
}

fn write_pretty_json(v: &JVal, indent: usize, out: &mut String) {
    match v {
        JVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JVal::Int(i) => out.push_str(&i.to_string()),
        JVal::Raw(r) => out.push_str(r),
        JVal::Str(s) => write_json_string(s, out),
        JVal::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (i, it) in items.iter().enumerate() {
                push_indent(out, indent + 2);
                write_pretty_json(it, indent + 2, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        JVal::Obj(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (i, (k, val)) in entries.iter().enumerate() {
                push_indent(out, indent + 2);
                write_json_string(k, out);
                out.push_str(": ");
                write_pretty_json(val, indent + 2, out);
                if i + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
    }
}

fn write_yaml(v: &JVal, indent: usize, out: &mut String) {
    match v {
        JVal::Obj(entries) => {
            if entries.is_empty() {
                out.push_str("{}\n");
                return;
            }
            for (k, val) in entries {
                push_indent(out, indent);
                write_yaml_key(k, out);
                match val {
                    JVal::Obj(es) if !es.is_empty() => {
                        out.push_str(":\n");
                        write_yaml(val, indent + 2, out);
                    }
                    JVal::Arr(items) if !items.is_empty() => {
                        out.push_str(":\n");
                        write_yaml(val, indent + 2, out);
                    }
                    _ => {
                        out.push_str(": ");
                        write_yaml_scalar(val, out);
                        out.push('\n');
                    }
                }
            }
        }
        JVal::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]\n");
                return;
            }
            for it in items {
                push_indent(out, indent);
                match it {
                    JVal::Obj(es) if !es.is_empty() => {
                        out.push_str("-\n");
                        write_yaml(it, indent + 2, out);
                    }
                    JVal::Arr(sub) if !sub.is_empty() => {
                        out.push_str("-\n");
                        write_yaml(it, indent + 2, out);
                    }
                    _ => {
                        out.push_str("- ");
                        write_yaml_scalar(it, out);
                        out.push('\n');
                    }
                }
            }
        }
        other => {
            push_indent(out, indent);
            write_yaml_scalar(other, out);
            out.push('\n');
        }
    }
}

fn write_yaml_key(k: &str, out: &mut String) {
    if k.is_empty()
        || k.chars().any(|c| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.'))
        || matches!(k, "true" | "false" | "null" | "yes" | "no")
        || k.chars().all(|c| c.is_ascii_digit())
    {
        write_json_string(k, out);
    } else {
        out.push_str(k);
    }
}

fn write_yaml_scalar(v: &JVal, out: &mut String) {
    match v {
        JVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JVal::Int(i) => out.push_str(&i.to_string()),
        JVal::Raw(r) => out.push_str(r),
        JVal::Str(s) => write_json_string(s, out),
        JVal::Arr(_) => out.push_str("[]"),
        JVal::Obj(_) => out.push_str("{}"),
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}
