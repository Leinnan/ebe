//! `ebe inspect layout` as text: a type field by field with its holes, or a list of types.

use ebe_inspect_model::layout::{CACHE_LINE, FieldLayout, LayoutKind, TypeLayout};

fn row(out: &mut String, offset: u64, size: u64, align: Option<u64>, what: &str) {
    let align = align.map_or(String::new(), |a| a.to_string());
    out.push_str(&format!("  {offset:>6}  {size:>6}  {align:>5}  {what}\n"));
}

/// The rows of some fields, with their holes. A struct larger than a cache line gets a
/// mark where each new line starts, and a field that lies across one says so.
fn field_rows(out: &mut String, fields: &[FieldLayout], indent: &str, lines: bool) {
    let mut line = 0;
    for field in fields {
        let starts_in = field.offset / CACHE_LINE;
        if lines && starts_in > line {
            line = starts_in;
            out.push_str(&format!(
                "  ------  cache line {} starts at {}\n",
                line + 1,
                line * CACHE_LINE
            ));
        }
        let ends_in = (field.offset + field.size).saturating_sub(1) / CACHE_LINE;
        let crosses = lines && field.size > 0 && field.size <= CACHE_LINE && ends_in > starts_in;
        let note = if crosses {
            format!("  (crosses into cache line {})", ends_in + 1)
        } else {
            String::new()
        };
        row(
            out,
            field.offset,
            field.size,
            Some(field.align),
            &format!("{indent}{}: {}{note}", field.name, field.ty),
        );
        if field.padding_after > 0 {
            row(
                out,
                field.offset + field.size,
                field.padding_after,
                None,
                &format!("{indent}(padding)"),
            );
        }
    }
}

/// One type in full.
pub fn format_layout(layout: &TypeLayout) -> String {
    let keyword = match layout.kind {
        LayoutKind::Struct => "struct ",
        LayoutKind::Enum => "enum ",
        _ => "",
    };
    let mut out = format!("{keyword}{}", layout.name);
    if let Some(path) = &layout.path {
        out.push_str(&format!("  {path}"));
    }
    if let (Some(file), Some(line)) = (&layout.file, layout.line) {
        out.push_str(&format!("  ({file}:{line})"));
    }
    out.push('\n');
    if layout.is_known() && (!layout.fields.is_empty() || !layout.variants.is_empty()) {
        out.push_str("  offset    size  align  field\n");
        field_rows(&mut out, &layout.fields, "", layout.size > CACHE_LINE);
        if let Some(tag) = &layout.tag {
            row(&mut out, tag.offset, tag.size, Some(tag.size), "(tag)");
        }
        for variant in &layout.variants {
            out.push_str(&format!("  {}: uses {} bytes\n", variant.name, variant.size));
            // the holes of a variant are its own only up to its last field
            field_rows(&mut out, &variant.fields, "  ", false);
        }
    } else if !layout.is_known() {
        for field in &layout.fields {
            out.push_str(&format!("  {}: {}\n", field.name, field.ty));
        }
        for variant in &layout.variants {
            let fields: Vec<String> =
                variant.fields.iter().map(|f| format!("{}: {}", f.name, f.ty)).collect();
            out.push_str(&format!("  {}({})\n", variant.name, fields.join(", ")));
        }
    }
    if let Some(element) = &layout.element {
        out.push_str(&format!(
            "  {} elements of {} ({} bytes each)\n",
            element.count, element.ty, element.size
        ));
    }
    for note in layout.notes() {
        out.push_str(&note);
        out.push('\n');
    }
    if let Some(other) = &layout.other_pointer {
        out.push_str(&format!(
            "with {}-byte pointers: size {}, align {}\n",
            other.pointer_bytes, other.size, other.align
        ));
    }
    out
}

/// Several types in full, a blank line between them.
pub fn format_layouts(layouts: &[TypeLayout]) -> String {
    layouts.iter().map(format_layout).collect::<Vec<_>>().join("\n")
}

/// A list of types, a line each.
pub fn format_layout_table(layouts: &[TypeLayout]) -> String {
    if layouts.is_empty() {
        return "no types\n".to_string();
    }
    let mut out = String::from("    size  align  padding  avoidable  type\n");
    for layout in layouts {
        let name = layout.path.as_deref().unwrap_or(&layout.name);
        if layout.is_known() {
            out.push_str(&format!(
                "  {:>6}  {:>5}  {:>7}  {:>9}  {name}\n",
                layout.size, layout.align, layout.padding.total, layout.padding.avoidable
            ));
        } else {
            out.push_str(&format!(
                "  {:>6}  {:>5}  {:>7}  {:>9}  {name}  ({})\n",
                "?",
                "?",
                "?",
                "?",
                layout.summary()
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use ebe_inspect_model::layout::{
        BestOrder, Hole, LayoutState, OtherPointer, PaddingSummary, TagLayout, VariantLayout,
    };

    use super::*;

    fn field(
        name: &str,
        ty: &str,
        offset: u64,
        size: u64,
        align: u64,
        padding_after: u64,
    ) -> FieldLayout {
        FieldLayout { name: name.into(), ty: ty.into(), offset, size, align, padding_after }
    }

    #[test]
    fn a_struct_is_printed_field_by_field() {
        let layout = TypeLayout {
            name: "Sample".into(),
            path: Some("root::Sample".into()),
            file: Some("src/main.ebe".into()),
            line: Some(3),
            size: 24,
            align: 8,
            pointer_bytes: 8,
            fields: vec![
                field("flag", "bool", 0, 1, 1, 7),
                field("next", "*u8", 8, 8, 8, 0),
                field("small", "u8", 16, 1, 1, 7),
            ],
            padding: PaddingSummary {
                total: 14,
                avoidable: 8,
                holes: vec![Hole { after: Some("flag".into()), offset: 1, size: 7 }],
            },
            best_order: Some(BestOrder {
                fields: vec!["next".into(), "flag".into(), "small".into()],
                size: 16,
            }),
            other_pointer: Some(OtherPointer { pointer_bytes: 4, size: 12, align: 4 }),
            ..TypeLayout::default()
        };
        assert_eq!(
            format_layout(&layout),
            "struct Sample  root::Sample  (src/main.ebe:3)
  offset    size  align  field
       0       1      1  flag: bool
       1       7         (padding)
       8       8      8  next: *u8
      16       1      1  small: u8
      17       7         (padding)
size 24, align 8, padding 14 (58%)
reorder to 16 bytes: next, flag, small
with 4-byte pointers: size 12, align 4
"
        );
    }

    #[test]
    fn cache_lines_are_marked_in_a_large_struct() {
        let layout = TypeLayout {
            name: "Wide".into(),
            size: 136,
            align: 8,
            fields: vec![
                field("head", "[u8; 60]", 0, 60, 1, 0),
                field("across", "[u8; 8]", 60, 8, 1, 4),
                field("tail", "[u64; 8]", 72, 64, 8, 0),
            ],
            ..TypeLayout::default()
        };
        let text = format_layout(&layout);
        assert!(
            text.contains(
                "      60       8      1  across: [u8; 8]  (crosses into cache line 2)\n"
            ),
            "{text}"
        );
        assert!(text.contains("  ------  cache line 2 starts at 64\n      72      64      8  tail: [u64; 8]  (crosses into cache line 3)\n"), "{text}");
    }

    #[test]
    fn an_enum_is_printed_variant_by_variant() {
        let layout = TypeLayout {
            name: "Event".into(),
            kind: LayoutKind::Enum,
            size: 16,
            align: 8,
            tag: Some(TagLayout { offset: 0, size: 4, padding_after: 4 }),
            variants: vec![
                VariantLayout { name: "Quit".into(), size: 4, fields: vec![] },
                VariantLayout {
                    name: "Key".into(),
                    size: 5,
                    fields: vec![field("0", "u8", 4, 1, 1, 0)],
                },
                VariantLayout {
                    name: "At".into(),
                    size: 16,
                    fields: vec![field("0", "f64", 8, 8, 8, 0)],
                },
            ],
            padding: PaddingSummary { total: 4, avoidable: 0, holes: vec![] },
            ..TypeLayout::default()
        };
        assert_eq!(
            format_layout(&layout),
            "enum Event
  offset    size  align  field
       0       4      4  (tag)
  Quit: uses 4 bytes
  Key: uses 5 bytes
       4       1      1    0: u8
  At: uses 16 bytes
       8       8      8    0: f64
size 16, align 8, padding 4 (25%)
largest variant: At (16 bytes)
"
        );
    }

    #[test]
    fn a_list_has_a_line_for_each_type() {
        let known = TypeLayout {
            name: "Big".into(),
            path: Some("root::Big".into()),
            size: 64,
            align: 8,
            ..TypeLayout::default()
        };
        let generic = TypeLayout {
            name: "Pair<A, B>".into(),
            path: Some("root::Pair".into()),
            status: LayoutState::DependsOn { params: vec!["A".into(), "B".into()] },
            ..TypeLayout::default()
        };
        assert_eq!(
            format_layout_table(&[known, generic]),
            "    size  align  padding  avoidable  type
      64      8        0          0  root::Big
       ?      ?        ?          ?  root::Pair  (layout depends on A, B)
"
        );
        assert_eq!(format_layout_table(&[]), "no types\n");
    }
}
