//! Structural OpenAPI 3.1 compatibility & breaking-change diffing.
//!
//! Uses variance-aware rules:
//! - Inputs (request params/bodies) are **contravariant**: tightening constraints or adding
//!   required fields is breaking; loosening or adding optional fields is compatible.
//! - Outputs (responses) are **covariant**: widening types, removing fields, or adding
//!   undocumented status codes is breaking; adding fields or tightening constraints is compatible.

use std::collections::BTreeMap;

use crate::ir::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Breaking,
    Compatible,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffReport {
    pub changes: Vec<Change>,
}

impl DiffReport {
    pub fn has_breaking(&self) -> bool {
        self.changes.iter().any(|c| c.kind == ChangeKind::Breaking)
    }

    pub fn breaking(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| c.kind == ChangeKind::Breaking)
    }

    fn push(&mut self, kind: ChangeKind, path: impl Into<String>, message: impl Into<String>) {
        self.changes.push(Change { kind, path: path.into(), message: message.into() });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Position {
    Input,
    Output,
}

/// Compare an `old` (baseline/contract) OpenAPI document against a `new` (candidate) document.
pub fn diff_docs(old: &OpenApiDoc, new: &OpenApiDoc) -> DiffReport {
    let mut report = DiffReport::default();

    let old_ops: BTreeMap<(HttpMethod, String), &OperationIr> =
        old.operations.iter().map(|o| ((o.method, normalize_path_template(&o.path)), o)).collect();
    let new_ops: BTreeMap<(HttpMethod, String), &OperationIr> =
        new.operations.iter().map(|o| ((o.method, normalize_path_template(&o.path)), o)).collect();

    for ((method, norm_path), old_op) in &old_ops {
        let op_label = format!("{} {}", method.as_upper(), old_op.path);
        let Some(new_op) = new_ops.get(&(*method, norm_path.clone())) else {
            report.push(ChangeKind::Breaking, &op_label, "operation was removed");
            continue;
        };
        diff_operation(old, new, old_op, new_op, &op_label, &mut report);
    }

    for ((method, norm_path), new_op) in &new_ops {
        if !old_ops.contains_key(&(*method, norm_path.clone())) {
            let op_label = format!("{} {}", method.as_upper(), new_op.path);
            report.push(ChangeKind::Compatible, op_label, "operation was added");
        }
    }

    // If neither document has operations (pure schema-only comparison), compare component schemas directly.
    if old.operations.is_empty() && new.operations.is_empty() {
        for (name, old_s) in &old.schemas {
            let Some(new_s) = new.schemas.get(name) else {
                report.push(
                    ChangeKind::Breaking,
                    format!("components.schemas.{name}"),
                    "schema was removed",
                );
                continue;
            };
            diff_schema_kind(
                old,
                new,
                &old_s.kind,
                &new_s.kind,
                Position::Output,
                &format!("components.schemas.{name}"),
                &mut report,
                0,
            );
            diff_constraints(
                &old_s.constraints,
                &new_s.constraints,
                Position::Output,
                &format!("components.schemas.{name}"),
                &mut report,
            );
        }
    }

    report
}

fn diff_operation(
    old_doc: &OpenApiDoc,
    new_doc: &OpenApiDoc,
    old_op: &OperationIr,
    new_op: &OperationIr,
    base: &str,
    report: &mut DiffReport,
) {
    // Parameters (Input / contravariant)
    let old_params: BTreeMap<(ParamIn, &str), &ParamIr> =
        old_op.params.iter().map(|p| ((p.location, p.wire_name.as_str()), p)).collect();
    let new_params: BTreeMap<(ParamIn, &str), &ParamIr> =
        new_op.params.iter().map(|p| ((p.location, p.wire_name.as_str()), p)).collect();

    for ((loc, name), old_p) in &old_params {
        let ppath = format!("{base} param {}:{}", loc.as_str(), name);
        let Some(new_p) = new_params.get(&(*loc, *name)) else {
            report.push(ChangeKind::Breaking, &ppath, "parameter was removed");
            continue;
        };
        if !old_p.required && new_p.required {
            report.push(ChangeKind::Breaking, &ppath, "optional parameter became required");
        }
        diff_schema_type(
            old_doc,
            new_doc,
            &old_p.ty,
            &new_p.ty,
            Position::Input,
            &ppath,
            report,
            0,
        );
    }
    for ((loc, name), new_p) in &new_params {
        if !old_params.contains_key(&(*loc, *name)) {
            let ppath = format!("{base} param {}:{}", loc.as_str(), name);
            if new_p.required {
                report.push(ChangeKind::Breaking, ppath, "new required parameter was added");
            } else {
                report.push(ChangeKind::Compatible, ppath, "new optional parameter was added");
            }
        }
    }

    // Request body (Input / contravariant)
    match (&old_op.body, &new_op.body) {
        (Some(ob), Some(nb)) => {
            if !ob.required && nb.required {
                report.push(
                    ChangeKind::Breaking,
                    format!("{base} body"),
                    "request body became required",
                );
            }
            diff_schema_type(
                old_doc,
                new_doc,
                &ob.ty,
                &nb.ty,
                Position::Input,
                &format!("{base} body"),
                report,
                0,
            );
        }
        (None, Some(nb)) if nb.required => {
            report.push(
                ChangeKind::Breaking,
                format!("{base} body"),
                "required request body was added",
            );
        }
        (Some(_), None) => {
            report.push(ChangeKind::Breaking, format!("{base} body"), "request body was removed");
        }
        _ => {}
    }

    // Responses (Output / covariant)
    let old_resps: BTreeMap<ResponseStatus, &ResponseIr> =
        old_op.responses.iter().map(|r| (r.status, r)).collect();
    let new_resps: BTreeMap<ResponseStatus, &ResponseIr> =
        new_op.responses.iter().map(|r| (r.status, r)).collect();

    for (status, old_r) in &old_resps {
        let rpath = format!("{base} response {}", status.as_key());
        let Some(new_r) = new_resps.get(status) else {
            report.push(ChangeKind::Breaking, &rpath, "response status was removed");
            continue;
        };
        diff_schema_type(
            old_doc,
            new_doc,
            &old_r.ty,
            &new_r.ty,
            Position::Output,
            &rpath,
            report,
            0,
        );
    }
    for status in new_resps.keys() {
        if !old_resps.contains_key(status) {
            report.push(
                ChangeKind::Breaking,
                format!("{base} response {}", status.as_key()),
                "new response status code added (clients may not handle it)",
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn diff_schema_type(
    old_doc: &OpenApiDoc,
    new_doc: &OpenApiDoc,
    old_ty: &SchemaTypeIr,
    new_ty: &SchemaTypeIr,
    pos: Position,
    path: &str,
    report: &mut DiffReport,
    depth: usize,
) {
    if depth > 24 {
        return;
    }
    if old_ty.nullable != new_ty.nullable {
        match (pos, old_ty.nullable, new_ty.nullable) {
            (Position::Input, true, false) => {
                report.push(ChangeKind::Breaking, path, "input is no longer nullable");
            }
            (Position::Output, false, true) => {
                report.push(ChangeKind::Breaking, path, "output became nullable");
            }
            _ => {
                report.push(ChangeKind::Compatible, path, "nullability changed compatibly");
            }
        }
    }
    diff_schema_kind(old_doc, new_doc, &old_ty.kind, &new_ty.kind, pos, path, report, depth + 1);
    diff_constraints(&old_ty.constraints, &new_ty.constraints, pos, path, report);
}

fn resolve_kind<'a>(
    doc: &'a OpenApiDoc,
    kind: &'a SchemaKindIr,
) -> (&'a SchemaKindIr, Option<&'a ConstraintIr>) {
    match kind {
        SchemaKindIr::Ref { name, .. } => match doc.schemas.get(name) {
            Some(s) => match &s.kind {
                SchemaKindIr::Newtype { inner } => (&inner.kind, Some(&s.constraints)),
                other => (other, Some(&s.constraints)),
            },
            None => (kind, None),
        },
        SchemaKindIr::Newtype { inner } => (&inner.kind, Some(&inner.constraints)),
        other => (other, None),
    }
}

#[allow(clippy::too_many_arguments)]
fn diff_schema_kind(
    old_doc: &OpenApiDoc,
    new_doc: &OpenApiDoc,
    old_kind: &SchemaKindIr,
    new_kind: &SchemaKindIr,
    pos: Position,
    path: &str,
    report: &mut DiffReport,
    depth: usize,
) {
    if depth > 24 {
        return;
    }
    let (ok, oc) = resolve_kind(old_doc, old_kind);
    let (nk, nc) = resolve_kind(new_doc, new_kind);
    if let (Some(c1), Some(c2)) = (oc, nc) {
        diff_constraints(c1, c2, pos, path, report);
    }

    match (ok, nk) {
        (SchemaKindIr::Scalar(a), SchemaKindIr::Scalar(b)) => {
            if a != b {
                report.push(
                    ChangeKind::Breaking,
                    path,
                    format!(
                        "scalar type changed from `{}` to `{}`",
                        a.ebe_type_name(),
                        b.ebe_type_name()
                    ),
                );
            }
        }
        (SchemaKindIr::Array { items: a, .. }, SchemaKindIr::Array { items: b, .. }) => {
            diff_schema_type(old_doc, new_doc, a, b, pos, &format!("{path}[]"), report, depth + 1);
        }
        (SchemaKindIr::Map { values: a }, SchemaKindIr::Map { values: b }) => {
            diff_schema_type(old_doc, new_doc, a, b, pos, &format!("{path}.*"), report, depth + 1);
        }
        (
            SchemaKindIr::Object { fields: of, additional_properties: oa, .. },
            SchemaKindIr::Object { fields: nf, additional_properties: na, .. },
        ) => {
            if pos == Position::Input
                && !matches!(oa, AdditionalPropsIr::Deny)
                && matches!(na, AdditionalPropsIr::Deny)
            {
                report.push(
                    ChangeKind::Breaking,
                    path,
                    "input object became strict (`additionalProperties: false`)",
                );
            }
            let old_map: BTreeMap<&str, &FieldIr> =
                of.iter().map(|f| (f.wire_name.as_str(), f)).collect();
            let new_map: BTreeMap<&str, &FieldIr> =
                nf.iter().map(|f| (f.wire_name.as_str(), f)).collect();
            for (name, old_f) in &old_map {
                let fpath = format!("{path}.{name}");
                let Some(new_f) = new_map.get(name) else {
                    if pos == Position::Output
                        && matches!(
                            old_f.presence,
                            PresenceIr::Required | PresenceIr::RequiredNullable
                        )
                    {
                        report.push(
                            ChangeKind::Breaking,
                            &fpath,
                            "required response property was removed",
                        );
                    } else if pos == Position::Input && matches!(na, AdditionalPropsIr::Deny) {
                        report.push(
                            ChangeKind::Breaking,
                            &fpath,
                            "input property removed on strict object",
                        );
                    }
                    continue;
                };
                if pos == Position::Input
                    && matches!(old_f.presence, PresenceIr::Optional | PresenceIr::Patch)
                    && matches!(new_f.presence, PresenceIr::Required | PresenceIr::RequiredNullable)
                {
                    report.push(
                        ChangeKind::Breaking,
                        &fpath,
                        "optional input property became required",
                    );
                }
                if pos == Position::Output
                    && matches!(old_f.presence, PresenceIr::Required)
                    && matches!(
                        new_f.presence,
                        PresenceIr::Optional | PresenceIr::RequiredNullable | PresenceIr::Patch
                    )
                {
                    report.push(
                        ChangeKind::Breaking,
                        &fpath,
                        "required output property became optional or nullable",
                    );
                }
                diff_schema_type(
                    old_doc,
                    new_doc,
                    &old_f.ty,
                    &new_f.ty,
                    pos,
                    &fpath,
                    report,
                    depth + 1,
                );
            }
            for (name, new_f) in &new_map {
                if !old_map.contains_key(name) {
                    let fpath = format!("{path}.{name}");
                    if pos == Position::Input
                        && matches!(
                            new_f.presence,
                            PresenceIr::Required | PresenceIr::RequiredNullable
                        )
                        && new_f.default_json.is_none()
                    {
                        report.push(
                            ChangeKind::Breaking,
                            fpath,
                            "new required input property was added",
                        );
                    } else {
                        report.push(ChangeKind::Compatible, fpath, "new property was added");
                    }
                }
            }
        }
        (
            SchemaKindIr::Enum { tagging: ot, variants: ov, .. },
            SchemaKindIr::Enum { tagging: nt, variants: nv, .. },
        ) => {
            if ot != nt {
                report.push(ChangeKind::Breaking, path, "enum tagging representation changed");
            }
            let old_v: BTreeMap<&str, &VariantIr> =
                ov.iter().map(|v| (v.wire_name.as_str(), v)).collect();
            let new_v: BTreeMap<&str, &VariantIr> =
                nv.iter().map(|v| (v.wire_name.as_str(), v)).collect();
            for name in old_v.keys() {
                if !new_v.contains_key(name) && pos == Position::Input {
                    report.push(
                        ChangeKind::Breaking,
                        format!("{path}::{name}"),
                        "input enum variant was removed",
                    );
                }
            }
            for name in new_v.keys() {
                if !old_v.contains_key(name) && pos == Position::Output {
                    report.push(
                        ChangeKind::Breaking,
                        format!("{path}::{name}"),
                        "output enum variant was added",
                    );
                }
            }
        }
        _ => {
            report.push(ChangeKind::Breaking, path, "schema kind changed incompatibly");
        }
    }
}

fn diff_constraints(
    old: &ConstraintIr,
    new: &ConstraintIr,
    pos: Position,
    path: &str,
    report: &mut DiffReport,
) {
    let check_tighter = |tighter: bool, msg: &str, report: &mut DiffReport| {
        if tighter && pos == Position::Input {
            report.push(ChangeKind::Breaking, path, msg);
        }
    };
    let check_looser = |looser: bool, msg: &str, report: &mut DiffReport| {
        if looser && pos == Position::Output {
            report.push(ChangeKind::Breaking, path, msg);
        }
    };

    if let (Some(a), Some(b)) = (old.min, new.min) {
        let av = a.value.as_f64();
        let bv = b.value.as_f64();
        check_tighter(
            bv > av || (bv == av && !a.exclusive && b.exclusive),
            "input `min` constraint tightened",
            report,
        );
        check_looser(
            bv < av || (bv == av && a.exclusive && !b.exclusive),
            "output `min` constraint loosened",
            report,
        );
    } else if old.min.is_none() && new.min.is_some() {
        check_tighter(true, "input `min` constraint added", report);
    }

    if let (Some(a), Some(b)) = (old.max, new.max) {
        let av = a.value.as_f64();
        let bv = b.value.as_f64();
        check_tighter(
            bv < av || (bv == av && !a.exclusive && b.exclusive),
            "input `max` constraint tightened",
            report,
        );
        check_looser(
            bv > av || (bv == av && a.exclusive && !b.exclusive),
            "output `max` constraint loosened",
            report,
        );
    } else if old.max.is_none() && new.max.is_some() {
        check_tighter(true, "input `max` constraint added", report);
    }

    if let (Some(a), Some(b)) = (old.min_len, new.min_len) {
        check_tighter(b > a, "input `min_len` tightened", report);
        check_looser(b < a, "output `min_len` loosened", report);
    } else if old.min_len.is_none() && new.min_len.is_some() {
        check_tighter(true, "input `min_len` added", report);
    }

    if let (Some(a), Some(b)) = (old.max_len, new.max_len) {
        check_tighter(b < a, "input `max_len` tightened", report);
        check_looser(b > a, "output `max_len` loosened", report);
    } else if old.max_len.is_none() && new.max_len.is_some() {
        check_tighter(true, "input `max_len` added", report);
    }

    if old.pattern != new.pattern && new.pattern.is_some() && pos == Position::Input {
        report.push(ChangeKind::Breaking, path, "input `pattern` constraint changed");
    }
    if old.format != new.format && new.format.is_some() && pos == Position::Input {
        report.push(ChangeKind::Breaking, path, "input `format` constraint changed");
    }
}
