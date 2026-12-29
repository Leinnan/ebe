//! What a hover says about how a type lies in memory: the declaration with a comment per
//! field, and a line or two under it.
//!
//! The text is plain and the same every time, one fact per line, so that a program reading
//! the hover (an agent asking the language server) finds the numbers where a person does.

use ebe_engine::inspect_layout::Describer;
use ebe_inspect_model::layout::{FieldLayout, LayoutState, TypeLayout, bytes};
use ebe_sema::scope::{AdtDef, AdtKind, Env};
use ebe_sema::ty::{DefId, Ty};
use ebe_sema::{IdeRef, Symbol};

/// Comments start in one column, at most this far right; a longer line has its comment
/// two spaces after its end.
const COMMENT_COLUMN: usize = 44;

/// Lines of code with a comment each (either may be empty), the comments in one column.
fn with_comments(lines: &[(String, String)]) -> String {
    let column = lines
        .iter()
        .filter(|(_, comment)| !comment.is_empty())
        .map(|(code, _)| code.chars().count() + 2)
        .filter(|width| *width <= COMMENT_COLUMN)
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for (i, (code, comment)) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(code);
        if !comment.is_empty() {
            let width = code.chars().count();
            let gap = if width + 2 > column { 2 } else { column - width };
            out.push_str(&" ".repeat(gap));
            out.push_str("// ");
            out.push_str(comment);
        }
    }
    out
}

fn padding_line(size: u64) -> (String, String) {
    let unit = if size == 1 { "byte" } else { "bytes" };
    (String::new(), format!("{size} {unit} padding"))
}

fn place(field: &FieldLayout) -> String {
    format!("offset {}, size {}", field.offset, bytes(field.size))
}

/// The declaration of a struct or enum as a hover shows it. `header` is `struct Name<T>`
/// and `variants` the code of each variant of an enum, as the declaration without layout
/// writes it. With a layout that is not known the declaration has no comments.
pub(crate) fn declaration(header: &str, variants: &[String], layout: &TypeLayout) -> String {
    let known = layout.is_known();
    let mut lines: Vec<(String, String)> = Vec::new();
    let summary = if known {
        format!("size {}, align {}", bytes(layout.size), layout.align)
    } else {
        String::new()
    };
    if variants.is_empty() && layout.variants.is_empty() {
        if layout.fields.is_empty() {
            return with_comments(&[(format!("{header} {{}}"), summary)]);
        }
        lines.push((format!("{header} {{"), summary));
        for field in &layout.fields {
            let comment = if known { place(field) } else { String::new() };
            lines.push((format!("    {}: {},", field.name, field.ty), comment));
            if known && field.padding_after > 0 {
                lines.push(padding_line(field.padding_after));
            }
        }
    } else {
        lines.push((format!("{header} {{"), summary));
        if known && let Some(tag) = &layout.tag {
            lines.push((String::new(), format!("tag: offset {}, size {}", tag.offset, tag.size)));
        }
        for (i, code) in variants.iter().enumerate() {
            let comment = match layout.variants.get(i) {
                Some(variant) if known && !variant.fields.is_empty() => {
                    let offsets: Vec<String> =
                        variant.fields.iter().map(|f| f.offset.to_string()).collect();
                    let what = if offsets.len() == 1 { "field" } else { "fields" };
                    format!("{what} at {}; uses {} bytes", offsets.join(", "), variant.size)
                }
                _ => String::new(),
            };
            lines.push((format!("    {code},"), comment));
        }
    }
    lines.push(("}".to_string(), String::new()));
    with_comments(&lines)
}

/// `size 24, align 8`, for a value of a type whose layout is known.
pub(crate) fn size_comment(env: &Env, ty: &Ty, generics: &[String]) -> Option<String> {
    let layout = Describer::new(env).describe(ty, generics, &[]);
    layout.is_known().then(|| format!("size {}, align {}", bytes(layout.size), layout.align))
}

/// The type a field belongs to where a reference to it is written: what is before the `.`,
/// or the struct literal the field is given in.
fn field_owner(types: &[(ebe_engine::Span, Ty)], text: &str, r: &IdeRef, adt: DefId) -> Option<Ty> {
    let owner_of = |ty: &Ty| {
        let mut ty = ty;
        while let Ty::Ref(inner, _) | Ty::Ptr(inner) = ty {
            ty = inner;
        }
        matches!(ty, Ty::Adt(id, _) if *id == adt).then(|| ty.clone())
    };
    // `receiver . field`: the expression that ends where the dot is
    let before = text.get(..r.span.0 as usize)?.trim_end();
    if let Some(receiver) = before.strip_suffix('.') {
        let end = receiver.trim_end().len() as u32;
        let found = types.iter().filter(|(span, _)| span.1 == end).min_by_key(|(span, _)| span.0);
        if let Some(owner) = found.and_then(|(_, ty)| owner_of(ty)) {
            return Some(owner);
        }
    }
    let around = types
        .iter()
        .filter(|(span, _)| span.0 <= r.span.0 && r.span.1 <= span.1)
        .min_by_key(|(span, _)| span.1 - span.0);
    around.and_then(|(_, ty)| owner_of(ty))
}

/// `offset 8, size 8, align 8` for a field, where it is declared or used. The offset is
/// left out where the type around it has no layout yet (a generic type's own declaration).
pub(crate) fn field_comment(
    env: &Env,
    types: &[(ebe_engine::Span, Ty)],
    text: &str,
    r: &IdeRef,
    generics: &[String],
) -> Option<String> {
    let Symbol::Field(adt, variant, index) = r.symbol else { return None };
    let def: &AdtDef = env.adt(adt)?;
    let mut describer = Describer::new(env);
    let owner = if r.decl { None } else { field_owner(types, text, r, adt) };
    let layout = match &owner {
        Some(owner) => describer.describe(owner, generics, &[]),
        None => describer.definition(adt)?,
    };
    if layout.is_known() {
        let fields = match (&def.kind, variant) {
            (AdtKind::Struct(_), _) => &layout.fields,
            (AdtKind::Enum(_), Some(v)) => &layout.variants.get(v as usize)?.fields,
            (AdtKind::Enum(_), None) => return None,
        };
        let field = fields.get(index as usize)?;
        return Some(format!("{}, align {}", place(field), field.align));
    }
    // the field's own size, when that much is known
    let field = def.fields(variant).get(index as usize)?;
    let (ty, names) = match &owner {
        Some(Ty::Adt(_, targs)) => (field.ty.subst(targs), generics),
        _ => (field.ty.clone(), def.generics.as_slice()),
    };
    size_comment(env, &ty, names)
}

/// `fields at 4, 8; uses 18 of 24 bytes` for a variant of an enum whose layout is known.
pub(crate) fn variant_comment(env: &Env, adt: DefId, index: u32) -> Option<String> {
    let layout = Describer::new(env).definition(adt)?;
    if layout.status != LayoutState::Known {
        return None;
    }
    let variant = layout.variants.get(index as usize)?;
    let offsets: Vec<String> = variant.fields.iter().map(|f| f.offset.to_string()).collect();
    Some(match offsets.len() {
        0 => format!("uses {} of {} bytes", variant.size, layout.size),
        1 => format!("field at {}; uses {} of {} bytes", offsets[0], variant.size, layout.size),
        _ => format!(
            "fields at {}; uses {} of {} bytes",
            offsets.join(", "),
            variant.size,
            layout.size
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_line_up_and_long_lines_keep_theirs_close() {
        let lines = [
            ("struct A {".to_string(), "size 8".to_string()),
            ("    a: u8,".to_string(), "offset 0".to_string()),
            (String::new(), "3 bytes padding".to_string()),
            (format!("    b: {},", "X".repeat(60)), "offset 4".to_string()),
            ("}".to_string(), String::new()),
        ];
        let text = with_comments(&lines);
        let expected = format!(
            "struct A {{  // size 8\n    a: u8,  // offset 0\n            // 3 bytes padding\n    b: {},  // offset 4\n}}",
            "X".repeat(60)
        );
        assert_eq!(text, expected);
    }
}
