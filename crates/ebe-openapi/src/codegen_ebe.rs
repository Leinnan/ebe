//! Lower a canonical `OpenApiDoc` into virtual Ebe source (`schema` & `api` items)
//! alongside a byte-span `SourceMap` pointing back into the original `.json`/`.yaml` file.

use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::ir::*;
use crate::value::write_json_string;

/// Maps a named item (or `Type.field` / `Api.op`) in the synthesized Ebe source back to its
/// byte span inside the original `.openapi.json` / `.yaml` specification file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceMap {
    /// `(synthesized_span, original_spec_span)` pairs, sorted by synthesized start offset.
    pub entries: Vec<(Span, Span)>,
}

impl SourceMap {
    /// Find the tightest original spec span corresponding to a synthesized byte offset.
    pub fn lookup(&self, offset: u32) -> Option<Span> {
        self.entries
            .iter()
            .filter(|(syn, _)| offset >= syn.0 && offset <= syn.1)
            .min_by_key(|(syn, _)| syn.1.saturating_sub(syn.0))
            .map(|(_, orig)| *orig)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthesizedEbe {
    pub source: String,
    pub source_map: SourceMap,
}

/// Lower an `OpenApiDoc` into first-class Ebe `schema` and `api` declarations.
pub fn lower_to_ebe(doc: &OpenApiDoc, api_name: &str) -> SynthesizedEbe {
    let mut body = String::new();
    let mut map = SourceMap::default();

    for schema in doc.schemas.values() {
        emit_named_schema(schema, &mut body, &mut map);
        body.push('\n');
    }

    if !doc.operations.is_empty() || !doc.security_schemes.is_empty() {
        emit_api_item(doc, api_name, &mut body, &mut map);
    }

    let mut header =
        format!("// Synthesized in-memory from OpenAPI {} (`{}`)\n", doc.openapi, doc.info.title);
    let uses_nullable = body.contains("Nullable<");
    let uses_patch = body.contains("Patch<");
    match (uses_nullable, uses_patch) {
        (true, true) => header.push_str("use core::schema::{Nullable, Patch};\n\n"),
        (true, false) => header.push_str("use core::schema::Nullable;\n\n"),
        (false, true) => header.push_str("use core::schema::Patch;\n\n"),
        (false, false) => header.push('\n'),
    }
    let shift = header.len() as u32;
    for (syn, _) in &mut map.entries {
        syn.0 += shift;
        syn.1 += shift;
    }
    header.push_str(&body);
    SynthesizedEbe { source: header, source_map: map }
}

fn emit_doc_comments(doc: &Option<String>, indent: &str, out: &mut String) {
    if let Some(text) = doc {
        for line in text.lines() {
            let _ = writeln!(out, "{indent}/// {}", line.trim_end());
        }
    }
}

fn emit_named_schema(s: &NamedSchemaIr, out: &mut String, map: &mut SourceMap) {
    emit_doc_comments(&s.doc, "", out);
    if s.deprecated.is_some() {
        let _ = writeln!(out, "#[deprecated]");
    }
    let start = out.len() as u32;
    match &s.kind {
        SchemaKindIr::Newtype { inner } => {
            let mut merged = inner.constraints.clone();
            merge_constraints(&mut merged, &s.constraints);
            let _ =
                write!(out, "pub schema {} = {}", s.name, fmt_schema_type_no_constraints(inner));
            if !merged.is_empty() {
                let _ = write!(out, " where {{ {} }}", fmt_constraints(&merged));
            }
            let _ = writeln!(out, ";");
        }
        SchemaKindIr::Object { fields, additional_properties, .. } => {
            if matches!(additional_properties, AdditionalPropsIr::Deny) {
                let _ = writeln!(out, "#[strict]");
            }
            let _ = writeln!(out, "pub schema struct {} {{", s.name);
            for f in fields {
                emit_field(f, "    ", out, map);
            }
            let _ = writeln!(out, "}}");
        }
        SchemaKindIr::Enum { tagging, variants, .. } => {
            let _ = write!(out, "pub schema enum {}", s.name);
            match tagging {
                EnumTaggingIr::External => {}
                EnumTaggingIr::Internal { tag } => {
                    let _ = write!(out, " by {}", quote(tag));
                }
                EnumTaggingIr::Adjacent { tag, content } => {
                    let _ = write!(out, " by {} content {}", quote(tag), quote(content));
                }
                EnumTaggingIr::Untagged => {
                    let _ = write!(out, " untagged");
                }
            }
            let _ = writeln!(out, " {{");
            for v in variants {
                emit_doc_comments(&v.doc, "    ", out);
                if v.deprecated.is_some() {
                    let _ = writeln!(out, "    #[deprecated]");
                }
                if v.wire_name != v.name {
                    let _ = writeln!(out, "    #[rename({})]", quote(&v.wire_name));
                }
                let vstart = out.len() as u32;
                match &v.payload {
                    VariantPayloadIr::Unit => {
                        let _ = writeln!(out, "    {},", v.name);
                    }
                    VariantPayloadIr::Tuple(items) => {
                        let ts: Vec<String> =
                            items.iter().map(fmt_schema_type_no_constraints).collect();
                        let _ = writeln!(out, "    {}({}),", v.name, ts.join(", "));
                    }
                    VariantPayloadIr::Record(fields) => {
                        let _ = writeln!(out, "    {} {{", v.name);
                        for f in fields {
                            emit_field(f, "        ", out, map);
                        }
                        let _ = writeln!(out, "    }},");
                    }
                }
                let vend = out.len() as u32;
                map.entries.push(((vstart, vend), v.span));
            }
            let _ = writeln!(out, "}}");
        }
        other => {
            let tmp = SchemaTypeIr {
                kind: other.clone(),
                nullable: false,
                constraints: s.constraints.clone(),
            };
            let _ = write!(out, "pub schema {} = {}", s.name, fmt_schema_type_no_constraints(&tmp));
            if !s.constraints.is_empty() {
                let _ = write!(out, " where {{ {} }}", fmt_constraints(&s.constraints));
            }
            let _ = writeln!(out, ";");
        }
    }
    let end = out.len() as u32;
    map.entries.push(((start, end), s.span));
}

fn emit_field(f: &FieldIr, indent: &str, out: &mut String, map: &mut SourceMap) {
    emit_doc_comments(&f.doc, indent, out);
    if f.deprecated.is_some() {
        let _ = writeln!(out, "{indent}#[deprecated]");
    }
    if f.wire_name != f.name {
        let _ = writeln!(out, "{indent}#[rename({})]", quote(&f.wire_name));
    }
    if f.read_only {
        let _ = writeln!(out, "{indent}#[read_only]");
    }
    if f.write_only {
        let _ = writeln!(out, "{indent}#[write_only]");
    }
    let fstart = out.len() as u32;
    let base = fmt_schema_type_no_constraints(&f.ty);
    let wrapped = match f.presence {
        PresenceIr::Required => base,
        PresenceIr::Optional => format!("Option<{base}>"),
        PresenceIr::RequiredNullable => format!("Nullable<{base}>"),
        PresenceIr::Patch => format!("Patch<{base}>"),
    };
    let _ = write!(out, "{indent}pub {}: {}", f.name, wrapped);
    if !f.ty.constraints.is_empty() {
        let _ = write!(out, " where {{ {} }}", fmt_constraints(&f.ty.constraints));
    }
    let _ = writeln!(out, ",");
    let fend = out.len() as u32;
    map.entries.push(((fstart, fend), f.span));
}

fn emit_api_item(doc: &OpenApiDoc, api_name: &str, out: &mut String, map: &mut SourceMap) {
    emit_doc_comments(&doc.info.description, "", out);
    let _ = writeln!(out, "pub api {api_name} {{");
    let _ = writeln!(out, "    info {{");
    let _ = writeln!(out, "        title: {},", quote(&doc.info.title));
    let _ = writeln!(out, "        version: {},", quote(&doc.info.version));
    if let Some(server) = doc.servers.first() {
        let _ = writeln!(out, "        server: {},", quote(&server.url));
    }
    let _ = writeln!(out, "    }}");
    for (name, scheme) in &doc.security_schemes {
        match scheme {
            SecuritySchemeIr::Http { scheme: s, bearer_format, .. } => {
                if let Some(bf) = bearer_format {
                    let _ = writeln!(out, "    security {name}: http({s}, format: {});", quote(bf));
                } else {
                    let _ = writeln!(out, "    security {name}: http({s});");
                }
            }
            SecuritySchemeIr::ApiKey { name: wire, location, .. } => {
                let _ = writeln!(
                    out,
                    "    security {name}: api_key({}: {});",
                    location.as_str(),
                    quote(wire)
                );
            }
        }
    }
    for op in &doc.operations {
        emit_doc_comments(&op.doc, "    ", out);
        if op.deprecated.is_some() {
            let _ = writeln!(out, "    #[deprecated]");
        }
        if !op.auth.is_empty() {
            let _ = writeln!(out, "    #[auth({})]", op.auth.join(", "));
        }
        let ostart = out.len() as u32;
        let _ = write!(out, "    {} {} as {}(", op.method.as_upper(), quote(&op.path), op.id);
        let mut first = true;
        for p in &op.params {
            if !first {
                out.push_str(", ");
            }
            first = false;
            let ty_str = {
                let base = fmt_schema_type_no_constraints(&p.ty);
                if p.required || p.location == ParamIn::Path {
                    base
                } else {
                    format!("Option<{base}>")
                }
            };
            if p.wire_name != p.name {
                let _ = write!(
                    out,
                    "{} {} {}: {}",
                    p.location.as_str(),
                    quote(&p.wire_name),
                    p.name,
                    ty_str
                );
            } else {
                let _ = write!(out, "{} {}: {}", p.location.as_str(), p.name, ty_str);
            }
        }
        if let Some(body) = &op.body {
            if !first {
                out.push_str(", ");
            }
            let base = fmt_schema_type_no_constraints(&body.ty);
            let ty_str = if body.required { base } else { format!("Option<{base}>") };
            let _ = write!(out, "body: {ty_str}");
        }
        let _ = writeln!(out, ") -> {{");
        for r in &op.responses {
            let rty = fmt_schema_type_no_constraints(&r.ty);
            let _ = writeln!(out, "        {}: {},", r.status.as_key(), rty);
        }
        let _ = writeln!(out, "    }};");
        let oend = out.len() as u32;
        map.entries.push(((ostart, oend), op.span));
    }
    let _ = writeln!(out, "}}");
}

fn fmt_schema_type_no_constraints(ty: &SchemaTypeIr) -> String {
    let base = match &ty.kind {
        SchemaKindIr::Scalar(s) => s.ebe_type_name().to_string(),
        SchemaKindIr::Ref { name, boxed: true } => format!("Box<{name}>"),
        SchemaKindIr::Ref { name, boxed: false } => name.clone(),
        SchemaKindIr::Newtype { inner } => fmt_schema_type_no_constraints(inner),
        SchemaKindIr::Array { items, fixed_len: Some(n) } => {
            format!("[{}; {n}]", fmt_schema_type_no_constraints(items))
        }
        SchemaKindIr::Array { items, fixed_len: None } => {
            format!("Vec<{}>", fmt_schema_type_no_constraints(items))
        }
        SchemaKindIr::Map { values } => {
            format!("Map<String, {}>", fmt_schema_type_no_constraints(values))
        }
        SchemaKindIr::Tuple { items } => {
            let parts: Vec<String> = items.iter().map(fmt_schema_type_no_constraints).collect();
            format!("({})", parts.join(", "))
        }
        SchemaKindIr::Object { .. } | SchemaKindIr::Enum { .. } => "core::json::Value".to_string(),
    };
    if ty.nullable { format!("Option<{base}>") } else { base }
}

fn fmt_constraints(c: &ConstraintIr) -> String {
    let mut parts = Vec::new();
    if let Some(min) = c.min {
        let k = if min.exclusive { "exclusive_min" } else { "min" };
        parts.push(format!("{k}: {}", min.value.display_json()));
    }
    if let Some(max) = c.max {
        let k = if max.exclusive { "exclusive_max" } else { "max" };
        parts.push(format!("{k}: {}", max.value.display_json()));
    }
    if let Some(m) = c.multiple_of {
        parts.push(format!("multiple_of: {}", m.display_json()));
    }
    if let Some(n) = c.min_len {
        parts.push(format!("min_len: {n}"));
    }
    if let Some(n) = c.max_len {
        parts.push(format!("max_len: {n}"));
    }
    if let Some(pat) = &c.pattern {
        parts.push(format!("pattern: {}", quote(pat)));
    }
    if let Some(fmt) = &c.format {
        parts.push(format!("format: {}", quote(fmt)));
    }
    if let Some(n) = c.min_items {
        parts.push(format!("min_items: {n}"));
    }
    if let Some(n) = c.max_items {
        parts.push(format!("max_items: {n}"));
    }
    if c.unique_items {
        parts.push("unique: true".to_string());
    }
    if let Some(n) = c.min_props {
        parts.push(format!("min_props: {n}"));
    }
    if let Some(n) = c.max_props {
        parts.push(format!("max_props: {n}"));
    }
    parts.join(", ")
}

fn merge_constraints(dst: &mut ConstraintIr, src: &ConstraintIr) {
    if src.min.is_some() {
        dst.min = src.min;
    }
    if src.max.is_some() {
        dst.max = src.max;
    }
    if src.multiple_of.is_some() {
        dst.multiple_of = src.multiple_of;
    }
    if src.min_len.is_some() {
        dst.min_len = src.min_len;
    }
    if src.max_len.is_some() {
        dst.max_len = src.max_len;
    }
    if src.pattern.is_some() {
        dst.pattern = src.pattern.clone();
        dst.pattern_nfa = src.pattern_nfa.clone();
    }
    if src.format.is_some() {
        dst.format = src.format.clone();
    }
    if src.min_items.is_some() {
        dst.min_items = src.min_items;
    }
    if src.max_items.is_some() {
        dst.max_items = src.max_items;
    }
    if src.unique_items {
        dst.unique_items = true;
    }
    if src.min_props.is_some() {
        dst.min_props = src.min_props;
    }
    if src.max_props.is_some() {
        dst.max_props = src.max_props;
    }
}

fn quote(s: &str) -> String {
    let mut out = String::new();
    write_json_string(s, &mut out);
    out
}
