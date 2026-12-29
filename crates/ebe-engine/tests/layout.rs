//! `ebe inspect layout` and what the editor shows of a type's layout: the numbers are those
//! a built program has, and code that is half written does no harm.

mod common;

use common::{Workspace, render, run_workspace};
use ebe_engine::{Engine, View};
use ebe_inspect_model::InspectScope;
use ebe_inspect_model::layout::{
    LayoutKind, LayoutQuery, LayoutSort, LayoutState, OrderFixed, TypeLayout,
};

fn layout_of(engine: &Engine, ty: &str) -> TypeLayout {
    let query = LayoutQuery { ty: Some(ty.to_string()), ..LayoutQuery::default() };
    let mut found =
        engine.inspect_layout(View::Disk, &query).unwrap_or_else(|e| panic!("{ty}: {e}"));
    assert_eq!(found.len(), 1, "{ty}: {found:#?}");
    found.remove(0)
}

const TYPES: &str = r#"use core::simd::F32x4;

struct Pair<A, B> { first: A, second: B }

trait Shape { fn area(&self) -> f64; }

struct Node { value: i32, next: Option<Box<Node>> }

#[reflect]
struct Particle {
    alive: bool,
    pos: [f64; 3],
    id: u32,
    kind: u8,
    mass: f64,
}

#[reflect]
enum Event {
    Quit,
    Key(u8),
    Move { dx: f64, dy: f64 },
    Tagged(u8, i64, u16),
}

enum Level { Low, Mid, High }

enum Never {}
"#;

/// The types the program below prints the size and alignment of, in the same order.
const ASKED: &[&str] = &[
    "u8",
    "i64",
    "f32",
    "bool",
    "char",
    "usize",
    "str",
    "String",
    "&Particle",
    "*u8",
    "[u8]",
    "[u16; 7]",
    "[Particle; 4]",
    "Vec<Particle>",
    "Map<String, i32>",
    "Option<u8>",
    "Option<Box<Node>>",
    "Box<dyn Shape>",
    "&dyn Shape",
    "Pair<u8, u64>",
    "Pair<u64, u8>",
    "Pair<u8, Pair<u16, u8>>",
    "Node",
    "Particle",
    "Event",
    "Level",
    "Never",
    "F32x4",
    "Result<u8, String>",
    "fn(i32) -> i32",
    "()",
];

#[test]
fn the_layout_shown_is_the_layout_a_program_has() {
    let mut main = String::from(TYPES);
    main.push_str("\nfn main() {\n");
    for ty in ASKED {
        main.push_str(&format!(
            "    println(\"{{}} {{}}\", size_of::<{ty}>(), align_of::<{ty}>());\n"
        ));
    }
    main.push_str(
        r#"    for f in type_info::<Particle>().fields {
        println("Particle.{} {}", f.name, f.offset);
    }
    for v in type_info::<Event>().variants {
        for f in v.fields {
            println("Event::{}.{} {}", v.name, f.name, f.offset);
        }
    }
}
"#,
    );
    let ws = Workspace::single(&main);
    let out = run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let printed = out.stdout;
    let engine = ws.engine();
    let mut lines = printed.lines();
    for ty in ASKED {
        let layout = layout_of(&engine, ty);
        assert_eq!(layout.status, LayoutState::Known, "{ty}");
        assert_eq!(lines.next().unwrap(), format!("{} {}", layout.size, layout.align), "{ty}");
    }
    let particle = layout_of(&engine, "Particle");
    for field in &particle.fields {
        assert_eq!(lines.next().unwrap(), format!("Particle.{} {}", field.name, field.offset));
    }
    let event = layout_of(&engine, "Event");
    for variant in &event.variants {
        for field in &variant.fields {
            assert_eq!(
                lines.next().unwrap(),
                format!("Event::{}.{} {}", variant.name, field.name, field.offset)
            );
        }
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn a_struct_is_described_with_its_holes_and_its_best_order() {
    let ws = Workspace::single(&format!("{TYPES}\nfn main() {{}}\n"));
    // the same struct without `#[reflect]`, which would fix the order of its fields
    ws.write(
        "src/main.ebe",
        &format!(
            "{}\nfn main() {{}}\n",
            TYPES.replace("#[reflect]\nstruct Particle", "struct Particle")
        ),
    );
    let engine = ws.engine();
    let layout = layout_of(&engine, "Particle");
    assert_eq!((layout.kind, layout.size, layout.align), (LayoutKind::Struct, 48, 8));
    assert_eq!(layout.path.as_deref(), Some("root::Particle"));
    assert_eq!(layout.file.as_deref(), Some("src/main.ebe"));
    assert_eq!(layout.line, Some(9));
    let fields: Vec<(&str, &str, u64, u64, u64)> = layout
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.ty.as_str(), f.offset, f.size, f.padding_after))
        .collect();
    assert_eq!(
        fields,
        [
            ("alive", "bool", 0, 1, 7),
            ("pos", "[f64; 3]", 8, 24, 0),
            ("id", "u32", 32, 4, 0),
            ("kind", "u8", 36, 1, 3),
            ("mass", "f64", 40, 8, 0),
        ]
    );
    assert_eq!((layout.padding.total, layout.padding.avoidable), (10, 8));
    let holes: Vec<(Option<&str>, u64, u64)> =
        layout.padding.holes.iter().map(|h| (h.after.as_deref(), h.offset, h.size)).collect();
    assert_eq!(holes, [(Some("alive"), 1, 7), (Some("kind"), 37, 3)]);
    let best = layout.best_order.as_ref().unwrap();
    assert_eq!((best.size, best.fields.join(" ")), (40, "pos mass id alive kind".to_string()));
    assert_eq!(layout.order_fixed, None);
    assert_eq!(layout.summary(), "size 48, align 8, padding 10 (21%)");
    assert_eq!(
        layout.reorder_hint().as_deref(),
        Some("reorder to 40 bytes: pos, mass, id, alive, kind")
    );
    assert!(!layout.is_copy && !layout.needs_drop);
    // nothing to gain where the order is already the best
    let pair = layout_of(&engine, "Pair<u64, u8>");
    assert_eq!(
        (pair.size, pair.padding.total, pair.padding.avoidable, pair.best_order.is_some()),
        (16, 7, 0, false)
    );
    assert_eq!(pair.name, "Pair<u64, u8>");
}

#[test]
fn an_enum_is_described_variant_by_variant() {
    let ws = Workspace::single(&format!("{TYPES}\nfn main() {{}}\n"));
    let engine = ws.engine();
    let layout = layout_of(&engine, "Event");
    assert_eq!((layout.kind, layout.size, layout.align), (LayoutKind::Enum, 24, 8));
    let tag = layout.tag.as_ref().unwrap();
    assert_eq!((tag.offset, tag.size, tag.padding_after), (0, 4, 4));
    // each variant: its name, where it ends, and each field as `name@offset+size`
    let variants: Vec<String> = layout
        .variants
        .iter()
        .map(|v| {
            let fields: Vec<String> =
                v.fields.iter().map(|f| format!("{}@{}+{}", f.name, f.offset, f.size)).collect();
            format!("{} {} [{}]", v.name, v.size, fields.join(" "))
        })
        .collect();
    assert_eq!(
        variants,
        [
            "Quit 4 []",
            "Key 5 [0@4+1]",
            "Move 24 [dx@8+8 dy@16+8]",
            "Tagged 18 [0@4+1 1@8+8 2@16+2]"
        ]
    );
    assert_eq!(layout.largest_variant().unwrap().name, "Move");
    // the padding is that of the largest variant: the gap after the tag
    assert_eq!(layout.padding.total, 4);
    assert_eq!(layout.best_order, None);
    let plain = layout_of(&engine, "Level");
    assert_eq!((plain.size, plain.align, plain.padding.total), (4, 4, 0));
    let empty = layout_of(&engine, "Never");
    assert_eq!((empty.size, empty.align, empty.tag.is_some()), (0, 1, false));
}

#[test]
fn a_generic_type_is_laid_out_where_its_size_does_not_follow_from_its_parameters() {
    let ws = Workspace::single(&format!("{TYPES}\nfn main() {{}}\n"));
    let engine = ws.engine();
    // a `Vec` holds a pointer to its elements whatever they are
    let vec = layout_of(&engine, "Vec");
    assert_eq!(
        (vec.status.clone(), vec.size, vec.name.as_str()),
        (LayoutState::Known, 24, "Vec<T>")
    );
    assert_eq!(
        vec.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        ["ptr", "len", "cap"]
    );
    let pair = layout_of(&engine, "Pair");
    assert_eq!(pair.status, LayoutState::DependsOn { params: vec!["A".into(), "B".into()] });
    assert_eq!((pair.size, pair.fields.len(), pair.fields[0].ty.as_str()), (0, 2, "A"));
    assert_eq!(pair.summary(), "layout depends on A, B");
    // a `Box` is one pointer, or two when it holds a `dyn` value
    let boxed = layout_of(&engine, "Box");
    assert_eq!(boxed.status, LayoutState::DependsOn { params: vec!["T".into()] });
    assert_eq!(layout_of(&engine, "Box<u8>").size, 8);
    assert_eq!(layout_of(&engine, "Box<dyn Shape>").size, 16);
}

#[test]
fn sizes_are_also_given_for_the_other_pointer_width() {
    let ws = Workspace::single(&format!("{TYPES}\nfn main() {{}}\n"));
    let engine = ws.engine();
    let node = layout_of(&engine, "Node");
    let other = node.other_pointer.unwrap();
    assert_eq!(
        (node.pointer_bytes, node.size, other.pointer_bytes, other.size, other.align),
        (8, 24, 4, 12, 4)
    );
    assert_eq!(layout_of(&engine, "Vec<u8>").other_pointer.map(|o| o.size), Some(12));
    // nothing to say where no pointer is involved
    assert_eq!(layout_of(&engine, "Level").other_pointer, None);
    assert_eq!(layout_of(&engine, "[f64; 3]").other_pointer, None);
}

#[test]
fn types_that_have_no_layout_say_why_and_do_no_harm() {
    let ws = Workspace::single(
        r#"struct Endless { value: i32, again: Endless }
struct Left { right: Right }
struct Right { left: [Left; 2] }
struct Broken { what: Missing, n: u8 }
trait Shape { fn area(&self) -> f64; }
struct Holds { ok: Vec<Endless>, bad: Option<Endless> }

fn main() {}
"#,
    );
    let engine = ws.engine();
    for ty in ["Endless", "Left", "Right", "Holds"] {
        let layout = layout_of(&engine, ty);
        assert_eq!(
            layout.status,
            LayoutState::Unknown { reason: "the type contains itself by value".into() },
            "{ty}"
        );
        // the fields are named, as the declaration is still shown, but have no place
        assert!(
            layout.size == 0 && layout.fields.iter().all(|f| f.size == 0 && f.offset == 0),
            "{ty}"
        );
    }
    let broken = layout_of(&engine, "Broken");
    assert_eq!(
        broken.status,
        LayoutState::Unknown { reason: "part of the type is not known".into() }
    );
    assert_eq!(broken.summary(), "no layout: part of the type is not known");
    // the whole list still comes out
    let all = engine.inspect_layout(View::Disk, &LayoutQuery::default()).unwrap();
    assert_eq!(all.len(), 5);
    let error = |ty: &str| {
        engine
            .inspect_layout(
                View::Disk,
                &LayoutQuery { ty: Some(ty.into()), ..LayoutQuery::default() },
            )
            .unwrap_err()
    };
    assert_eq!(
        error("Nowhere"),
        "`Nowhere`: cannot find type `Nowhere` (read as `src/main.ebe` reads it)"
    );
    assert_eq!(error("Vec<"), "`Vec<` is not a type");
}

#[test]
fn the_order_of_fields_is_fixed_where_something_else_relies_on_it() {
    let ws = Workspace::single(
        r#"use core::simd::F32x4;

#[reflect]
struct Shown { a: u8, b: u64, c: u8 }

#[copy]
struct Inner { a: u8, b: u64, c: u8 }
#[copy]
struct Passed { a: u8, inner: Inner, c: u8 }
#[copy]
struct Through { a: u8, b: u64, c: u8 }
struct Free { a: u8, b: u64, c: u8 }

extern "C" {
    fn take(value: Passed) -> i32;
    fn fill(out: *Through);
}

fn main() {}
"#,
    );
    let engine = ws.engine();
    assert_eq!(layout_of(&engine, "Shown").order_fixed, Some(OrderFixed::Reflect));
    assert_eq!(layout_of(&engine, "Passed").order_fixed, Some(OrderFixed::Extern));
    assert_eq!(layout_of(&engine, "Inner").order_fixed, Some(OrderFixed::Extern));
    assert_eq!(layout_of(&engine, "Through").order_fixed, Some(OrderFixed::Extern));
    let shown = layout_of(&engine, "Shown");
    // the saving is still stated; only the advice is held back
    assert_eq!((shown.padding.avoidable, shown.reorder_hint()), (8, None));
    let free = layout_of(&engine, "Free");
    assert_eq!(
        (free.order_fixed, free.reorder_hint().as_deref()),
        (None, Some("reorder to 16 bytes: b, a, c"))
    );
    assert_eq!(layout_of(&engine, "F32x4").order_fixed, Some(OrderFixed::Simd));
}

#[test]
fn every_type_of_the_project_is_listed_and_sorted() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use shapes;\nstruct Big { a: [u64; 8] }\nstruct Wasteful { a: u8, b: u64, c: u8 }\nfn main() {}\n",
        ),
        (
            "src/shapes/shapes.ebe",
            "pub struct Point { pub x: f64, pub y: f64 }\npub enum Kind { Dot, Line }\n",
        ),
        ("src/shapes/shapes_test.ebe", "struct OnlyInTests { a: u8 }\n"),
    ]);
    let engine = ws.engine();
    let list = |sort, limit| {
        let query = LayoutQuery { sort, limit, ..LayoutQuery::default() };
        let found = engine.inspect_layout(View::Disk, &query).unwrap();
        found
            .iter()
            .map(|t| format!("{} {}", t.path.as_deref().unwrap(), t.size))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        list(LayoutSort::Size, None),
        ["root::Big 64", "root::Wasteful 24", "shapes::Point 16", "shapes::Kind 4"]
    );
    assert_eq!(list(LayoutSort::Avoidable, Some(1)), ["root::Wasteful 24"]);
    assert_eq!(
        list(LayoutSort::Name, None),
        ["root::Big 64", "root::Wasteful 24", "shapes::Kind 4", "shapes::Point 16"]
    );
    // a name is enough, a path picks one, and dependencies are found too
    assert_eq!(layout_of(&engine, "Point").path.as_deref(), Some("shapes::Point"));
    assert_eq!(layout_of(&engine, "shapes::Kind").size, 4);
    assert_eq!(layout_of(&engine, "String").path.as_deref(), Some("core::String"));
    let all = LayoutQuery { scope: InspectScope::All, ..LayoutQuery::default() };
    assert!(engine.inspect_layout(View::Disk, &all).unwrap().len() > 20);
}

#[test]
fn the_type_at_a_place_in_a_file_is_described() {
    let main = r#"struct Pair<A, B> { first: A, second: B }
type Wide = Pair<u64, u64>;
const LIMIT: u16 = 10;

fn pick<T>(items: &Vec<T>, at: usize) -> usize {
    let found = Pair { first: 1u8, second: at };
    let grid = [found.second; 1024];
    grid.len() + items.len()
}

fn main() {}
"#;
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let at = |needle: &str, nth: usize| {
        let offset = main.match_indices(needle).nth(nth).unwrap().0 as u32;
        let query = LayoutQuery {
            file: Some("src/main.ebe".into()),
            offset: Some(offset),
            ..LayoutQuery::default()
        };
        let mut found = engine.inspect_layout(View::Disk, &query).unwrap();
        let layout = found.remove(0);
        (layout.name.clone(), layout.size, layout.status.clone())
    };
    let known = LayoutState::Known;
    assert_eq!(
        at("Pair", 0),
        ("Pair<A, B>".into(), 0, LayoutState::DependsOn { params: vec!["A".into(), "B".into()] })
    );
    assert_eq!(at("Wide", 0), ("Pair<u64, u64>".into(), 16, known.clone()));
    assert_eq!(at("LIMIT", 0), ("u16".into(), 2, known.clone()));
    assert_eq!(at("found", 0), ("Pair<u8, usize>".into(), 16, known.clone()));
    assert_eq!(at("second", 2), ("usize".into(), 8, known.clone()));
    assert_eq!(at("grid", 0), ("[usize; 1024]".into(), 8192, known.clone()));
    assert_eq!(at("items", 0), ("&Vec<T>".into(), 8, known.clone()));
    assert_eq!(
        at("first", 0),
        ("A".into(), 0, LayoutState::DependsOn { params: vec!["A".into()] })
    );
    let nothing = LayoutQuery {
        file: Some("src/main.ebe".into()),
        offset: Some(main.find("fn main").unwrap() as u32),
        ..LayoutQuery::default()
    };
    assert_eq!(
        engine.inspect_layout(View::Disk, &nothing).unwrap_err(),
        format!(
            "nothing with a type at byte offset {} in `src/main.ebe`",
            main.find("fn main").unwrap()
        )
    );
}

const HOVERED: &str = r#"/// One thing that moves.
struct Particle {
    alive: bool,
    pos: [f64; 3],
    id: u32,
    kind: u8,
    mass: f64,
}

/// What can happen.
enum Event {
    Quit,
    Key(u8),
    Move { dx: f64, dy: f64 },
}

struct Pair<A, B> { first: A, second: B }
struct Endless { again: Endless }
type Wide = Pair<u64, u8>;
static COUNT: u32 = 0;

fn weigh<T>(pairs: &Vec<Pair<T, u8>>, one: Particle) -> f64 {
    let grid = [one.mass; 1024];
    let made = Pair { first: 1u8, second: one.pos };
    let event = Event::Move { dx: made.second[0], dy: 2.0 };
    let first = &pairs[0];
    let _ = first.second;
    grid[0]
}

fn main() {}
"#;

#[test]
fn a_hover_shows_where_the_bytes_of_a_type_are() {
    use ebe_ide::IdeEngine;
    let ws = Workspace::single(HOVERED);
    let engine = ws.engine();
    let main = ws.path("src/main.ebe");
    let hover = |needle: &str, nth: usize| {
        let offset =
            HOVERED.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("no `{needle}`")).0
                as u32;
        engine.hover(&main, offset).unwrap_or_else(|| panic!("no hover on `{needle}`")).contents
    };
    assert_eq!(
        hover("Particle", 0),
        r#"```ebe
struct Particle {   // size 48, align 8
    alive: bool,    // offset 0, size 1
                    // 7 bytes padding
    pos: [f64; 3],  // offset 8, size 24
    id: u32,        // offset 32, size 4
    kind: u8,       // offset 36, size 1
                    // 3 bytes padding
    mass: f64,      // offset 40, size 8
}
```

size 48, align 8, padding 10 (21%)

reorder to 40 bytes: pos, mass, id, alive, kind

One thing that moves."#
    );
    assert_eq!(
        hover("Event", 0),
        r#"```ebe
enum Event {                    // size 24, align 8
                                // tag: offset 0, size 4
    Quit,
    Key(u8),                    // field at 4; uses 5 bytes
    Move { dx: f64, dy: f64 },  // fields at 8, 16; uses 24 bytes
}
```

size 24, align 8, padding 4 (17%)

largest variant: Move (24 bytes)

What can happen."#
    );
    // a generic type has a layout once its parameters are known
    assert_eq!(
        hover("Pair", 0),
        "```ebe\nstruct Pair<A, B> {\n    first: A,\n    second: B,\n}\n```\n\nlayout depends on A, B"
    );
    assert_eq!(hover("Wide", 0), "```ebe\ntype Wide = Pair<u64, u8>  // size 16, align 8\n```");
    assert_eq!(hover("COUNT", 0), "```ebe\nstatic COUNT: u32  // size 4, align 4\n```");
    // code that cannot be built yet is still shown
    assert_eq!(
        hover("Endless", 0),
        "```ebe\nstruct Endless {\n    again: Endless,\n}\n```\n\nno layout: the type contains itself by value"
    );
    // fields: where they are declared and where they are used
    assert_eq!(hover("kind", 0), "```ebe\nkind: u8  // offset 36, size 1, align 1\n```");
    assert_eq!(hover("dy", 0), "```ebe\ndy: f64  // offset 16, size 8, align 8\n```");
    assert_eq!(hover("second", 0), "```ebe\nsecond: B\n```");
    assert_eq!(hover("mass", 1), "```ebe\nmass: f64  // offset 40, size 8, align 8\n```");
    assert_eq!(
        hover("second: one", 0),
        "```ebe\nsecond: [f64; 3]  // offset 8, size 24, align 8\n```"
    );
    assert_eq!(
        hover("second[0]", 0),
        "```ebe\nsecond: [f64; 3]  // offset 8, size 24, align 8\n```"
    );
    assert_eq!(hover("second;", 0), "```ebe\nsecond: u8  // size 1, align 1\n```");
    assert_eq!(
        hover("Move {", 1),
        "```ebe\nEvent::Move { dx: f64, dy: f64 }  // fields at 8, 16; uses 24 of 24 bytes\n```"
    );
    assert_eq!(hover("Quit", 0), "```ebe\nEvent::Quit  // uses 4 of 24 bytes\n```");
    // values: what they take where they are
    assert_eq!(
        hover("grid", 0),
        "```ebe\nlet grid: [f64; 1024]  // size 8192 (8 KiB), align 8\n```"
    );
    assert_eq!(hover("made", 0), "```ebe\nlet made: Pair<u8, [f64; 3]>  // size 32, align 8\n```");
    assert_eq!(hover("pairs", 0), "```ebe\npairs: &Vec<Pair<T, u8>>  // size 8, align 8\n```");
    assert_eq!(hover("first = ", 0), "```ebe\nlet first: &Pair<T, u8>  // size 8, align 8\n```");
    assert_eq!(hover("event", 0), "```ebe\nlet event: Event  // size 24, align 8\n```");
}

/// A program whose types nothing uses, which is not what these tests are about.
fn unused(main: &str) -> Workspace {
    let manifest = "[package]\nname = \"app\"\n\n[lints]\ndead-code = \"allow\"\n";
    Workspace::with_manifest(manifest, &[("src/main.ebe", main)])
}

fn layout_diagnostics(main: &str) -> String {
    let ws = unused(main);
    render(&ws.root, &ws.engine().build())
}

#[test]
fn a_struct_with_avoidable_padding_is_warned_about() {
    let out = layout_diagnostics(
        r#"struct Particle {
    alive: bool,
    pos: [f64; 3],
    id: u32,
    kind: u8,
    mass: f64,
}

struct Small { a: u8, b: u32, c: u16 }

// 8 of 88 bytes: less than a tenth
struct Mild { a: u32, b: [u64; 9], c: u32 }

// nothing to save: the padding is at the end
struct Tail { a: u64, b: u8 }

fn main() {}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:1: Warning: struct `Particle` takes 48 bytes, 8 of them padding that another field order avoids: \
         as `pos, mass, id, alive, kind` it takes 40; mark it `#[keep_order]` if the order matters\n\
         src/main.ebe:9: Warning: struct `Small` takes 12 bytes, 4 of them padding that another field order avoids: \
         as `b, c, a` it takes 8; mark it `#[keep_order]` if the order matters\n"
    );
}

#[test]
fn a_struct_whose_order_is_not_free_is_not_warned_about() {
    let out = layout_diagnostics(
        r#"#[keep_order]
struct Header { version: u8, length: u64, kind: u8, checksum: u64 }

#[reflect]
struct Options { verbose: bool, count: u64, quiet: bool, depth: u64 }

struct Pair<A, B> { first: A, second: B, third: A }

struct Event { kind: u8, at: f64, button: u8, time: u64 }

struct Inner { small: u8, large: u64, tiny: u8, wide: u64 }

struct Outer { inner: Inner, next: *Outer }

// one that this build leaves out may say so too
#[cfg(arch = "wasm32")]
#[keep_order]
struct Elsewhere { a: u8, b: u64, c: u8 }

extern "C" {
    fn poll_event(out: *Event) -> i32;
}

#[export]
fn walk(root: &Outer) -> u64 { root.inner.large }

fn main() {}
"#,
    );
    assert_eq!(out, "");
    let out = common::diagnostics("#[keep_order]\nenum Kind { A, B }\n\nfn main() {}\n");
    assert!(out.contains("src/main.ebe:1: Error:") && out.contains("keep_order"), "{out}");
}

#[test]
fn an_enum_with_one_large_variant_is_warned_about() {
    let out = layout_diagnostics(
        r#"enum Message {
    Quit,
    Text(String),
    Frame([u8; 256]),
}

// both are large: a box would not help the other
enum Both { Left([u8; 256]), Right([u8; 300]) }

// 199 bytes more
enum Near { Small(u8), Large([u8; 200]) }

// a `#[copy]` enum cannot hold a `Box`
#[copy]
enum Lookup { Empty, Table([u8; 256]) }

fn main() {}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:1: Warning: variant `Frame` of enum `Message` needs 260 bytes and the next largest 32, \
         so every `Message` takes 264 bytes; put its large fields in a `Box`\n"
    );
}

#[test]
fn layout_warnings_carry_a_code_and_what_a_fix_needs() {
    let ws = unused(
        "struct Sample { flag: bool, next: *u8, small: u8 }\n\nenum Wide { None, Some([u64; 64]) }\n\nfn main() {}\n",
    );
    let engine = ws.engine();
    let result = engine.build();
    let found: Vec<(&str, Option<String>, Vec<String>)> = result
        .diagnostics
        .values()
        .flatten()
        .filter_map(|d| {
            let data = d.data.as_ref()?;
            Some((d.code?.as_str(), data.name.clone(), data.items.clone()))
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "avoidable-padding",
                Some("Sample".to_string()),
                vec!["next".to_string(), "flag".to_string(), "small".to_string()]
            ),
            ("large-enum-variant", Some("Some".to_string()), vec![]),
        ]
    );
    // the tools agree with the warning
    let sample = layout_of(&engine, "Sample");
    assert_eq!(sample.best_order.map(|best| best.fields), Some(found[0].2.clone()));
}

#[test]
fn sizes_and_padding_are_held_to_the_budgets_of_the_manifest() {
    let manifest = r#"[package]
name = "app"

[inspect.rules]
max_avoidable_padding = 4

[[inspect.rules.size]]
type = "Particle"
max = 40
reason = "a million of them are kept"

[[inspect.rules.size]]
type = "shapes::*"
max = 16

[[inspect.rules.size]]
type = "Option<Box<Node>>"
max = 8

[[inspect.rules.size]]
type = "Node"
max = 24

[[inspect.rules.size]]
type = "Pair"
max = 8

[[inspect.rules.size]]
type = "Nowhere"
max = 8
"#;
    let ws = Workspace::with_manifest(
        manifest,
        &[
            (
                "src/main.ebe",
                r#"use shapes;

struct Particle {
    alive: bool,
    pos: [f64; 3],
    id: u32,
    kind: u8,
    mass: f64,
}

// 4 bytes to save: within the budget
struct Small { a: u8, b: u32, c: u16 }

#[keep_order]
struct Header { version: u8, length: u64, kind: u8, checksum: u64 }

struct Node { value: i32, next: Option<Box<Node>> }

struct Pair<A, B> { first: A, second: B }

fn main() {}
"#,
            ),
            (
                "src/shapes/shapes.ebe",
                "pub struct Dot { pub x: f64, pub y: f64 }\n\npub struct Line { pub from: Dot, pub to: Dot }\n\npub struct Wrap<T> { pub inner: T }\n",
            ),
        ],
    );
    let engine = ws.engine();
    let graph = engine.inspect_graph(View::Disk, InspectScope::Project, false);
    assert_eq!(
        graph.analysis.active_rules,
        [
            "max_avoidable_padding(4)",
            "size(Particle <= 40)",
            "size(shapes::* <= 16)",
            "size(Option<Box<Node>> <= 8)",
            "size(Node <= 24)",
            "size(Pair <= 8)",
            "size(Nowhere <= 8)",
        ]
    );
    let found: Vec<String> = graph
        .violations
        .iter()
        .map(|v| {
            let file = v.file.as_deref().unwrap_or("-");
            // where a type of the core library is declared is not this test's to say
            let line = if file.starts_with("core/") { 0 } else { v.line.unwrap_or(0) };
            format!("{} | {} | {file}:{line}", v.rule, v.message)
        })
        .collect();
    assert_eq!(
        found,
        [
            "max_avoidable_padding(4) | `root::Particle` has 8 bytes of padding that another field order avoids (limit 4): \
             as `pos, mass, id, alive, kind` it takes 40 bytes instead of 48 | src/main.ebe:3",
            "size(Particle <= 40) | `root::Particle` takes 48 bytes (limit 40); with its fields as `pos, mass, id, alive, kind` \
             it takes 40: a million of them are kept | src/main.ebe:3",
            "size(shapes::* <= 16) | `shapes::Line` takes 32 bytes (limit 16) | src/shapes/shapes.ebe:3",
            "size(Option<Box<Node>> <= 8) | `Option<Box<Node>>` takes 16 bytes (limit 8) | core/option.ebe:0",
            "size(Pair <= 8) | `root::Pair` has no one size to hold to 8 bytes: layout depends on A, B | src/main.ebe:19",
            "size(Nowhere <= 8) | `[[inspect.rules.size]]` names a type that was not found: `Nowhere`: cannot find type `Nowhere` \
             (read as `src/main.ebe` reads it) | -:0",
        ],
        "{found:#?}"
    );
}
