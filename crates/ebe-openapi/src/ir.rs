//! Canonical OpenAPI 3.1 intermediate representation shared by both directions:
//! - Ebe source (`ebe-sema`) -> `OpenApiDoc` -> OpenAPI 3.1 JSON / YAML
//! - External OpenAPI 3.1 JSON / YAML -> `OpenApiDoc` -> virtual `ItemTree`

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Byte range in a source file (either `.ebe` or `.json`/`.yaml`).
pub type Span = (u32, u32);

/// A complete OpenAPI 3.1 document in canonical IR form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OpenApiDoc {
    pub openapi: String,
    pub info: ApiInfoIr,
    pub servers: Vec<ServerIr>,
    pub security_schemes: BTreeMap<String, SecuritySchemeIr>,
    /// Component schemas (`#/components/schemas/<Name>`), ordered deterministically.
    pub schemas: BTreeMap<String, NamedSchemaIr>,
    /// HTTP operations declared in `paths`.
    pub operations: Vec<OperationIr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiInfoIr {
    pub title: String,
    pub version: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerIr {
    pub url: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SecuritySchemeIr {
    Http { scheme: String, bearer_format: Option<String>, description: Option<String> },
    ApiKey { name: String, location: ApiKeyLocation, description: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApiKeyLocation {
    Header,
    Query,
    Cookie,
}

impl ApiKeyLocation {
    pub fn as_str(self) -> &'static str {
        match self {
            ApiKeyLocation::Header => "header",
            ApiKeyLocation::Query => "query",
            ApiKeyLocation::Cookie => "cookie",
        }
    }
}

/// A named component schema in `#/components/schemas/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NamedSchemaIr {
    pub name: String,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub span: Span,
    pub kind: SchemaKindIr,
    pub constraints: ConstraintIr,
}

/// Wire representation of a schema enum.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EnumTaggingIr {
    /// Default Ebe/serde external tagging: `{"Circle": 1.5}` or `"Unit"`.
    External,
    /// Internally tagged with OpenAPI `discriminator`: `{"kind": "card", "last4": "4242"}`.
    Internal { tag: String },
    /// Adjacently tagged: `{"type": "Created", "payload": { ... }}`.
    Adjacent { tag: String, content: String },
    /// Untagged (`anyOf` / `oneOf` without discriminator).
    Untagged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarKindIr {
    Bool,
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    F32,
    F64,
    Char,
    String,
    Unit,
    JsonValue,
}

impl ScalarKindIr {
    pub fn is_integer(self) -> bool {
        matches!(
            self,
            ScalarKindIr::I8
                | ScalarKindIr::I16
                | ScalarKindIr::I32
                | ScalarKindIr::I64
                | ScalarKindIr::Isize
                | ScalarKindIr::U8
                | ScalarKindIr::U16
                | ScalarKindIr::U32
                | ScalarKindIr::U64
                | ScalarKindIr::Usize
        )
    }

    pub fn is_numeric(self) -> bool {
        self.is_integer() || matches!(self, ScalarKindIr::F32 | ScalarKindIr::F64)
    }

    pub fn ebe_type_name(self) -> &'static str {
        match self {
            ScalarKindIr::Bool => "bool",
            ScalarKindIr::I8 => "i8",
            ScalarKindIr::I16 => "i16",
            ScalarKindIr::I32 => "i32",
            ScalarKindIr::I64 => "i64",
            ScalarKindIr::Isize => "isize",
            ScalarKindIr::U8 => "u8",
            ScalarKindIr::U16 => "u16",
            ScalarKindIr::U32 => "u32",
            ScalarKindIr::U64 => "u64",
            ScalarKindIr::Usize => "usize",
            ScalarKindIr::F32 => "f32",
            ScalarKindIr::F64 => "f64",
            ScalarKindIr::Char => "char",
            ScalarKindIr::String => "String",
            ScalarKindIr::Unit => "()",
            ScalarKindIr::JsonValue => "core::json::Value",
        }
    }
}

/// Presence & nullability semantics on a struct property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PresenceIr {
    /// `T`: required property, non-null.
    Required,
    /// `Option<T>`: optional property (omitted or `null`).
    Optional,
    /// `Nullable<T>`: required property, allows `null`.
    RequiredNullable,
    /// `Patch<T>`: tri-state (`Absent` | `Null` | `Value(T)`).
    Patch,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SchemaKindIr {
    Scalar(ScalarKindIr),
    /// Reference to `#/components/schemas/<name>`. `boxed` is true on recursive back-edges.
    Ref {
        name: String,
        boxed: bool,
    },
    /// A constrained newtype wrapping another schema (`schema Email = String where { ... }`).
    Newtype {
        inner: Box<SchemaTypeIr>,
    },
    /// An object with named properties.
    Object {
        fields: Vec<FieldIr>,
        /// `false` when `#[strict]` (`additionalProperties: false`).
        additional_properties: AdditionalPropsIr,
        rename_all: Option<String>,
    },
    /// A list/array (`Vec<T>`, `Set<T>`, `[T; N]`).
    Array {
        items: Box<SchemaTypeIr>,
        fixed_len: Option<u64>,
    },
    /// A string-keyed map (`Map<String, V>`).
    Map {
        values: Box<SchemaTypeIr>,
    },
    /// A tuple (`(A, B)`): `prefixItems`.
    Tuple {
        items: Vec<SchemaTypeIr>,
    },
    /// An enum / tagged or untagged union.
    Enum {
        tagging: EnumTaggingIr,
        variants: Vec<VariantIr>,
        rename_all: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AdditionalPropsIr {
    AllowAny,
    Deny,
    Typed(Box<SchemaTypeIr>),
}

/// An inline schema type expression (possibly carrying inline `where { ... }` constraints).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchemaTypeIr {
    pub kind: SchemaKindIr,
    pub nullable: bool,
    pub constraints: ConstraintIr,
}

impl SchemaTypeIr {
    pub fn plain(kind: SchemaKindIr) -> Self {
        Self { kind, nullable: false, constraints: ConstraintIr::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldIr {
    /// Rust/Ebe identifier name.
    pub name: String,
    /// Wire JSON property name (after `rename` / `rename_all`).
    pub wire_name: String,
    pub ty: SchemaTypeIr,
    pub presence: PresenceIr,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub read_only: bool,
    pub write_only: bool,
    pub flatten: bool,
    pub skip: bool,
    pub default_json: Option<String>,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VariantPayloadIr {
    Unit,
    Tuple(Vec<SchemaTypeIr>),
    Record(Vec<FieldIr>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantIr {
    /// Ebe variant name.
    pub name: String,
    /// Wire tag/name (after `rename` / `rename_all`).
    pub wire_name: String,
    pub payload: VariantPayloadIr,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub span: Span,
}

/// A numeric literal stored canonically so `ConstraintIr` stays `Eq + Hash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NumLiteral {
    Int(i128),
    /// IEEE-754 f64 bits (canonicalized so -0.0 becomes +0.0).
    Float(u64),
}

impl NumLiteral {
    pub fn from_f64(v: f64) -> Self {
        let v = if v == 0.0 { 0.0 } else { v };
        NumLiteral::Float(v.to_bits())
    }

    pub fn as_f64(self) -> f64 {
        match self {
            NumLiteral::Int(i) => i as f64,
            NumLiteral::Float(bits) => f64::from_bits(bits),
        }
    }

    pub fn display_json(self) -> String {
        match self {
            NumLiteral::Int(i) => i.to_string(),
            NumLiteral::Float(bits) => {
                let v = f64::from_bits(bits);
                if v.fract() == 0.0 && v.abs() < 1e15 { format!("{v:.1}") } else { format!("{v}") }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NumBound {
    pub value: NumLiteral,
    pub exclusive: bool,
}

/// Compiler-checked OpenAPI 3.1 / JSON Schema 2020-12 constraints.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstraintIr {
    pub min: Option<NumBound>,
    pub max: Option<NumBound>,
    pub multiple_of: Option<NumLiteral>,
    pub min_len: Option<u64>,
    pub max_len: Option<u64>,
    pub pattern: Option<String>,
    /// Precompiled linear-time Thompson NFA bytecode for `pattern`.
    pub pattern_nfa: Option<Vec<u8>>,
    pub format: Option<String>,
    pub min_items: Option<u64>,
    pub max_items: Option<u64>,
    pub unique_items: bool,
    pub min_props: Option<u64>,
    pub max_props: Option<u64>,
    pub read_only: bool,
    pub write_only: bool,
    pub default_json: Option<String>,
    pub example_json: Option<String>,
}

impl ConstraintIr {
    pub fn is_empty(&self) -> bool {
        self.min.is_none()
            && self.max.is_none()
            && self.multiple_of.is_none()
            && self.min_len.is_none()
            && self.max_len.is_none()
            && self.pattern.is_none()
            && self.format.is_none()
            && self.min_items.is_none()
            && self.max_items.is_none()
            && !self.unique_items
            && self.min_props.is_none()
            && self.max_props.is_none()
            && !self.read_only
            && !self.write_only
            && self.default_json.is_none()
            && self.example_json.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl HttpMethod {
    pub fn from_upper(s: &str) -> Option<Self> {
        Some(match s {
            "GET" => HttpMethod::Get,
            "POST" => HttpMethod::Post,
            "PUT" => HttpMethod::Put,
            "PATCH" => HttpMethod::Patch,
            "DELETE" => HttpMethod::Delete,
            "HEAD" => HttpMethod::Head,
            "OPTIONS" => HttpMethod::Options,
            _ => return None,
        })
    }

    pub fn from_lower(s: &str) -> Option<Self> {
        Some(match s {
            "get" => HttpMethod::Get,
            "post" => HttpMethod::Post,
            "put" => HttpMethod::Put,
            "patch" => HttpMethod::Patch,
            "delete" => HttpMethod::Delete,
            "head" => HttpMethod::Head,
            "options" => HttpMethod::Options,
            _ => return None,
        })
    }

    pub fn as_upper(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Head => "HEAD",
            HttpMethod::Options => "OPTIONS",
        }
    }

    pub fn as_lower(self) -> &'static str {
        match self {
            HttpMethod::Get => "get",
            HttpMethod::Post => "post",
            HttpMethod::Put => "put",
            HttpMethod::Patch => "patch",
            HttpMethod::Delete => "delete",
            HttpMethod::Head => "head",
            HttpMethod::Options => "options",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ParamIn {
    Path,
    Query,
    Header,
    Cookie,
}

impl ParamIn {
    pub fn as_str(self) -> &'static str {
        match self {
            ParamIn::Path => "path",
            ParamIn::Query => "query",
            ParamIn::Header => "header",
            ParamIn::Cookie => "cookie",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamIr {
    /// Ebe parameter variable name.
    pub name: String,
    /// Wire parameter name (e.g. `"X-Request-Id"` for headers).
    pub wire_name: String,
    pub location: ParamIn,
    pub ty: SchemaTypeIr,
    pub required: bool,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BodyIr {
    pub ty: SchemaTypeIr,
    pub content_type: String,
    pub required: bool,
    pub doc: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ResponseStatus {
    Code(u16),
    Default,
}

impl ResponseStatus {
    pub fn as_key(self) -> String {
        match self {
            ResponseStatus::Code(c) => c.to_string(),
            ResponseStatus::Default => "default".to_string(),
        }
    }

    pub fn variant_name(self) -> String {
        match self {
            ResponseStatus::Code(c) => format!("Status{c}"),
            ResponseStatus::Default => "Default".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResponseIr {
    pub status: ResponseStatus,
    pub ty: SchemaTypeIr,
    pub content_type: Option<String>,
    pub description: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OperationIr {
    pub id: String,
    pub method: HttpMethod,
    pub path: String,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub auth: Vec<String>,
    pub params: Vec<ParamIr>,
    pub body: Option<BodyIr>,
    pub responses: Vec<ResponseIr>,
    pub span: Span,
}

/// Extract `{param}` placeholders from an OpenAPI path template such as `"/pets/{id}/toys/{toy_id}"`.
pub fn path_template_params(template: &str) -> Result<Vec<(String, usize, usize)>, String> {
    let mut out = Vec::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let start = i;
                i += 1;
                let name_start = i;
                while i < bytes.len() && bytes[i] != b'}' {
                    if bytes[i] == b'{' || bytes[i] == b'/' {
                        return Err(format!(
                            "unclosed path parameter starting at byte {start} in `{template}`"
                        ));
                    }
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(format!(
                        "unclosed path parameter starting at byte {start} in `{template}`"
                    ));
                }
                let name = &template[name_start..i];
                if name.is_empty() {
                    return Err(format!("empty path parameter `{{}}` in `{template}`"));
                }
                out.push((name.to_string(), start, i + 1));
                i += 1;
            }
            b'}' => {
                return Err(format!("unmatched `}}` at byte {i} in `{template}`"));
            }
            _ => i += 1,
        }
    }
    Ok(out)
}

/// Normalize a path template for duplicate detection by replacing `{anything}` with `{}`.
pub fn normalize_path_template(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut in_brace = false;
    for ch in template.chars() {
        match ch {
            '{' => {
                in_brace = true;
                out.push('{');
            }
            '}' => {
                in_brace = false;
                out.push('}');
            }
            c if !in_brace => out.push(c),
            _ => {}
        }
    }
    out
}

/// Known OpenAPI 3.1 / JSON Schema 2020-12 string formats recognized by `core::schema`.
pub const KNOWN_STRING_FORMATS: &[&str] = &[
    "date-time",
    "date",
    "time",
    "duration",
    "email",
    "idn-email",
    "hostname",
    "ipv4",
    "ipv6",
    "uri",
    "uri-reference",
    "uuid",
    "byte",
    "binary",
    "password",
    "regex",
];
