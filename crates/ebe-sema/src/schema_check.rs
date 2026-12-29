//! Compile-time OpenAPI 3.1 schema constraint checking, `api` contract verification,
//! and canonical `Env -> ebe_openapi::OpenApiDoc` lowering.

use std::collections::{BTreeMap, BTreeSet};

use ebe_openapi::{
    AdditionalPropsIr, ApiInfoIr, ApiKeyLocation, BodyIr, ConstraintIr, EnumTaggingIr, FieldIr,
    HttpMethod, NamedSchemaIr, NumBound, NumLiteral, OpenApiDoc, OperationIr, ParamIn, ParamIr,
    PresenceIr, ResponseIr, ResponseStatus, ScalarKindIr, SchemaKindIr, SchemaTypeIr,
    SecuritySchemeIr, ServerIr, VariantIr, VariantPayloadIr, diff_docs, nfa,
    normalize_path_template, path_template_params,
};

use crate::consteval::ConstExpr;
use crate::item_tree::{ApiDecl, Def, SchemaConstraintRef, SchemaTagging, VariantKind};
use crate::scope::{
    AdtDef, AdtKind, ApiBodyDef, ApiDef, ApiParamDef, ApiResponseDef, ApiRouteDef, Env, FieldDef,
    Resolver,
};
use crate::ty::{DefId, Diagnostic, FloatTy, IntTy, Lit, Span, Ty};

/// Convert an Ebe identifier name into the requested wire case (matching `core::reflect::recase`).
pub fn recase(name: &str, case: &str) -> String {
    match case {
        "lowercase" => return name.to_ascii_lowercase(),
        "UPPERCASE" => return name.to_ascii_uppercase(),
        _ => {}
    }
    let words = split_words(name);
    match case {
        "snake_case" => words.iter().map(|w| w.to_ascii_lowercase()).collect::<Vec<_>>().join("_"),
        "SCREAMING_SNAKE_CASE" => {
            words.iter().map(|w| w.to_ascii_uppercase()).collect::<Vec<_>>().join("_")
        }
        "kebab-case" => words.iter().map(|w| w.to_ascii_lowercase()).collect::<Vec<_>>().join("-"),
        "SCREAMING-KEBAB-CASE" => {
            words.iter().map(|w| w.to_ascii_uppercase()).collect::<Vec<_>>().join("-")
        }
        "PascalCase" => words.iter().map(|w| capitalize(w)).collect::<String>(),
        "camelCase" => words
            .iter()
            .enumerate()
            .map(|(i, w)| if i == 0 { w.to_ascii_lowercase() } else { capitalize(w) })
            .collect::<String>(),
        _ => name.to_string(),
    }
}

fn split_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch == '_' || ch == '-' {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else if ch.is_ascii_uppercase()
            && !cur.is_empty()
            && !cur.chars().last().unwrap().is_ascii_uppercase()
        {
            words.push(std::mem::take(&mut cur));
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn capitalize(w: &str) -> String {
    let mut chars = w.chars();
    let Some(first) = chars.next() else { return String::new() };
    let mut out = String::new();
    out.push(first.to_ascii_uppercase());
    for c in chars {
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn lookup_adt<'a>(
    env: &'a Env,
    own_adts: &'a BTreeMap<DefId, AdtDef>,
    id: DefId,
) -> Option<&'a AdtDef> {
    own_adts.get(&id).or_else(|| env.adt(id))
}

/// Unwrap `Option<T>`, `Nullable<T>`, `Patch<T>`, or a `schema Name = Base` newtype to check
/// what underlying kind constraints apply to.
fn unwrap_for_constraints<'a>(
    ty: &'a Ty,
    env: &'a Env,
    own_adts: &'a BTreeMap<DefId, AdtDef>,
) -> &'a Ty {
    let mut cur = ty;
    for _ in 0..8 {
        if let Ty::Adt(id, args) = cur {
            if (env.core_type("Option") == Some(*id)
                || env.schema_type("Nullable") == Some(*id)
                || env.schema_type("Patch") == Some(*id))
                && let Some(inner) = args.first()
            {
                cur = inner;
                continue;
            }
            if let Some(adt) = lookup_adt(env, own_adts, *id)
                && let Some(inner) = adt.schema_newtype_inner()
            {
                cur = inner;
                continue;
            }
        }
        break;
    }
    cur
}

fn is_string_ty(ty: &Ty, env: &Env) -> bool {
    matches!(ty, Ty::Str) || matches!(ty, Ty::Adt(id, _) if env.core_type("String") == Some(*id))
}

fn is_list_ty(ty: &Ty, env: &Env) -> bool {
    if matches!(ty, Ty::Array(..) | Ty::Slice(..)) {
        return true;
    }
    matches!(
        ty,
        Ty::Adt(id, _)
            if env.core_type("Vec") == Some(*id)
                || env.core_type("Set") == Some(*id)
                || env.core_type("SortedSet") == Some(*id)
                || env.core_type("Deque") == Some(*id)
    )
}

fn is_map_ty(ty: &Ty, env: &Env) -> bool {
    matches!(
        ty,
        Ty::Adt(id, _) if env.core_type("Map") == Some(*id) || env.core_type("SortedMap") == Some(*id)
    )
}

/// Evaluate a simple constant constraint expression (literal or negated numeric literal).
fn eval_constraint_lit(expr: &Option<ConstExpr>) -> Option<Lit> {
    match expr {
        Some(ConstExpr::Lit(l)) => Some(l.clone()),
        Some(ConstExpr::Neg(inner)) => match inner.as_ref() {
            ConstExpr::Lit(Lit::Int(i)) => Some(Lit::Int(-i)),
            ConstExpr::Lit(Lit::Float(bits)) => {
                Some(Lit::Float((-f64::from_bits(*bits)).to_bits()))
            }
            _ => None,
        },
        _ => None,
    }
}

fn lit_to_num(lit: &Lit) -> Option<NumLiteral> {
    match lit {
        Lit::Int(i) => Some(NumLiteral::Int(*i)),
        Lit::Float(bits) => Some(NumLiteral::from_f64(f64::from_bits(*bits))),
        _ => None,
    }
}

/// Validate a `where { ... }` constraint list against `ty` and return compiled `ConstraintIr`.
pub fn check_constraints(
    ty: &Ty,
    decls: &[SchemaConstraintRef],
    env: &Env,
    own_adts: &BTreeMap<DefId, AdtDef>,
    diags: &mut Vec<Diagnostic>,
) -> ConstraintIr {
    let mut out = ConstraintIr::default();
    if decls.is_empty() || ty.is_error() {
        return out;
    }
    let eff = unwrap_for_constraints(ty, env, own_adts);
    let is_num = eff.is_numeric();
    let is_str = is_string_ty(eff, env);
    let is_list = is_list_ty(eff, env);
    let is_map = is_map_ty(eff, env);

    let mut seen = BTreeSet::new();
    for c in decls {
        if !seen.insert(c.name.as_str()) {
            diags.push(Diagnostic::error(
                c.span,
                format!("duplicate schema constraint `{}`", c.name),
            ));
            continue;
        }
        let lit = eval_constraint_lit(&c.value);
        match c.name.as_str() {
            "min" | "exclusive_min" | "max" | "exclusive_max" | "multiple_of" => {
                if !is_num {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` applies only to numeric types", c.name),
                    ));
                    continue;
                }
                let Some(num) = lit.as_ref().and_then(lit_to_num) else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` expects a numeric literal", c.name),
                    ));
                    continue;
                };
                // Range-check integer literals against integer type bounds.
                if let (Ty::Int(ity), NumLiteral::Int(val)) = (eff, num) {
                    let (lo, hi) = ity.range();
                    if val < lo || val > hi {
                        diags.push(Diagnostic::error(
                            c.span,
                            format!(
                                "constraint `{}` value `{val}` is out of range for `{}` ({lo}..={hi})",
                                c.name,
                                ity.name()
                            ),
                        ));
                        continue;
                    }
                }
                match c.name.as_str() {
                    "min" => out.min = Some(NumBound { value: num, exclusive: false }),
                    "exclusive_min" => out.min = Some(NumBound { value: num, exclusive: true }),
                    "max" => out.max = Some(NumBound { value: num, exclusive: false }),
                    "exclusive_max" => out.max = Some(NumBound { value: num, exclusive: true }),
                    "multiple_of" => {
                        if num.as_f64() <= 0.0 {
                            diags.push(Diagnostic::error(
                                c.span,
                                "`multiple_of` must be greater than zero",
                            ));
                        } else {
                            out.multiple_of = Some(num);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            "min_len" | "max_len" => {
                if !is_str {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` applies only to `String` types", c.name),
                    ));
                    continue;
                }
                let Some(Lit::Int(v)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` expects a non-negative integer", c.name),
                    ));
                    continue;
                };
                let Ok(u) = u64::try_from(v) else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("`{}` cannot be negative", c.name),
                    ));
                    continue;
                };
                if c.name == "min_len" {
                    out.min_len = Some(u);
                } else {
                    out.max_len = Some(u);
                }
            }
            "pattern" => {
                if !is_str {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `pattern` applies only to `String` types",
                    ));
                    continue;
                }
                let Some(Lit::Str(pat)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `pattern` expects a string literal",
                    ));
                    continue;
                };
                match nfa::compile(&pat) {
                    Ok(bytecode) => {
                        out.pattern = Some(pat);
                        out.pattern_nfa = Some(bytecode);
                    }
                    Err(err) => {
                        diags.push(Diagnostic::error(
                            c.span,
                            format!("invalid schema regex `pattern`: {err}"),
                        ));
                    }
                }
            }
            "format" => {
                if !is_str {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `format` applies only to `String` types",
                    ));
                    continue;
                }
                let Some(Lit::Str(fmt)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `format` expects a string literal",
                    ));
                    continue;
                };
                out.format = Some(fmt);
            }
            "min_items" | "max_items" => {
                if !is_list {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` applies only to list/array types", c.name),
                    ));
                    continue;
                }
                let Some(Lit::Int(v)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` expects a non-negative integer", c.name),
                    ));
                    continue;
                };
                let Ok(u) = u64::try_from(v) else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("`{}` cannot be negative", c.name),
                    ));
                    continue;
                };
                if c.name == "min_items" {
                    out.min_items = Some(u);
                } else {
                    out.max_items = Some(u);
                }
            }
            "unique" => {
                if !is_list {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `unique` applies only to list types",
                    ));
                    continue;
                }
                let Some(Lit::Bool(b)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        "constraint `unique` expects `true` or `false`",
                    ));
                    continue;
                };
                out.unique_items = b;
            }
            "min_props" | "max_props" => {
                if !is_map {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` applies only to `Map` types", c.name),
                    ));
                    continue;
                }
                let Some(Lit::Int(v)) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` expects a non-negative integer", c.name),
                    ));
                    continue;
                };
                let Ok(u) = u64::try_from(v) else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("`{}` cannot be negative", c.name),
                    ));
                    continue;
                };
                if c.name == "min_props" {
                    out.min_props = Some(u);
                } else {
                    out.max_props = Some(u);
                }
            }
            "default" | "example" => {
                let Some(l) = lit else {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("constraint `{}` expects a constant literal", c.name),
                    ));
                    continue;
                };
                if !lit_matches_ty(&l, eff, env) {
                    diags.push(Diagnostic::error(
                        c.span,
                        format!("`{}` literal does not match the schema's type", c.name),
                    ));
                    continue;
                }
                let json = lit_to_json(&l);
                if c.name == "default" {
                    out.default_json = Some(json);
                } else {
                    out.example_json = Some(json);
                }
            }
            other => {
                diags.push(Diagnostic::error(
                    c.span,
                    format!(
                        "unknown schema constraint `{other}`; expected one of `min`, `max`, \
                         `exclusive_min`, `exclusive_max`, `multiple_of`, `min_len`, `max_len`, \
                         `pattern`, `format`, `min_items`, `max_items`, `unique`, `min_props`, \
                         `max_props`, `default`, `example`"
                    ),
                ));
            }
        }
    }

    // Coherence checks across pairs of constraints.
    if let (Some(lo), Some(hi)) = (out.min, out.max) {
        let lv = lo.value.as_f64();
        let hv = hi.value.as_f64();
        if lv > hv || (lv == hv && (lo.exclusive || hi.exclusive)) {
            diags.push(Diagnostic::error(
                decls[0].span,
                format!(
                    "impossible numeric range: lower bound `{}` exceeds upper bound `{}`",
                    lo.value.display_json(),
                    hi.value.display_json()
                ),
            ));
        }
    }
    if let (Some(lo), Some(hi)) = (out.min_len, out.max_len)
        && lo > hi
    {
        diags.push(Diagnostic::error(
            decls[0].span,
            format!("impossible string length range: `min_len` ({lo}) > `max_len` ({hi})"),
        ));
    }
    if let (Some(lo), Some(hi)) = (out.min_items, out.max_items)
        && lo > hi
    {
        diags.push(Diagnostic::error(
            decls[0].span,
            format!("impossible array length range: `min_items` ({lo}) > `max_items` ({hi})"),
        ));
    }
    if let (Some(lo), Some(hi)) = (out.min_props, out.max_props)
        && lo > hi
    {
        diags.push(Diagnostic::error(
            decls[0].span,
            format!("impossible map size range: `min_props` ({lo}) > `max_props` ({hi})"),
        ));
    }

    out
}

fn lit_matches_ty(lit: &Lit, ty: &Ty, env: &Env) -> bool {
    match (lit, ty) {
        (Lit::Int(_), Ty::Int(_) | Ty::Float(_)) => true,
        (Lit::Float(_), Ty::Float(_)) => true,
        (Lit::Bool(_), Ty::Bool) => true,
        (Lit::Char(_), Ty::Char) => true,
        (Lit::Str(_), t) if is_string_ty(t, env) => true,
        (Lit::Unit, Ty::Unit) => true,
        _ => false,
    }
}

fn lit_to_json(lit: &Lit) -> String {
    match lit {
        Lit::Int(i) => i.to_string(),
        Lit::Float(bits) => format!("{}", f64::from_bits(*bits)),
        Lit::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Lit::Char(c) => format!("\"{c}\""),
        Lit::Str(s) => {
            let mut out = String::new();
            ebe_openapi::value::write_json_string(s, &mut out);
            out
        }
        Lit::Unit => "null".to_string(),
        _ => "null".to_string(),
    }
}

/// Check whether `ty` can be represented in OpenAPI 3.1 / JSON Schema.
pub fn schema_blocker(ty: &Ty, env: &Env, own_adts: &BTreeMap<DefId, AdtDef>) -> Option<String> {
    match ty {
        Ty::Int(_)
        | Ty::Float(_)
        | Ty::Bool
        | Ty::Char
        | Ty::Str
        | Ty::Unit
        | Ty::Param(_)
        | Ty::Error => None,
        Ty::Ptr(_) => Some("raw pointers cannot be represented in an OpenAPI schema".to_string()),
        Ty::FnPtr(..) => {
            Some("function pointers cannot be represented in an OpenAPI schema".to_string())
        }
        Ty::Dyn(_) => {
            Some("trait objects (`dyn`) cannot be represented in an OpenAPI schema".to_string())
        }
        Ty::Ref(inner, _) => schema_blocker(inner, env, own_adts),
        Ty::Array(elem, _) | Ty::Slice(elem, _) => schema_blocker(elem, env, own_adts),
        Ty::Never | Ty::Infer(_) | Ty::Proj(_) => None,
        Ty::Opaque(_) => {
            Some("an `impl Trait` type cannot be represented in an OpenAPI schema".to_string())
        }
        Ty::Adt(id, args) => {
            if env.closure_sig(ty).is_some() {
                return Some("closures cannot be represented in an OpenAPI schema".to_string());
            }
            if env.core_type("Map") == Some(*id) || env.core_type("SortedMap") == Some(*id) {
                if let Some(k) = args.first()
                    && !is_string_ty(k, env)
                    && !matches!(k, Ty::Param(_))
                {
                    return Some(
                        "OpenAPI object maps require string keys (`Map<String, V>`)".to_string(),
                    );
                }
                if let Some(v) = args.get(1) {
                    return schema_blocker(v, env, own_adts);
                }
                return None;
            }
            if env.core_type("String") == Some(*id)
                || env.core_type("Option") == Some(*id)
                || env.core_type("Vec") == Some(*id)
                || env.core_type("Set") == Some(*id)
                || env.core_type("SortedSet") == Some(*id)
                || env.core_type("Deque") == Some(*id)
                || env.core_type("Box") == Some(*id)
                || env.schema_type("Nullable") == Some(*id)
                || env.schema_type("Patch") == Some(*id)
                || env.core_package_type("core/json", "Value") == Some(*id)
            {
                for a in args {
                    if let Some(err) = schema_blocker(a, env, own_adts) {
                        return Some(err);
                    }
                }
                return None;
            }
            // Tuple1..Tuple8
            if (1..=8).any(|n| env.core_type(&format!("Tuple{n}")) == Some(*id)) {
                for a in args {
                    if let Some(err) = schema_blocker(a, env, own_adts) {
                        return Some(err);
                    }
                }
                return None;
            }
            if let Some(adt) = lookup_adt(env, own_adts, *id) {
                if !adt.reflect {
                    return Some(format!("`{}` is not marked `#[reflect]` or `schema`", adt.name));
                }
                for a in args {
                    if let Some(err) = schema_blocker(a, env, own_adts) {
                        return Some(err);
                    }
                }
                return None;
            }
            None
        }
    }
}

/// Validate a `schema struct`, `schema enum`, or `schema Name = Base` declaration.
pub fn check_schema_adt(
    adt: &AdtDef,
    span: Span,
    env: &Env,
    own_adts: &BTreeMap<DefId, AdtDef>,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(meta) = &adt.schema else { return };
    if !meta.is_schema {
        return;
    }
    match &adt.kind {
        AdtKind::Struct(fields) => {
            let mut seen_wire = BTreeSet::new();
            for f in fields {
                if let Some(reason) = schema_blocker(&f.ty, env, own_adts) {
                    diags.push(Diagnostic::error(
                        span,
                        format!("schema `{}` field `{}`: {reason}", adt.name, f.name),
                    ));
                }
                if !f.skip && !seen_wire.insert(f.wire_name.as_str()) {
                    diags.push(Diagnostic::error(
                        span,
                        format!(
                            "schema `{}` has duplicate wire property name `{}`",
                            adt.name, f.wire_name
                        ),
                    ));
                }
            }
        }
        AdtKind::Enum(variants) => {
            let mut seen_wire = BTreeSet::new();
            for v in variants {
                if !seen_wire.insert(v.wire_name.as_str()) {
                    diags.push(Diagnostic::error(
                        span,
                        format!(
                            "schema enum `{}` has duplicate wire variant name `{}`",
                            adt.name, v.wire_name
                        ),
                    ));
                }
                if let SchemaTagging::Internal { tag } = &meta.tagging {
                    if v.kind == VariantKind::Tuple {
                        diags.push(Diagnostic::error(
                            span,
                            format!(
                                "internally tagged `schema enum {} by \"{tag}\"` cannot have tuple \
                                 variant `{}`; use a record variant or `by \"{tag}\" content \"data\"`",
                                adt.name, v.name
                            ),
                        ));
                    }
                    for f in &v.fields {
                        if !f.skip && f.wire_name == *tag {
                            diags.push(Diagnostic::error(
                                span,
                                format!(
                                    "variant `{}::{}` has field `{}` colliding with discriminator tag `\"{tag}\"`",
                                    adt.name, v.name, f.name
                                ),
                            ));
                        }
                    }
                }
                for f in &v.fields {
                    if let Some(reason) = schema_blocker(&f.ty, env, own_adts) {
                        diags.push(Diagnostic::error(
                            span,
                            format!(
                                "schema enum `{}::{}` field `{}`: {reason}",
                                adt.name, v.name, f.name
                            ),
                        ));
                    }
                }
            }
        }
    }
}

fn is_scalar_param_ty(ty: &Ty, env: &Env, own_adts: &BTreeMap<DefId, AdtDef>) -> bool {
    let eff = unwrap_for_constraints(ty, env, own_adts);
    if matches!(eff, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char | Ty::Str | Ty::Error) {
        return true;
    }
    if is_string_ty(eff, env) {
        return true;
    }
    if let Ty::Adt(id, _) = eff
        && let Some(adt) = lookup_adt(env, own_adts, *id)
        && adt.is_plain_enum()
    {
        return true;
    }
    false
}

/// Resolve and validate an `api Name { ... }` contract declaration.
#[allow(clippy::too_many_arguments)]
pub fn check_and_build_api(
    def: &Def,
    decl: &ApiDecl,
    id: DefId,
    pkg_path: &str,
    resolver: &Resolver<'_>,
    env: &Env,
    own_adts: &BTreeMap<DefId, AdtDef>,
    diags: &mut Vec<Diagnostic>,
) -> ApiDef {
    let mut title = def.name.clone();
    let mut version = "0.1.0".to_string();
    let mut servers = Vec::new();
    for field in &decl.info {
        match field.name.as_str() {
            "title" => title = field.value.clone(),
            "version" => version = field.value.clone(),
            "server" => servers.push(field.value.clone()),
            other => diags.push(Diagnostic::error(
                field.span,
                format!("unknown `info` field `{other}`; expected `title`, `version`, or `server`"),
            )),
        }
    }

    let mut security_schemes = BTreeMap::new();
    for sec in &decl.securities {
        let parsed = match sec.kind.as_str() {
            "http" => {
                let scheme = sec
                    .options
                    .first()
                    .map(|(k, _)| k.clone())
                    .unwrap_or_else(|| "bearer".to_string());
                let bearer_format =
                    sec.options.iter().find(|(k, _)| k == "format").and_then(|(_, v)| v.clone());
                SecuritySchemeIr::Http { scheme, bearer_format, description: sec.doc.clone() }
            }
            "api_key" => {
                let (loc, wire) = sec
                    .options
                    .first()
                    .map(|(k, v)| {
                        let l = match k.as_str() {
                            "query" => ApiKeyLocation::Query,
                            "cookie" => ApiKeyLocation::Cookie,
                            _ => ApiKeyLocation::Header,
                        };
                        (l, v.clone().unwrap_or_else(|| "X-API-Key".to_string()))
                    })
                    .unwrap_or((ApiKeyLocation::Header, "X-API-Key".to_string()));
                SecuritySchemeIr::ApiKey { name: wire, location: loc, description: sec.doc.clone() }
            }
            other => {
                diags.push(Diagnostic::error(
                    sec.span,
                    format!("unknown security scheme kind `{other}`; expected `http` or `api_key`"),
                ));
                continue;
            }
        };
        if security_schemes.insert(sec.name.clone(), parsed).is_some() {
            diags.push(Diagnostic::error(
                sec.span,
                format!("security scheme `{}` is declared more than once", sec.name),
            ));
        }
    }

    let mut routes = Vec::new();
    let mut seen_op_ids = BTreeSet::new();
    let mut seen_routes = BTreeSet::new();
    let tparams: Vec<String> = Vec::new();
    let cx = crate::scope::TyCx::new(&tparams, None);

    for r in &decl.routes {
        let Some(method) = HttpMethod::from_upper(&r.method) else {
            diags.push(Diagnostic::error(
                r.method_span,
                format!(
                    "unknown HTTP method `{}`; expected GET, POST, PUT, PATCH, DELETE, HEAD, or OPTIONS",
                    r.method
                ),
            ));
            continue;
        };
        if !r.path.starts_with('/') {
            diags.push(Diagnostic::error(r.path_span, "API route path must start with `/`"));
        }
        if !seen_op_ids.insert(r.op_id.clone()) {
            diags.push(Diagnostic::error(
                r.op_span,
                format!("operation `{}` is declared more than once in `api {}`", r.op_id, def.name),
            ));
        }
        let norm_path = normalize_path_template(&r.path);
        if !seen_routes.insert((method, norm_path)) {
            diags.push(Diagnostic::error(
                r.path_span,
                format!("duplicate route `{} {}` in `api {}`", method.as_upper(), r.path, def.name),
            ));
        }

        for scheme in &r.auth {
            if !security_schemes.contains_key(scheme) {
                diags.push(Diagnostic::error(
                    r.span,
                    format!("`#[auth({scheme})]` references undeclared security scheme `{scheme}` in `api {}`", def.name),
                ));
            }
        }

        let path_vars: BTreeSet<String> = match path_template_params(&r.path) {
            Ok(list) => list.into_iter().map(|(n, _, _)| n).collect(),
            Err(msg) => {
                diags.push(Diagnostic::error(r.path_span, msg));
                BTreeSet::new()
            }
        };

        let mut declared_path_params = BTreeSet::new();
        let mut params = Vec::new();
        let mut body: Option<ApiBodyDef> = None;

        for p in &r.params {
            let ty = resolver.resolve_type(&p.ty, &cx, diags);
            let constraints = check_constraints(&ty, &p.constraints, env, own_adts, diags);
            let is_opt = matches!(&ty, Ty::Adt(id, _) if env.core_type("Option") == Some(*id));
            match p.kind.as_str() {
                "body" => {
                    if body.is_some() {
                        diags.push(Diagnostic::error(
                            p.span,
                            "an operation may declare at most one `body` parameter",
                        ));
                    }
                    if let Some(reason) = schema_blocker(&ty, env, own_adts) {
                        diags.push(Diagnostic::error(
                            p.span,
                            format!("request body type: {reason}"),
                        ));
                    }
                    body = Some(ApiBodyDef { ty, required: !is_opt, constraints, span: p.span });
                }
                "path" | "query" | "header" | "cookie" => {
                    let loc = match p.kind.as_str() {
                        "path" => ParamIn::Path,
                        "query" => ParamIn::Query,
                        "header" => ParamIn::Header,
                        _ => ParamIn::Cookie,
                    };
                    let wire_name = p.wire_name.clone().unwrap_or_else(|| p.name.clone());
                    if loc == ParamIn::Path {
                        if is_opt {
                            diags.push(Diagnostic::error(
                                p.span,
                                format!("path parameter `{}` cannot be `Option<..>`", p.name),
                            ));
                        }
                        if !path_vars.contains(&wire_name) {
                            diags.push(Diagnostic::error(
                                p.span,
                                format!(
                                    "path parameter `{wire_name}` does not appear in route `{}`",
                                    r.path
                                ),
                            ));
                        }
                        declared_path_params.insert(wire_name.clone());
                    }
                    if !is_scalar_param_ty(&ty, env, own_adts) {
                        diags.push(Diagnostic::error(
                            p.span,
                            format!(
                                "{} parameter `{}` must be a scalar, `String`, unit enum, or scalar `schema` newtype",
                                p.kind, p.name
                            ),
                        ));
                    }
                    params.push(ApiParamDef {
                        name: p.name.clone(),
                        wire_name,
                        location: loc,
                        ty,
                        required: loc == ParamIn::Path || !is_opt,
                        constraints,
                        span: p.span,
                    });
                }
                other => {
                    diags.push(Diagnostic::error(
                        p.span,
                        format!("unknown route parameter location `{other}`; expected `path`, `query`, `header`, `cookie`, or `body`"),
                    ));
                }
            }
        }

        for needed in &path_vars {
            if !declared_path_params.contains(needed) {
                diags.push(Diagnostic::error(
                    r.path_span,
                    format!("route `{}` has `{{{needed}}}` without a matching `path {needed}: ..` parameter", r.path),
                ));
            }
        }

        let mut responses = Vec::new();
        let mut seen_statuses = BTreeSet::new();
        if r.responses.is_empty() {
            diags.push(Diagnostic::error(
                r.span,
                format!("operation `{}` must declare at least one response status", r.op_id),
            ));
        }
        for resp in &r.responses {
            let status = if resp.status == "default" {
                ResponseStatus::Default
            } else if let Ok(code) = resp.status.parse::<u16>()
                && (100..=599).contains(&code)
            {
                ResponseStatus::Code(code)
            } else {
                diags.push(Diagnostic::error(
                    resp.status_span,
                    format!(
                        "invalid HTTP status `{}`; expected 100..599 or `default`",
                        resp.status
                    ),
                ));
                continue;
            };
            if !seen_statuses.insert(status) {
                diags.push(Diagnostic::error(
                    resp.status_span,
                    format!(
                        "duplicate response status `{}` in operation `{}`",
                        status.as_key(),
                        r.op_id
                    ),
                ));
                continue;
            }
            let ty = resolver.resolve_type(&resp.ty, &cx, diags);
            if status == ResponseStatus::Code(204) && !matches!(ty, Ty::Unit | Ty::Error) {
                diags.push(Diagnostic::error(
                    resp.span,
                    "HTTP `204 No Content` response must have unit type `()`",
                ));
            }
            if let Some(reason) = schema_blocker(&ty, env, own_adts) {
                diags.push(Diagnostic::error(
                    resp.span,
                    format!("response `{}` type: {reason}", status.as_key()),
                ));
            }
            responses.push(ApiResponseDef { status, ty, span: resp.span });
        }

        routes.push(ApiRouteDef {
            op_id: r.op_id.clone(),
            method,
            path: r.path.clone(),
            params,
            body,
            responses,
            auth: r.auth.clone(),
            doc: r.doc.clone(),
            deprecated: r.deprecated.clone(),
            span: r.span,
        });
    }

    ApiDef {
        id,
        name: def.name.clone(),
        package: pkg_path.to_string(),
        is_pub: def.is_pub,
        doc: def.doc.clone(),
        title,
        version,
        servers,
        security_schemes,
        routes,
        conforms_to: decl.conforms_to.clone(),
    }
}

/// Check `#[conforms_to(OtherApi)]` on `api` against another resolved `ApiDef`.
pub fn check_conforms_to(
    local_api: &ApiDef,
    span: Span,
    env: &Env,
    own_adts: &BTreeMap<DefId, AdtDef>,
    own_apis: &BTreeMap<DefId, ApiDef>,
    diags: &mut Vec<Diagnostic>,
) {
    let Some(target_name) = &local_api.conforms_to else { return };
    // Look up target ApiDef in own_apis or across loaded env packages (supporting `pkg::Api` or `Api`).
    let target_api: Option<&ApiDef> = if let Some((pkg, name)) = target_name.rsplit_once("::") {
        let pkg_slash = pkg.replace("::", "/");
        env.all_apis().into_iter().find(|a| {
            a.name == name
                && (a.package == pkg_slash
                    || a.package.ends_with(&format!("/{pkg_slash}"))
                    || a.package.starts_with(&format!("__openapi_{pkg_slash}_")))
        })
    } else {
        own_apis
            .values()
            .find(|a| a.name == *target_name)
            .or_else(|| env.all_apis().into_iter().find(|a| a.name == *target_name))
    };
    let Some(target) = target_api else {
        diags.push(Diagnostic::error(
            span,
            format!(
                "`#[conforms_to({target_name})]` could not find an `api` named `{target_name}`"
            ),
        ));
        return;
    };
    let contract_doc = export_api_doc_with_own(env, own_adts, target);
    let candidate_doc = export_api_doc_with_own(env, own_adts, local_api);
    let report = diff_docs(&contract_doc, &candidate_doc);
    for ch in report.breaking() {
        diags.push(Diagnostic::error(
            span,
            format!(
                "`api {}` does not conform to `{target_name}` at `{}`: {}",
                local_api.name, ch.path, ch.message
            ),
        ));
    }
}

// =============================================================================
// Canonical `Env -> ebe_openapi::OpenApiDoc` lowering
// =============================================================================

/// Export a resolved `ApiDef` into a complete OpenAPI 3.1.0 `OpenApiDoc`.
pub fn export_api_doc(env: &Env, api_id: DefId) -> Option<OpenApiDoc> {
    let api = env.api(api_id)?;
    let empty = BTreeMap::new();
    Some(export_api_doc_with_own(env, &empty, api))
}

pub fn export_api_doc_with_own(
    env: &Env,
    own_adts: &BTreeMap<DefId, AdtDef>,
    api: &ApiDef,
) -> OpenApiDoc {
    let mut cx = ExportCx { env, own_adts, schemas: BTreeMap::new(), visiting: BTreeSet::new() };
    let mut operations = Vec::new();
    for r in &api.routes {
        let params = r
            .params
            .iter()
            .map(|p| {
                let mut ty = cx.lower_ty(&p.ty);
                merge_constraints(&mut ty.constraints, &p.constraints);
                ParamIr {
                    name: p.name.clone(),
                    wire_name: p.wire_name.clone(),
                    location: p.location,
                    ty,
                    required: p.required,
                    doc: None,
                    deprecated: None,
                    span: p.span,
                }
            })
            .collect();
        let body = r.body.as_ref().map(|b| {
            let mut ty = cx.lower_ty(&b.ty);
            merge_constraints(&mut ty.constraints, &b.constraints);
            BodyIr {
                ty,
                content_type: "application/json".to_string(),
                required: b.required,
                doc: None,
                span: b.span,
            }
        });
        let responses = r
            .responses
            .iter()
            .map(|resp| ResponseIr {
                status: resp.status,
                ty: cx.lower_ty(&resp.ty),
                content_type: (!matches!(resp.ty, Ty::Unit))
                    .then(|| "application/json".to_string()),
                description: None,
                span: resp.span,
            })
            .collect();
        operations.push(OperationIr {
            id: r.op_id.clone(),
            method: r.method,
            path: r.path.clone(),
            doc: r.doc.clone(),
            deprecated: r.deprecated.clone(),
            auth: r.auth.clone(),
            params,
            body,
            responses,
            span: r.span,
        });
    }

    OpenApiDoc {
        openapi: "3.1.0".to_string(),
        info: ApiInfoIr {
            title: api.title.clone(),
            version: api.version.clone(),
            description: api.doc.clone(),
        },
        servers: api
            .servers
            .iter()
            .map(|url| ServerIr { url: url.clone(), description: None })
            .collect(),
        security_schemes: api.security_schemes.clone(),
        schemas: cx.schemas,
        operations,
    }
}

/// Export a single resolved Ebe type as a standalone JSON Schema 2020-12 root + `$defs`.
pub fn export_type_schema(env: &Env, ty: &Ty) -> (SchemaTypeIr, BTreeMap<String, NamedSchemaIr>) {
    let empty = BTreeMap::new();
    let mut cx =
        ExportCx { env, own_adts: &empty, schemas: BTreeMap::new(), visiting: BTreeSet::new() };
    let root = cx.lower_ty(ty);
    (root, cx.schemas)
}

struct ExportCx<'a> {
    env: &'a Env,
    own_adts: &'a BTreeMap<DefId, AdtDef>,
    schemas: BTreeMap<String, NamedSchemaIr>,
    visiting: BTreeSet<String>,
}

impl<'a> ExportCx<'a> {
    fn lower_ty(&mut self, ty: &Ty) -> SchemaTypeIr {
        match ty {
            Ty::Bool => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::Bool)),
            Ty::Int(i) => SchemaTypeIr::plain(SchemaKindIr::Scalar(match i {
                IntTy::I8 => ScalarKindIr::I8,
                IntTy::I16 => ScalarKindIr::I16,
                IntTy::I32 => ScalarKindIr::I32,
                IntTy::I64 => ScalarKindIr::I64,
                IntTy::Isize => ScalarKindIr::Isize,
                IntTy::U8 => ScalarKindIr::U8,
                IntTy::U16 => ScalarKindIr::U16,
                IntTy::U32 => ScalarKindIr::U32,
                IntTy::U64 => ScalarKindIr::U64,
                IntTy::Usize => ScalarKindIr::Usize,
            })),
            Ty::Float(FloatTy::F32) => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::F32)),
            Ty::Float(FloatTy::F64) => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::F64)),
            Ty::Char => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::Char)),
            Ty::Str => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::String)),
            Ty::Unit => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::Unit)),
            Ty::Ref(inner, _) => self.lower_ty(inner),
            Ty::Array(elem, n) => SchemaTypeIr::plain(SchemaKindIr::Array {
                items: Box::new(self.lower_ty(elem)),
                fixed_len: Some(*n),
            }),
            Ty::Slice(elem, _) => SchemaTypeIr::plain(SchemaKindIr::Array {
                items: Box::new(self.lower_ty(elem)),
                fixed_len: None,
            }),
            Ty::Adt(id, args) => {
                if self.env.core_type("String") == Some(*id) {
                    return SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::String));
                }
                if self.env.core_package_type("core/json", "Value") == Some(*id) {
                    return SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue));
                }
                if self.env.core_type("Box") == Some(*id)
                    && let Some(inner) = args.first()
                {
                    return self.lower_ty(inner);
                }
                if (self.env.core_type("Option") == Some(*id)
                    || self.env.schema_type("Nullable") == Some(*id)
                    || self.env.schema_type("Patch") == Some(*id))
                    && let Some(inner) = args.first()
                {
                    let mut lowered = self.lower_ty(inner);
                    lowered.nullable = true;
                    return lowered;
                }
                if (self.env.core_type("Vec") == Some(*id)
                    || self.env.core_type("Deque") == Some(*id))
                    && let Some(elem) = args.first()
                {
                    return SchemaTypeIr::plain(SchemaKindIr::Array {
                        items: Box::new(self.lower_ty(elem)),
                        fixed_len: None,
                    });
                }
                if (self.env.core_type("Set") == Some(*id)
                    || self.env.core_type("SortedSet") == Some(*id))
                    && let Some(elem) = args.first()
                {
                    let mut st = SchemaTypeIr::plain(SchemaKindIr::Array {
                        items: Box::new(self.lower_ty(elem)),
                        fixed_len: None,
                    });
                    st.constraints.unique_items = true;
                    return st;
                }
                if (self.env.core_type("Map") == Some(*id)
                    || self.env.core_type("SortedMap") == Some(*id))
                    && let Some(val) = args.get(1)
                {
                    return SchemaTypeIr::plain(SchemaKindIr::Map {
                        values: Box::new(self.lower_ty(val)),
                    });
                }
                if (1..=8).any(|n| self.env.core_type(&format!("Tuple{n}")) == Some(*id)) {
                    let items = args.iter().map(|a| self.lower_ty(a)).collect();
                    return SchemaTypeIr::plain(SchemaKindIr::Tuple { items });
                }

                let Some(adt) = lookup_adt(self.env, self.own_adts, *id) else {
                    return SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue));
                };
                let comp_name = component_name(adt, args, self.env);
                // a tuple struct is written as its value, or as a tuple of its values
                if adt.tuple {
                    if !self.visiting.insert(comp_name.clone()) {
                        return SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue));
                    }
                    let mut items: Vec<SchemaTypeIr> = adt
                        .struct_fields()
                        .iter()
                        .map(|f| self.lower_ty(&f.ty.subst(args)))
                        .collect();
                    self.visiting.remove(&comp_name);
                    return match items.pop() {
                        Some(only) if items.is_empty() => only,
                        last => {
                            items.extend(last);
                            SchemaTypeIr::plain(SchemaKindIr::Tuple { items })
                        }
                    };
                }
                if self.visiting.contains(&comp_name) {
                    return SchemaTypeIr::plain(SchemaKindIr::Ref { name: comp_name, boxed: true });
                }
                if !self.schemas.contains_key(&comp_name) {
                    self.visiting.insert(comp_name.clone());
                    let named = self.lower_named_adt(adt, args, &comp_name);
                    self.visiting.remove(&comp_name);
                    self.schemas.insert(comp_name.clone(), named);
                }
                SchemaTypeIr::plain(SchemaKindIr::Ref { name: comp_name, boxed: false })
            }
            _ => SchemaTypeIr::plain(SchemaKindIr::Scalar(ScalarKindIr::JsonValue)),
        }
    }

    fn lower_named_adt(&mut self, adt: &AdtDef, args: &[Ty], comp_name: &str) -> NamedSchemaIr {
        let meta = adt.schema.clone().unwrap_or_default();
        if meta.is_newtype
            && let Some(inner_ty) = adt.schema_newtype_inner()
        {
            let inner = self.lower_ty(&inner_ty.subst(args));
            return NamedSchemaIr {
                name: comp_name.to_string(),
                doc: adt.doc.clone(),
                deprecated: None,
                span: (0, 0),
                kind: SchemaKindIr::Newtype { inner: Box::new(inner) },
                constraints: meta.constraints,
            };
        }

        let kind = match &adt.kind {
            AdtKind::Struct(fields) => {
                let lowered_fields = fields.iter().map(|f| self.lower_field(f, args)).collect();
                SchemaKindIr::Object {
                    fields: lowered_fields,
                    additional_properties: if meta.strict {
                        AdditionalPropsIr::Deny
                    } else {
                        AdditionalPropsIr::AllowAny
                    },
                    rename_all: meta.rename_all,
                }
            }
            AdtKind::Enum(variants) => {
                let tagging = match meta.tagging {
                    SchemaTagging::External => EnumTaggingIr::External,
                    SchemaTagging::Internal { tag } => EnumTaggingIr::Internal { tag },
                    SchemaTagging::Adjacent { tag, content } => {
                        EnumTaggingIr::Adjacent { tag, content }
                    }
                    SchemaTagging::Untagged => EnumTaggingIr::Untagged,
                };
                let lowered_variants = variants
                    .iter()
                    .map(|v| {
                        let payload = match v.kind {
                            VariantKind::Unit => VariantPayloadIr::Unit,
                            VariantKind::Tuple => VariantPayloadIr::Tuple(
                                v.fields.iter().map(|f| self.lower_ty(&f.ty.subst(args))).collect(),
                            ),
                            VariantKind::Record => VariantPayloadIr::Record(
                                v.fields.iter().map(|f| self.lower_field(f, args)).collect(),
                            ),
                        };
                        VariantIr {
                            name: v.name.clone(),
                            wire_name: if v.wire_name.is_empty() {
                                v.name.clone()
                            } else {
                                v.wire_name.clone()
                            },
                            payload,
                            doc: v.doc.clone(),
                            deprecated: v.deprecated.clone(),
                            span: (0, 0),
                        }
                    })
                    .collect();
                SchemaKindIr::Enum {
                    tagging,
                    variants: lowered_variants,
                    rename_all: meta.rename_all,
                }
            }
        };

        NamedSchemaIr {
            name: comp_name.to_string(),
            doc: adt.doc.clone(),
            deprecated: None,
            span: (0, 0),
            kind,
            constraints: meta.constraints,
        }
    }

    fn lower_field(&mut self, f: &FieldDef, args: &[Ty]) -> FieldIr {
        let resolved = f.ty.subst(args);
        let (presence, inner_ty) = match &resolved {
            Ty::Adt(id, targs)
                if self.env.core_type("Option") == Some(*id) && !targs.is_empty() =>
            {
                (PresenceIr::Optional, &targs[0])
            }
            Ty::Adt(id, targs)
                if self.env.schema_type("Nullable") == Some(*id) && !targs.is_empty() =>
            {
                (PresenceIr::RequiredNullable, &targs[0])
            }
            Ty::Adt(id, targs)
                if self.env.schema_type("Patch") == Some(*id) && !targs.is_empty() =>
            {
                (PresenceIr::Patch, &targs[0])
            }
            other => (PresenceIr::Required, other),
        };
        let mut ty = self.lower_ty(inner_ty);
        merge_constraints(&mut ty.constraints, &f.constraints);
        FieldIr {
            name: f.name.clone(),
            wire_name: if f.wire_name.is_empty() { f.name.clone() } else { f.wire_name.clone() },
            ty,
            presence,
            doc: f.doc.clone(),
            deprecated: f.deprecated.clone(),
            read_only: f.read_only,
            write_only: f.write_only,
            flatten: f.flatten,
            skip: f.skip,
            default_json: f.constraints.default_json.clone(),
            alias: f.alias.clone(),
            span: (0, 0),
        }
    }
}

fn component_name(adt: &AdtDef, args: &[Ty], env: &Env) -> String {
    if args.is_empty() {
        return adt.name.clone();
    }
    let suffix: Vec<String> =
        args.iter().map(|a| ebe_openapi::parse::to_pascal_ident(&env.display(a, &[]))).collect();
    format!("{}_{}", adt.name, suffix.join("_"))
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
    if src.read_only {
        dst.read_only = true;
    }
    if src.write_only {
        dst.write_only = true;
    }
    if src.default_json.is_some() {
        dst.default_json = src.default_json.clone();
    }
    if src.example_json.is_some() {
        dst.example_json = src.example_json.clone();
    }
}
