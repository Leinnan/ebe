//! OpenAPI 3.1 (and 3.0.x compatibility) parser -> canonical `OpenApiDoc`.
//!
//! Resolves local `#/components/...` `$ref`s, tracks recursive cycles (`boxed: true`),
//! lifts inline object/enum schemas into deterministic named components, compiles regex
//! patterns into Thompson NFA bytecode, and preserves byte spans for LSP navigation.

use std::collections::{BTreeMap, BTreeSet};

use crate::ir::*;
use crate::nfa;
use crate::value::{Node, ValueKind, parse_document};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOutput {
    pub doc: OpenApiDoc,
    pub warnings: Vec<ParseError>,
    /// External `$ref` file paths discovered while parsing (for incremental file watching).
    pub external_refs: Vec<String>,
}

/// Parse an OpenAPI 3.1 (or 3.0.x) JSON or YAML document into canonical `OpenApiDoc`.
pub fn parse_openapi(src: &str) -> Result<ParseOutput, ParseError> {
    let root = parse_document(src).map_err(|e| ParseError { message: e.message, span: e.span })?;
    if root.as_object().is_none() {
        return Err(ParseError {
            message: "OpenAPI document root must be an object/mapping".to_string(),
            span: root.span,
        });
    }
    let mut cx = Cx {
        root: &root,
        schemas: BTreeMap::new(),
        visiting: Vec::new(),
        warnings: Vec::new(),
        external_refs: Vec::new(),
    };
    let doc = cx.parse_root()?;
    Ok(ParseOutput { doc, warnings: cx.warnings, external_refs: cx.external_refs })
}

struct Cx<'a> {
    root: &'a Node,
    schemas: BTreeMap<String, NamedSchemaIr>,
    /// Active `$ref` component names on the DFS stack for cycle detection.
    visiting: Vec<String>,
    warnings: Vec<ParseError>,
    external_refs: Vec<String>,
}

impl<'a> Cx<'a> {
    fn parse_root(&mut self) -> Result<OpenApiDoc, ParseError> {
        let openapi = match self.root.get("openapi").and_then(Node::as_str) {
            Some(v) => {
                if !v.starts_with("3.") {
                    return Err(ParseError {
                        message: format!("unsupported OpenAPI version `{v}`; expected 3.x"),
                        span: self.root.get("openapi").unwrap().span,
                    });
                }
                v.to_string()
            }
            None => {
                return Err(ParseError {
                    message: "missing required top-level `openapi` version field".to_string(),
                    span: self.root.span,
                });
            }
        };

        let info = self.parse_info();
        let servers = self.parse_servers();
        let security_schemes = self.parse_security_schemes();

        // Parse declared component schemas first so `$ref` targets are resolved deterministically.
        if let Some(comp_schemas) =
            self.root.get("components").and_then(|c| c.get("schemas")).and_then(Node::as_object)
        {
            for (raw_name, key_span, schema_node) in comp_schemas {
                let name = to_pascal_ident(raw_name);
                if !self.schemas.contains_key(&name) {
                    self.parse_component_schema(&name, *key_span, schema_node)?;
                }
            }
        }

        let operations = self.parse_paths()?;

        Ok(OpenApiDoc {
            openapi,
            info,
            servers,
            security_schemes,
            schemas: std::mem::take(&mut self.schemas),
            operations,
        })
    }

    fn parse_info(&self) -> ApiInfoIr {
        let Some(info) = self.root.get("info") else {
            return ApiInfoIr {
                title: "Api".to_string(),
                version: "0.1.0".to_string(),
                description: None,
            };
        };
        ApiInfoIr {
            title: info.get("title").and_then(Node::as_str).unwrap_or("Api").to_string(),
            version: info.get("version").and_then(Node::as_str).unwrap_or("0.1.0").to_string(),
            description: info.get("description").and_then(Node::as_str).map(str::to_string),
        }
    }

    fn parse_servers(&self) -> Vec<ServerIr> {
        let Some(arr) = self.root.get("servers").and_then(Node::as_array) else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|s| {
                let url = s.get("url").and_then(Node::as_str)?.to_string();
                let description = s.get("description").and_then(Node::as_str).map(str::to_string);
                Some(ServerIr { url, description })
            })
            .collect()
    }

    fn parse_security_schemes(&self) -> BTreeMap<String, SecuritySchemeIr> {
        let mut out = BTreeMap::new();
        let Some(schemes) = self
            .root
            .get("components")
            .and_then(|c| c.get("securitySchemes"))
            .and_then(Node::as_object)
        else {
            return out;
        };
        for (name, _, node) in schemes {
            let kind = node.get("type").and_then(Node::as_str).unwrap_or("");
            let desc = node.get("description").and_then(Node::as_str).map(str::to_string);
            match kind {
                "http" => {
                    let scheme =
                        node.get("scheme").and_then(Node::as_str).unwrap_or("bearer").to_string();
                    let bearer_format =
                        node.get("bearerFormat").and_then(Node::as_str).map(str::to_string);
                    out.insert(
                        name.clone(),
                        SecuritySchemeIr::Http { scheme, bearer_format, description: desc },
                    );
                }
                "apiKey" => {
                    let header_name =
                        node.get("name").and_then(Node::as_str).unwrap_or("X-API-Key").to_string();
                    let loc = match node.get("in").and_then(Node::as_str).unwrap_or("header") {
                        "query" => ApiKeyLocation::Query,
                        "cookie" => ApiKeyLocation::Cookie,
                        _ => ApiKeyLocation::Header,
                    };
                    out.insert(
                        name.clone(),
                        SecuritySchemeIr::ApiKey {
                            name: header_name,
                            location: loc,
                            description: desc,
                        },
                    );
                }
                _ => {}
            }
        }
        out
    }

    fn parse_component_schema(
        &mut self,
        name: &str,
        span: Span,
        node: &'a Node,
    ) -> Result<(), ParseError> {
        self.visiting.push(name.to_string());
        let doc = node.get("description").and_then(Node::as_str).map(str::to_string);
        let deprecated =
            node.get("deprecated").and_then(Node::as_bool).and_then(|d| d.then(String::new));
        let constraints = self.parse_constraints(node)?;
        let kind = self.parse_named_kind(name, node)?;
        self.visiting.pop();

        self.schemas.insert(
            name.to_string(),
            NamedSchemaIr { name: name.to_string(), doc, deprecated, span, kind, constraints },
        );
        Ok(())
    }

    fn parse_named_kind(&mut self, hint: &str, node: &'a Node) -> Result<SchemaKindIr, ParseError> {
        if let Some(ref_str) = node.get("$ref").and_then(Node::as_str) {
            let (target, boxed) = self.resolve_schema_ref(ref_str, node.span)?;
            return Ok(SchemaKindIr::Newtype {
                inner: Box::new(SchemaTypeIr::plain(SchemaKindIr::Ref { name: target, boxed })),
            });
        }
        if let Some(all_of) = node.get("allOf").and_then(Node::as_array) {
            return self.parse_all_of_object(hint, all_of);
        }
        if let Some(one_of) = node.get("oneOf").and_then(Node::as_array) {
            return self.parse_union(hint, one_of, node.get("discriminator"));
        }
        if let Some(any_of) = node.get("anyOf").and_then(Node::as_array) {
            return self.parse_union(hint, any_of, node.get("discriminator"));
        }
        if let Some(enum_vals) = node.get("enum").and_then(Node::as_array) {
            return self.parse_string_enum(enum_vals);
        }
        let (base_type, _) = extract_type_and_nullable(node);
        match base_type.as_deref() {
            Some("object") => self.parse_object_kind(hint, node),
            None if node.get("properties").is_some() => self.parse_object_kind(hint, node),
            Some("array") => {
                let items = match node.get("items") {
                    Some(it) => self.parse_inline_type(&format!("{hint}Item"), it)?,
                    None => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue)),
                };
                Ok(SchemaKindIr::Newtype {
                    inner: Box::new(SchemaTypeIr::plain(SchemaKindIr::Array {
                        items: Box::new(items),
                        fixed_len: None,
                    })),
                })
            }
            Some(prim) => {
                let scalar = map_primitive_type(prim, node.get("format").and_then(Node::as_str));
                Ok(SchemaKindIr::Newtype {
                    inner: Box::new(SchemaTypeIr::plain(SchemaKindIr::Scalar(scalar))),
                })
            }
            None => Ok(SchemaKindIr::Newtype {
                inner: Box::new(SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue))),
            }),
        }
    }

    fn parse_inline_type(
        &mut self,
        hint: &str,
        node: &'a Node,
    ) -> Result<SchemaTypeIr, ParseError> {
        if let Some(ref_str) = node.get("$ref").and_then(Node::as_str) {
            let (target, boxed) = self.resolve_schema_ref(ref_str, node.span)?;
            let nullable = node.get("nullable").and_then(Node::as_bool).unwrap_or(false);
            return Ok(SchemaTypeIr {
                kind: SchemaKindIr::Ref { name: target, boxed },
                nullable,
                constraints: ConstraintIr::default(),
            });
        }
        let constraints = self.parse_constraints(node)?;

        // OpenAPI 3.1 nullable union: `anyOf: [{ $ref: "..." }, { type: "null" }]` or `oneOf`
        if let Some(variants) =
            node.get("anyOf").or_else(|| node.get("oneOf")).and_then(Node::as_array)
        {
            let non_null: Vec<&Node> = variants
                .iter()
                .filter(|v| v.get("type").and_then(Node::as_str) != Some("null"))
                .collect();
            let has_null = non_null.len() < variants.len();
            if has_null && non_null.len() == 1 {
                let mut inner = self.parse_inline_type(hint, non_null[0])?;
                inner.nullable = true;
                return Ok(inner);
            }
            // Lift multi-variant inline union into a named component enum.
            let name = self.unique_schema_name(hint);
            self.parse_component_schema(&name, node.span, node)?;
            return Ok(SchemaTypeIr {
                kind: SchemaKindIr::Ref { name, boxed: false },
                nullable: has_null,
                constraints: ConstraintIr::default(),
            });
        }

        if node.get("allOf").is_some() || node.get("enum").is_some() {
            let name = self.unique_schema_name(hint);
            self.parse_component_schema(&name, node.span, node)?;
            return Ok(SchemaTypeIr::plain(SchemaKindIr::Ref { name, boxed: false }));
        }

        let (base_type, nullable) = extract_type_and_nullable(node);
        match base_type.as_deref() {
            Some("object") => {
                if node.get("properties").is_some() {
                    let name = self.unique_schema_name(hint);
                    self.parse_component_schema(&name, node.span, node)?;
                    Ok(SchemaTypeIr {
                        kind: SchemaKindIr::Ref { name, boxed: false },
                        nullable,
                        constraints: ConstraintIr::default(),
                    })
                } else if let Some(add) = node.get("additionalProperties") {
                    match &add.kind {
                        ValueKind::Object(_) => {
                            let val_ty = self.parse_inline_type(&format!("{hint}Value"), add)?;
                            Ok(SchemaTypeIr {
                                kind: SchemaKindIr::Map { values: Box::new(val_ty) },
                                nullable,
                                constraints,
                            })
                        }
                        _ => Ok(SchemaTypeIr {
                            kind: SchemaKindIr::Map {
                                values: Box::new(SchemaTypeIr::plain(SchemaKindIr::Scalar(
                                    ScalarKindIr::JsonValue,
                                ))),
                            },
                            nullable,
                            constraints,
                        }),
                    }
                } else {
                    Ok(SchemaTypeIr {
                        kind: SchemaKindIr::Scalar(ScalarKindIr::JsonValue),
                        nullable,
                        constraints,
                    })
                }
            }
            None if node.get("properties").is_some() => {
                let name = self.unique_schema_name(hint);
                self.parse_component_schema(&name, node.span, node)?;
                Ok(SchemaTypeIr {
                    kind: SchemaKindIr::Ref { name, boxed: false },
                    nullable,
                    constraints: ConstraintIr::default(),
                })
            }
            Some("array") => {
                let items = match node.get("items") {
                    Some(it) => self.parse_inline_type(&format!("{hint}Item"), it)?,
                    None => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue)),
                };
                Ok(SchemaTypeIr {
                    kind: SchemaKindIr::Array { items: Box::new(items), fixed_len: None },
                    nullable,
                    constraints,
                })
            }
            Some("null") => Ok(SchemaTypeIr {
                kind: SchemaKindIr::Scalar(ScalarKindIr::Unit),
                nullable: true,
                constraints,
            }),
            Some(prim) => {
                let scalar = map_primitive_type(prim, node.get("format").and_then(Node::as_str));
                Ok(SchemaTypeIr { kind: SchemaKindIr::Scalar(scalar), nullable, constraints })
            }
            None => Ok(SchemaTypeIr {
                kind: SchemaKindIr::Scalar(ScalarKindIr::JsonValue),
                nullable,
                constraints,
            }),
        }
    }

    fn parse_object_kind(
        &mut self,
        hint: &str,
        node: &'a Node,
    ) -> Result<SchemaKindIr, ParseError> {
        let required: BTreeSet<String> = node
            .get("required")
            .and_then(Node::as_array)
            .map(|arr| arr.iter().filter_map(Node::as_str).map(str::to_string).collect())
            .unwrap_or_default();

        let mut fields = Vec::new();
        if let Some(props) = node.get("properties").and_then(Node::as_object) {
            for (wire_name, kspan, prop_node) in props {
                let field_hint = format!("{hint}{}", to_pascal_ident(wire_name));
                let mut ty = self.parse_inline_type(&field_hint, prop_node)?;
                let is_required = required.contains(wire_name);
                let presence = match (is_required, ty.nullable) {
                    (true, false) => PresenceIr::Required,
                    (true, true) => PresenceIr::RequiredNullable,
                    (false, _) => PresenceIr::Optional,
                };
                ty.nullable = false;
                let ebe_name = to_snake_ident(wire_name);
                fields.push(FieldIr {
                    name: ebe_name,
                    wire_name: wire_name.clone(),
                    ty,
                    presence,
                    doc: prop_node.get("description").and_then(Node::as_str).map(str::to_string),
                    deprecated: prop_node
                        .get("deprecated")
                        .and_then(Node::as_bool)
                        .and_then(|d| d.then(String::new)),
                    read_only: prop_node.get("readOnly").and_then(Node::as_bool).unwrap_or(false),
                    write_only: prop_node.get("writeOnly").and_then(Node::as_bool).unwrap_or(false),
                    flatten: false,
                    skip: false,
                    default_json: prop_node.get("default").map(Node::to_json_compact),
                    alias: None,
                    span: *kspan,
                });
            }
        }

        let additional_properties = match node.get("additionalProperties") {
            Some(ap) if ap.as_bool() == Some(false) => AdditionalPropsIr::Deny,
            Some(ap) if ap.as_object().is_some() => {
                let val_ty = self.parse_inline_type(&format!("{hint}Extra"), ap)?;
                AdditionalPropsIr::Typed(Box::new(val_ty))
            }
            _ => AdditionalPropsIr::AllowAny,
        };

        Ok(SchemaKindIr::Object { fields, additional_properties, rename_all: None })
    }

    fn parse_all_of_object(
        &mut self,
        hint: &str,
        members: &'a [Node],
    ) -> Result<SchemaKindIr, ParseError> {
        let mut merged_fields: Vec<FieldIr> = Vec::new();
        let mut seen_names: BTreeSet<String> = BTreeSet::new();
        let mut additional_properties = AdditionalPropsIr::AllowAny;

        for (i, member) in members.iter().enumerate() {
            let resolved = if let Some(ref_str) = member.get("$ref").and_then(Node::as_str) {
                self.lookup_pointer(ref_str, member.span)?
            } else {
                member
            };
            if let SchemaKindIr::Object { fields, additional_properties: ap, .. } =
                self.parse_object_kind(&format!("{hint}Part{i}"), resolved)?
            {
                if matches!(ap, AdditionalPropsIr::Deny) {
                    additional_properties = AdditionalPropsIr::Deny;
                }
                for f in fields {
                    if seen_names.insert(f.wire_name.clone()) {
                        merged_fields.push(f);
                    }
                }
            }
        }
        Ok(SchemaKindIr::Object { fields: merged_fields, additional_properties, rename_all: None })
    }

    fn parse_string_enum(&self, values: &[Node]) -> Result<SchemaKindIr, ParseError> {
        let mut variants = Vec::new();
        for (i, val) in values.iter().enumerate() {
            let wire_name = match &val.kind {
                ValueKind::Str(s) => s.clone(),
                ValueKind::Int(n) => format!("V{n}"),
                _ => format!("Variant{i}"),
            };
            variants.push(VariantIr {
                name: to_pascal_ident(&wire_name),
                wire_name,
                payload: VariantPayloadIr::Unit,
                doc: None,
                deprecated: None,
                span: val.span,
            });
        }
        Ok(SchemaKindIr::Enum { tagging: EnumTaggingIr::External, variants, rename_all: None })
    }

    fn parse_union(
        &mut self,
        hint: &str,
        branches: &'a [Node],
        discriminator: Option<&'a Node>,
    ) -> Result<SchemaKindIr, ParseError> {
        let disc_prop = discriminator.and_then(|d| d.get("propertyName")).and_then(Node::as_str);
        let mut mapping_rev: BTreeMap<String, String> = BTreeMap::new();
        if let Some(map) = discriminator.and_then(|d| d.get("mapping")).and_then(Node::as_object) {
            for (tag_val, _, ref_node) in map {
                if let Some(r) = ref_node.as_str() {
                    mapping_rev.insert(r.to_string(), tag_val.clone());
                }
            }
        }

        let mut variants = Vec::new();
        for (i, branch) in branches.iter().enumerate() {
            if branch.get("type").and_then(Node::as_str) == Some("null") {
                continue;
            }
            if let Some(tag_field) = disc_prop {
                // Internally tagged discriminated union!
                let (vname, wire_name, resolved) = if let Some(ref_str) =
                    branch.get("$ref").and_then(Node::as_str)
                {
                    let target_raw = ref_str.rsplit('/').next().unwrap_or("Variant");
                    let wire =
                        mapping_rev.get(ref_str).cloned().unwrap_or_else(|| target_raw.to_string());
                    let resolved = self.lookup_pointer(ref_str, branch.span)?;
                    (to_pascal_ident(target_raw), wire, resolved)
                } else {
                    let fallback = format!("Variant{i}");
                    (fallback.clone(), fallback, branch)
                };
                if let SchemaKindIr::Object { fields, .. } =
                    self.parse_object_kind(&format!("{hint}{vname}"), resolved)?
                {
                    let filtered: Vec<FieldIr> =
                        fields.into_iter().filter(|f| f.wire_name != tag_field).collect();
                    variants.push(VariantIr {
                        name: vname,
                        wire_name,
                        payload: if filtered.is_empty() {
                            VariantPayloadIr::Unit
                        } else {
                            VariantPayloadIr::Record(filtered)
                        },
                        doc: resolved.get("description").and_then(Node::as_str).map(str::to_string),
                        deprecated: None,
                        span: branch.span,
                    });
                }
            } else {
                // Untagged union: each branch becomes a single-element tuple variant.
                let vname = if let Some(ref_str) = branch.get("$ref").and_then(Node::as_str) {
                    to_pascal_ident(ref_str.rsplit('/').next().unwrap_or(&format!("Variant{i}")))
                } else {
                    format!("Variant{i}")
                };
                let ty = self.parse_inline_type(&format!("{hint}{vname}"), branch)?;
                variants.push(VariantIr {
                    name: vname.clone(),
                    wire_name: vname,
                    payload: VariantPayloadIr::Tuple(vec![ty]),
                    doc: branch.get("description").and_then(Node::as_str).map(str::to_string),
                    deprecated: None,
                    span: branch.span,
                });
            }
        }

        let tagging = match disc_prop {
            Some(tag) => EnumTaggingIr::Internal { tag: tag.to_string() },
            None => EnumTaggingIr::Untagged,
        };
        Ok(SchemaKindIr::Enum { tagging, variants, rename_all: None })
    }

    fn parse_constraints(&mut self, node: &Node) -> Result<ConstraintIr, ParseError> {
        let mut c = ConstraintIr::default();
        if let Some(v) = node.get("minimum") {
            c.min = node_to_num(v).map(|value| NumBound { value, exclusive: false });
        }
        if let Some(v) = node.get("exclusiveMinimum") {
            if let Some(value) = node_to_num(v) {
                c.min = Some(NumBound { value, exclusive: true });
            } else if v.as_bool() == Some(true)
                && let Some(bound) = c.min.as_mut()
            {
                bound.exclusive = true;
            }
        }
        if let Some(v) = node.get("maximum") {
            c.max = node_to_num(v).map(|value| NumBound { value, exclusive: false });
        }
        if let Some(v) = node.get("exclusiveMaximum") {
            if let Some(value) = node_to_num(v) {
                c.max = Some(NumBound { value, exclusive: true });
            } else if v.as_bool() == Some(true)
                && let Some(bound) = c.max.as_mut()
            {
                bound.exclusive = true;
            }
        }
        if let Some(v) = node.get("multipleOf") {
            c.multiple_of = node_to_num(v);
        }
        c.min_len = node.get("minLength").and_then(Node::as_u64);
        c.max_len = node.get("maxLength").and_then(Node::as_u64);
        if let Some(pat_node) = node.get("pattern")
            && let Some(pat) = pat_node.as_str()
        {
            match nfa::compile(pat) {
                Ok(bytecode) => {
                    c.pattern = Some(pat.to_string());
                    c.pattern_nfa = Some(bytecode);
                }
                Err(err) => {
                    self.warnings.push(ParseError {
                        message: format!(
                            "pattern `{pat}` cannot be compiled to linear-time NFA: {err}"
                        ),
                        span: pat_node.span,
                    });
                    c.pattern = Some(pat.to_string());
                }
            }
        }
        if let Some(fmt) = node.get("format").and_then(Node::as_str)
            && !matches!(fmt, "int32" | "int64" | "float" | "double")
        {
            c.format = Some(fmt.to_string());
        }
        c.min_items = node.get("minItems").and_then(Node::as_u64);
        c.max_items = node.get("maxItems").and_then(Node::as_u64);
        c.unique_items = node.get("uniqueItems").and_then(Node::as_bool).unwrap_or(false);
        c.min_props = node.get("minProperties").and_then(Node::as_u64);
        c.max_props = node.get("maxProperties").and_then(Node::as_u64);
        c.read_only = node.get("readOnly").and_then(Node::as_bool).unwrap_or(false);
        c.write_only = node.get("writeOnly").and_then(Node::as_bool).unwrap_or(false);
        c.default_json = node.get("default").map(Node::to_json_compact);
        c.example_json = node
            .get("example")
            .or_else(|| node.get("examples").and_then(Node::as_array).and_then(|a| a.first()))
            .map(Node::to_json_compact);
        Ok(c)
    }

    fn parse_paths(&mut self) -> Result<Vec<OperationIr>, ParseError> {
        let mut ops = Vec::new();
        let Some(paths) = self.root.get("paths").and_then(Node::as_object) else {
            return Ok(ops);
        };
        for (path_str, _, path_item) in paths {
            let Some(entries) = path_item.as_object() else { continue };
            let shared_params = path_item.get("parameters").and_then(Node::as_array).unwrap_or(&[]);
            for (method_key, op_span, op_node) in entries {
                let Some(method) = HttpMethod::from_lower(method_key) else { continue };
                let op_id = op_node
                    .get("operationId")
                    .and_then(Node::as_str)
                    .map(to_snake_ident)
                    .unwrap_or_else(|| default_op_id(method, path_str));
                let op_pascal = to_pascal_ident(&op_id);

                let mut params = Vec::new();
                let op_params = op_node.get("parameters").and_then(Node::as_array).unwrap_or(&[]);
                for p in shared_params.iter().chain(op_params.iter()) {
                    let resolved = if let Some(r) = p.get("$ref").and_then(Node::as_str) {
                        self.lookup_pointer(r, p.span)?
                    } else {
                        p
                    };
                    let Some(wire_name) = resolved.get("name").and_then(Node::as_str) else {
                        continue;
                    };
                    let loc = match resolved.get("in").and_then(Node::as_str).unwrap_or("query") {
                        "path" => ParamIn::Path,
                        "header" => ParamIn::Header,
                        "cookie" => ParamIn::Cookie,
                        _ => ParamIn::Query,
                    };
                    let required = loc == ParamIn::Path
                        || resolved.get("required").and_then(Node::as_bool).unwrap_or(false);
                    let ty = match resolved.get("schema") {
                        Some(sn) => self.parse_inline_type(
                            &format!("{op_pascal}{}", to_pascal_ident(wire_name)),
                            sn,
                        )?,
                        None => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::String)),
                    };
                    params.push(ParamIr {
                        name: to_snake_ident(wire_name),
                        wire_name: wire_name.to_string(),
                        location: loc,
                        ty,
                        required,
                        doc: resolved.get("description").and_then(Node::as_str).map(str::to_string),
                        deprecated: resolved
                            .get("deprecated")
                            .and_then(Node::as_bool)
                            .and_then(|d| d.then(String::new)),
                        span: p.span,
                    });
                }

                let body = if let Some(rb) = op_node.get("requestBody") {
                    let resolved = if let Some(r) = rb.get("$ref").and_then(Node::as_str) {
                        self.lookup_pointer(r, rb.span)?
                    } else {
                        rb
                    };
                    if let Some((ct, media)) = pick_json_media(resolved)
                        && let Some(schema_node) = media.get("schema")
                    {
                        let ty =
                            self.parse_inline_type(&format!("{op_pascal}Body"), schema_node)?;
                        Some(BodyIr {
                            ty,
                            content_type: ct.to_string(),
                            required: resolved
                                .get("required")
                                .and_then(Node::as_bool)
                                .unwrap_or(true),
                            doc: resolved
                                .get("description")
                                .and_then(Node::as_str)
                                .map(str::to_string),
                            span: rb.span,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };

                let mut responses = Vec::new();
                if let Some(resps) = op_node.get("responses").and_then(Node::as_object) {
                    for (code_str, rspan, rnode) in resps {
                        let status = if code_str == "default" {
                            ResponseStatus::Default
                        } else if let Ok(code) = code_str.parse::<u16>() {
                            ResponseStatus::Code(code)
                        } else {
                            continue;
                        };
                        let resolved = if let Some(r) = rnode.get("$ref").and_then(Node::as_str) {
                            self.lookup_pointer(r, rnode.span)?
                        } else {
                            rnode
                        };
                        let (ty, content_type) = if let Some((ct, media)) =
                            pick_json_media(resolved)
                            && let Some(sn) = media.get("schema")
                        {
                            let hint = format!("{op_pascal}Response{}", status.as_key());
                            (self.parse_inline_type(&hint, sn)?, Some(ct.to_string()))
                        } else {
                            (SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::Unit)), None)
                        };
                        responses.push(ResponseIr {
                            status,
                            ty,
                            content_type,
                            description: resolved
                                .get("description")
                                .and_then(Node::as_str)
                                .map(str::to_string),
                            span: *rspan,
                        });
                    }
                }

                let mut auth = Vec::new();
                if let Some(sec) = op_node.get("security").and_then(Node::as_array) {
                    for req in sec {
                        if let Some(entries) = req.as_object() {
                            for (scheme_name, _, _) in entries {
                                if !auth.contains(scheme_name) {
                                    auth.push(scheme_name.clone());
                                }
                            }
                        }
                    }
                }

                ops.push(OperationIr {
                    id: op_id,
                    method,
                    path: path_str.clone(),
                    doc: op_node
                        .get("summary")
                        .or_else(|| op_node.get("description"))
                        .and_then(Node::as_str)
                        .map(str::to_string),
                    deprecated: op_node
                        .get("deprecated")
                        .and_then(Node::as_bool)
                        .and_then(|d| d.then(String::new)),
                    auth,
                    params,
                    body,
                    responses,
                    span: *op_span,
                });
            }
        }
        Ok(ops)
    }

    fn resolve_schema_ref(
        &mut self,
        ref_str: &str,
        span: Span,
    ) -> Result<(String, bool), ParseError> {
        if let Some(local) = ref_str.strip_prefix("#/components/schemas/") {
            let name = to_pascal_ident(local);
            if self.visiting.iter().any(|v| v == &name) {
                return Ok((name, true));
            }
            if !self.schemas.contains_key(&name) {
                let target = self.lookup_pointer(ref_str, span)?;
                self.parse_component_schema(&name, target.span, target)?;
            }
            return Ok((name, false));
        }
        if !ref_str.starts_with('#') {
            if let Some((file_part, _)) = ref_str.split_once('#') {
                self.external_refs.push(file_part.to_string());
            } else {
                self.external_refs.push(ref_str.to_string());
            }
            return Err(ParseError {
                message: format!(
                    "external `$ref` `{ref_str}` must be bundled or referenced as a local `#/components/schemas/...`"
                ),
                span,
            });
        }
        Err(ParseError { message: format!("unsupported schema `$ref` `{ref_str}`"), span })
    }

    fn lookup_pointer(&self, pointer: &str, span: Span) -> Result<&'a Node, ParseError> {
        let Some(rest) = pointer.strip_prefix("#/") else {
            return Err(ParseError {
                message: format!("unsupported JSON Pointer `{pointer}`"),
                span,
            });
        };
        let mut cur = self.root;
        for part in rest.split('/') {
            let unescaped = part.replace("~1", "/").replace("~0", "~");
            cur = cur.get(&unescaped).ok_or_else(|| ParseError {
                message: format!("broken `$ref` `{pointer}`: missing segment `{unescaped}`"),
                span,
            })?;
        }
        Ok(cur)
    }

    fn unique_schema_name(&self, hint: &str) -> String {
        let base = to_pascal_ident(hint);
        if !self.schemas.contains_key(&base) && !self.visiting.contains(&base) {
            return base;
        }
        let mut n = 2usize;
        loop {
            let cand = format!("{base}{n}");
            if !self.schemas.contains_key(&cand) && !self.visiting.contains(&cand) {
                return cand;
            }
            n += 1;
        }
    }
}

fn pick_json_media(node: &Node) -> Option<(&str, &Node)> {
    let content = node.get("content")?.as_object()?;
    if let Some((k, _, v)) = content.iter().find(|(k, _, _)| k == "application/json") {
        return Some((k.as_str(), v));
    }
    if let Some((k, _, v)) = content.iter().find(|(k, _, _)| k.ends_with("+json")) {
        return Some((k.as_str(), v));
    }
    content.first().map(|(k, _, v)| (k.as_str(), v))
}

fn extract_type_and_nullable(node: &Node) -> (Option<String>, bool) {
    let mut nullable = node.get("nullable").and_then(Node::as_bool).unwrap_or(false);
    let base = match node.get("type").map(|n| &n.kind) {
        Some(ValueKind::Str(s)) => Some(s.clone()),
        Some(ValueKind::Array(arr)) => {
            let mut primary = None;
            for item in arr {
                if let Some(s) = item.as_str() {
                    if s == "null" {
                        nullable = true;
                    } else if primary.is_none() {
                        primary = Some(s.to_string());
                    }
                }
            }
            primary
        }
        _ => None,
    };
    (base, nullable)
}

fn map_primitive_type(ty: &str, format: Option<&str>) -> ScalarKindIr {
    match (ty, format) {
        ("boolean", _) => ScalarKindIr::Bool,
        ("integer", Some("int32")) => ScalarKindIr::I32,
        ("integer", Some("int64")) => ScalarKindIr::I64,
        ("integer", Some("uint8")) => ScalarKindIr::U8,
        ("integer", Some("uint16")) => ScalarKindIr::U16,
        ("integer", Some("uint32")) => ScalarKindIr::U32,
        ("integer", Some("uint64")) => ScalarKindIr::U64,
        ("integer", _) => ScalarKindIr::I64,
        ("number", Some("float")) => ScalarKindIr::F32,
        ("number", _) => ScalarKindIr::F64,
        ("string", _) => ScalarKindIr::String,
        ("null", _) => ScalarKindIr::Unit,
        _ => ScalarKindIr::JsonValue,
    }
}

fn node_to_num(node: &Node) -> Option<NumLiteral> {
    match &node.kind {
        ValueKind::Int(i) => Some(NumLiteral::Int(*i)),
        ValueKind::Float(f) => Some(NumLiteral::from_f64(*f)),
        _ => None,
    }
}

fn default_op_id(method: HttpMethod, path: &str) -> String {
    let mut s = method.as_lower().to_string();
    for seg in path.split('/').filter(|p| !p.is_empty()) {
        s.push('_');
        let clean = seg.trim_matches(|c| c == '{' || c == '}');
        if seg.starts_with('{') {
            s.push_str("by_");
        }
        s.push_str(&to_snake_ident(clean));
    }
    s
}

/// Convert arbitrary OpenAPI name (e.g. `pet-id`, `UserAccount`, `X-Request-Id`) to a valid Ebe snake_case identifier.
pub fn to_snake_ident(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = true;
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() {
                if !prev_sep && i > 0 {
                    out.push('_');
                }
                out.push(ch.to_ascii_lowercase());
            } else {
                out.push(ch);
            }
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, '_');
    }
    escape_ebe_keyword(out)
}

/// Convert arbitrary OpenAPI name to a valid Ebe PascalCase identifier.
pub fn to_pascal_ident(raw: &str) -> String {
    let mut out = String::new();
    let mut cap_next = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if cap_next {
                out.push(ch.to_ascii_uppercase());
                cap_next = false;
            } else {
                out.push(ch);
            }
        } else {
            cap_next = true;
        }
    }
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, 'T');
    }
    out
}

fn escape_ebe_keyword(s: String) -> String {
    match s.as_str() {
        "fn" | "let" | "mut" | "struct" | "enum" | "impl" | "const" | "static" | "use" | "pub"
        | "extern" | "unchecked" | "if" | "else" | "match" | "while" | "loop" | "for" | "in"
        | "return" | "break" | "continue" | "defer" | "as" | "true" | "false" | "trait" | "dyn"
        | "where" | "self" | "Self" | "async" | "await" | "type" => format!("{s}_"),
        _ => s,
    }
}
