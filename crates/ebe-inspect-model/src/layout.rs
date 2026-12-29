//! How a type lies in memory: its size and alignment, where each field is, where the padding
//! is, and the field order that would waste the least.
//!
//! One description serves the editor's hover, `ebe inspect layout`, the `inspect_layout` MCP
//! tool and the `ebe/typeLayout` request, so they cannot disagree.

use serde::{Deserialize, Serialize};

use crate::InspectScope;

/// The line of a 64-bit machine's cache: where `ebe inspect layout` draws its marks.
pub const CACHE_LINE: u64 = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutKind {
    #[default]
    Struct,
    Enum,
    Array,
    /// A number, `bool`, `char`, `()`.
    Primitive,
    /// A reference, pointer, function pointer, `str` or slice.
    Pointer,
}

/// Whether the numbers of a [`TypeLayout`] can be relied on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LayoutState {
    /// The layout is what a program built for this target gets.
    #[default]
    Known,
    /// The type is generic and its size follows from these type parameters. Sizes and
    /// offsets are left at zero.
    DependsOn { params: Vec<String> },
    /// The type has no layout: it has an error in it, or contains itself by value.
    Unknown { reason: String },
}

/// Why the order of a struct's fields is not to be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderFixed {
    /// Marked `#[keep_order]`.
    KeepOrder,
    /// `#[reflect]`: programs see the order of the fields.
    Reflect,
    /// Passed to or from C, which has its own struct with the fields in this order.
    Extern,
    /// `#[simd]`: the lanes of a vector.
    Simd,
}

impl OrderFixed {
    pub fn reason(self) -> &'static str {
        match self {
            OrderFixed::KeepOrder => "marked `#[keep_order]`",
            OrderFixed::Reflect => "`#[reflect]` shows the order to the program",
            OrderFixed::Extern => "C code shares this layout",
            OrderFixed::Simd => "`#[simd]` lanes",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldLayout {
    pub name: String,
    /// The field's type as source code writes it.
    pub ty: String,
    /// Bytes from the start of the value (of the enum, for a variant's field).
    pub offset: u64,
    pub size: u64,
    pub align: u64,
    /// Unused bytes between the end of this field and the next one, or the end of the value.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub padding_after: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagLayout {
    pub offset: u64,
    pub size: u64,
    /// Unused bytes between the tag and the first field of the variant that needs the most.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub padding_after: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantLayout {
    pub name: String,
    /// Bytes this variant uses, its tag included: where its last field ends.
    pub size: u64,
    pub fields: Vec<FieldLayout>,
}

/// One run of unused bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hole {
    /// The field the hole follows; `None` for one right after an enum's tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaddingSummary {
    /// Unused bytes in the value. For an enum, in its largest variant.
    pub total: u64,
    /// How many of them another order of the fields would save.
    pub avoidable: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Hole>,
}

/// The order of a struct's fields that wastes the least, when it is not the present one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BestOrder {
    pub fields: Vec<String>,
    pub size: u64,
}

/// The same type where a pointer has another size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherPointer {
    pub pointer_bytes: u64,
    pub size: u64,
    pub align: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementLayout {
    pub ty: String,
    pub size: u64,
    pub count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeLayout {
    /// The type as source code writes it: `Pair<u8, u64>`.
    pub name: String,
    /// Where a struct or enum is declared: `game::shapes::Pair`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub kind: LayoutKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default)]
    pub status: LayoutState,
    pub size: u64,
    pub align: u64,
    /// Bytes in a pointer on the target the numbers are for.
    pub pointer_bytes: u64,
    /// Fields of a struct, in the order they are declared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldLayout>,
    /// The number at the start of an enum that says which variant it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<TagLayout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<VariantLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<ElementLayout>,
    #[serde(default)]
    pub padding: PaddingSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_order: Option<BestOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_fixed: Option<OrderFixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_pointer: Option<OtherPointer>,
    pub is_copy: bool,
    pub needs_drop: bool,
}

impl TypeLayout {
    pub fn is_known(&self) -> bool {
        self.status == LayoutState::Known
    }

    /// Unused bytes as a share of the size, in whole percent.
    pub fn padding_percent(&self) -> u64 {
        percent(self.padding.total, self.size)
    }

    /// The variant that makes an enum as large as it is.
    pub fn largest_variant(&self) -> Option<&VariantLayout> {
        // the first of equals, as a reader meets it first
        self.variants.iter().rev().max_by_key(|v| v.size)
    }

    /// One line that says the most important things: `size 48, align 8, padding 10 (21%)`.
    pub fn summary(&self) -> String {
        match &self.status {
            LayoutState::DependsOn { params } => {
                return format!("layout depends on {}", params.join(", "));
            }
            LayoutState::Unknown { reason } => return format!("no layout: {reason}"),
            LayoutState::Known => {}
        }
        let mut out = format!("size {}, align {}", bytes(self.size), self.align);
        if self.padding.total > 0 {
            out.push_str(&format!(
                ", padding {} ({}%)",
                self.padding.total,
                self.padding_percent()
            ));
        }
        out
    }

    /// `reorder to 40 bytes: pos, mass, id, alive, kind`, when another order is smaller and
    /// nothing fixes the present one.
    pub fn reorder_hint(&self) -> Option<String> {
        let best = self.best_order.as_ref()?;
        if self.order_fixed.is_some() {
            return None;
        }
        Some(format!("reorder to {} bytes: {}", best.size, best.fields.join(", ")))
    }

    /// What there is to say about the layout as a whole, a line each: the summary, then
    /// what could be done about the padding or why nothing should, then the variant that
    /// makes an enum as large as it is.
    pub fn notes(&self) -> Vec<String> {
        let mut out = vec![self.summary()];
        if !self.is_known() {
            return out;
        }
        if let Some(hint) = self.reorder_hint() {
            out.push(hint);
        } else if let (Some(best), Some(fixed)) = (&self.best_order, self.order_fixed) {
            out.push(format!(
                "another field order would take {} bytes, but the order is fixed: {}",
                best.size,
                fixed.reason()
            ));
        }
        if self.variants.len() > 1
            && let Some(largest) = self.largest_variant()
            && !largest.fields.is_empty()
        {
            out.push(format!("largest variant: {} ({} bytes)", largest.name, largest.size));
        }
        out
    }
}

/// `part` of `whole` in whole percent, rounded to the nearest.
pub fn percent(part: u64, whole: u64) -> u64 {
    (part * 100 + whole / 2).checked_div(whole).unwrap_or(0)
}

/// A number of bytes as people read it: `48`, `49152 (48 KiB)`.
pub fn bytes(n: u64) -> String {
    const KIB: u64 = 1024;
    if n < 4 * KIB {
        return n.to_string();
    }
    let (unit, name) = if n >= KIB * KIB * KIB {
        (KIB * KIB * KIB, "GiB")
    } else if n >= KIB * KIB {
        (KIB * KIB, "MiB")
    } else {
        (KIB, "KiB")
    };
    if n.is_multiple_of(unit) {
        format!("{n} ({} {name})", n / unit)
    } else {
        format!("{n} ({:.1} {name})", n as f64 / unit as f64)
    }
}

/// What `ebe inspect layout` orders a list of types by, largest first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutSort {
    #[default]
    Size,
    Padding,
    Avoidable,
    Name,
}

/// Which types to describe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutQuery {
    /// A type: a name (`Particle`), a path (`game::Particle`) or a type with arguments
    /// (`Option<Box<Node>>`). Without it and without a `file`, every struct and enum of
    /// `scope` is described.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    /// With `offset`: the type of whatever is at that byte of that file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// With `column`, another way to give the place in `file`: both count from 1, the
    /// column in characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(default)]
    pub scope: InspectScope,
    #[serde(default)]
    pub sort: LayoutSort,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// Order a list as `sort` says. Ties go by name so the output is the same every time.
pub fn sort_layouts(layouts: &mut [TypeLayout], sort: LayoutSort) {
    layouts.sort_by(|a, b| {
        let key = |t: &TypeLayout| match sort {
            LayoutSort::Size => t.size,
            LayoutSort::Padding => t.padding.total,
            LayoutSort::Avoidable => t.padding.avoidable,
            LayoutSort::Name => 0,
        };
        key(b).cmp(&key(a)).then_with(|| {
            a.path.as_deref().unwrap_or(&a.name).cmp(b.path.as_deref().unwrap_or(&b.name))
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_read_as_one_line() {
        let mut layout =
            TypeLayout { name: "Particle".into(), size: 48, align: 8, ..Default::default() };
        assert_eq!(layout.summary(), "size 48, align 8");
        layout.padding.total = 10;
        assert_eq!(layout.summary(), "size 48, align 8, padding 10 (21%)");
        layout.best_order =
            Some(BestOrder { fields: vec!["pos".into(), "alive".into()], size: 40 });
        assert_eq!(layout.reorder_hint().as_deref(), Some("reorder to 40 bytes: pos, alive"));
        assert_eq!(
            layout.notes(),
            ["size 48, align 8, padding 10 (21%)", "reorder to 40 bytes: pos, alive"]
        );
        layout.order_fixed = Some(OrderFixed::Reflect);
        assert_eq!(layout.reorder_hint(), None);
        assert_eq!(
            layout.notes()[1],
            "another field order would take 40 bytes, but the order is fixed: `#[reflect]` shows the order to the program"
        );
        layout.status = LayoutState::DependsOn { params: vec!["T".into()] };
        assert_eq!(layout.summary(), "layout depends on T");
    }

    #[test]
    fn a_reply_of_layouts_survives_the_daemon_protocol() {
        // the reply is a tagged enum, which cannot hold a list on its own
        let reply = crate::InspectResponse::Layout {
            layouts: vec![TypeLayout {
                name: "Particle".into(),
                size: 48,
                align: 8,
                ..Default::default()
            }],
        };
        let text = serde_json::to_string(&reply).unwrap();
        let crate::InspectResponse::Layout { layouts } = serde_json::from_str(&text).unwrap()
        else {
            panic!("{text}")
        };
        assert_eq!((layouts[0].name.as_str(), layouts[0].size), ("Particle", 48));
        let request = crate::InspectRequest::Layout {
            query: LayoutQuery { ty: Some("Particle".into()), ..Default::default() },
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(
            text,
            r#"{"op":"layout","query":{"ty":"Particle","scope":"project","sort":"size"}}"#
        );
    }

    #[test]
    fn large_sizes_get_a_unit() {
        assert_eq!(bytes(48), "48");
        assert_eq!(bytes(49152), "49152 (48 KiB)");
        assert_eq!(bytes(5000), "5000 (4.9 KiB)");
        assert_eq!(bytes(3 * 1024 * 1024), "3145728 (3 MiB)");
    }

    #[test]
    fn lists_sort_largest_first_then_by_name() {
        let named = |name: &str, size| TypeLayout { name: name.into(), size, ..Default::default() };
        let mut list = vec![named("b", 8), named("c", 16), named("a", 8)];
        sort_layouts(&mut list, LayoutSort::Size);
        let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
    }
}
