//! Reflection: `#[reflect]`, `type_info`, and the `core::reflect` library on top of them. What
//! the compiler rejects, how descriptions are cached and defined, and what editors show; what
//! descriptions say and do when a program runs is tested in `tests/lang/src/reflection`.

mod common;

use common::{Workspace, errors, render, run_workspace};
use ebe_engine::Counters;
use ebe_ide::IdeEngine;

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

#[test]
fn attributes_on_fields_need_a_reflect_type() {
    let out = errors(
        r#"
struct Plain {
    #[rename("x")]
    a: i32,
}

enum Bare { #[label("one")] One }

#[reflect]
struct Marked {
    #[rename("x")]
    a: i32,
    #[copy]
    b: i32,
    #[range(1 + 2)]
    c: i32,
}

#[reflect]
fn not_a_type() {}

fn main() {}
"#,
    );
    assert_contains(&out, "src/main.ebe:3: Error: `#[rename]` has no effect here");
    assert_contains(&out, "the type must be marked `#[reflect]`");
    assert_contains(&out, "src/main.ebe:7: Error: `#[label]` has no effect here");
    assert_contains(&out, "src/main.ebe:13: Error: `#[copy]` is only allowed on structs and enums");
    assert_contains(
        &out,
        "src/main.ebe:15: Error: the arguments of `#[range(..)]` must be literals",
    );
    assert_contains(
        &out,
        "src/main.ebe:19: Error: `#[reflect]` is only allowed on structs and enums",
    );
    assert!(!out.contains("main.ebe:11"), "{out}");
}

#[test]
fn a_reflect_type_holds_only_types_that_can_be_described() {
    let out = errors(
        r#"
struct Hidden { n: i32 }

#[reflect]
struct Shown { n: i32 }

#[reflect]
struct Wrapper<T> { value: T }

#[reflect]
struct Bad {
    direct: Hidden,
    nested: Vec<Option<Hidden>>,
    behind: &Hidden,
}

#[reflect]
enum AlsoBad { One(Hidden), Two { items: [Hidden; 2] } }

trait Named { fn name(&self) -> str; }

#[reflect]
struct Fine {
    boxed: Box<Shown>,
    tree: Option<Box<Fine>>,
    sets: (Set<Shown>, SortedSet<i32>, Deque<Shown>, Heap<i32>, SortedMap<String, Shown>),
    named: &dyn Named,
    shown: Shown,
    many: Map<String, Vec<Shown>>,
    pair: (i32, Shown),
    wrapped: Wrapper<Shown>,
    raw: *Hidden,
    callback: fn(Hidden) -> Hidden,
    closure: |Hidden| -> bool,
    text: str,
}

#[reflect]
struct Boxes {
    hidden: Box<Hidden>,
    in_set: Set<Hidden>,
    in_map: SortedMap<String, Deque<Hidden>>,
    any: Option<Box<dyn Named>>,
}

fn main() {
    let info = type_info::<Box<dyn Named>>();
}
"#,
    );
    for field in ["hidden", "in_set", "in_map"] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:39: Error: `#[reflect]` type `Boxes` has a field that cannot be \
                 described: `{field}` holds a `Hidden`, which is not marked `#[reflect]`"
            ),
        );
    }
    assert_contains(
        &out,
        "src/main.ebe:39: Error: `#[reflect]` type `Boxes` has a field that cannot be described: `any` holds \
         a `Box` of a `dyn` value, whose type is only known when the program runs",
    );
    assert_contains(
        &out,
        "src/main.ebe:47: Error: cannot describe the type `Box<dyn Named>`: a `Box` of a `dyn` value holds a \
         type that is only known when the program runs",
    );
    for field in ["direct", "nested", "behind"] {
        assert_contains(
            &out,
            &format!(
                "src/main.ebe:11: Error: `#[reflect]` type `Bad` has a field that cannot be \
                 described: `{field}` holds a `Hidden`, which is not marked `#[reflect]`"
            ),
        );
    }
    assert_contains(&out, "src/main.ebe:18: Error: `#[reflect]` type `AlsoBad` has a field");
    assert_contains(&out, "`items` holds a `Hidden`");
    assert!(!out.contains("`Fine`"), "{out}");
}

#[test]
fn every_description_is_defined_by_one_object_file() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            r#"
use core::reflect::TypeInfo;
use shapes;
use shapes::Circle;

#[reflect]
struct Wrapper<T> { value: T }

#[reflect]
struct Node { name: String, kids: Vec<Node>, parent: *Node, best: Option<&Node> }

fn info_of<T>() -> &TypeInfo { type_info::<T>() }

fn of_value<T>(value: &T) -> &TypeInfo { type_info::<T>() }

fn main() {
    // the same type, however it is reached
    let direct = type_info::<Circle>();
    println("{} {} {}", direct.is(shapes::circle_info()), direct.is(info_of::<Circle>()),
        direct.is(of_value(&Circle { r: 1.0 })));
    println("{} {}", direct.is(type_info::<Wrapper<Circle>>().fields[0].ty),
        direct.is(type_info::<Vec<Circle>>().args[0]));

    // different types
    let ints = type_info::<Wrapper<i32>>();
    let texts = type_info::<Wrapper<String>>();
    println("{} {} {} {}", ints.is(texts), ints.name, texts.name, ints.id == texts.id);
    println("{}", type_info::<&i32>().is(type_info::<&mut i32>()));

    // a type that holds itself
    let node = type_info::<Node>();
    println("{} {}", node.fields[1].ty.args[0].is(node), node.fields[3].ty.args[0].args[0].is(node));

    // named by package, and numbered the same way in every build
    println("{} | {} | {}", direct.name, direct.path, type_info::<Vec<Circle>>().path);
    println("{} {}", direct.id, type_info::<i32>().id);
}
"#,
        ),
        (
            "src/shapes/circle.ebe",
            r#"
use core::reflect::TypeInfo;

#[reflect]
pub struct Circle { pub r: f64 }

pub fn circle_info() -> &TypeInfo { type_info::<Circle>() }
"#,
        ),
    ]);
    // what the program prints is checked in tests/lang/src/reflection/describe_test.ebe
    let out = run_workspace(&ws);
    assert_eq!(out.code, 0, "{}", out.stderr);

    // each description is defined by one object file, so its address identifies the type
    let obj = ws.objects();
    let mut defined: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&obj).unwrap() {
        let path = entry.unwrap().path();
        let listing = std::process::Command::new("nm").arg("-g").arg(&path).output().unwrap();
        for line in String::from_utf8_lossy(&listing.stdout).lines() {
            let mut parts = line.split_whitespace().rev();
            let (Some(name), Some(kind)) = (parts.next(), parts.next()) else { continue };
            if name.contains("_Etype_") && kind != "U" {
                defined.push(name.to_string());
            }
        }
    }
    assert!(defined.len() > 10, "{defined:?}");
    let total = defined.len();
    defined.sort();
    defined.dedup();
    assert_eq!(defined.len(), total, "a description is defined twice");
}

#[test]
fn only_reflect_types_can_be_described() {
    let out = errors(
        r#"
struct Hidden { n: i32 }

#[reflect]
struct Shown { n: i32 }

fn main() {
    let a = type_info::<Shown>();
    let b = type_info::<Hidden>();
    let c = type_info::<Vec<Option<Hidden>>>();
    let d = type_info();
    let e = type_info::<*Hidden>();
    let f = type_info::<Shown>(1);
}
"#,
    );
    assert_contains(
        &out,
        "src/main.ebe:9: Error: cannot describe the type `Hidden`: `Hidden` is not marked `#[reflect]`",
    );
    assert_contains(
        &out,
        "src/main.ebe:10: Error: cannot describe the type `Vec<Option<Hidden>>`: `Hidden` is not marked",
    );
    assert_contains(
        &out,
        "src/main.ebe:11: Error: `type_info` needs a type argument, as in `type_info::<T>()`",
    );
    assert!(!out.contains("main.ebe:8:") && !out.contains("main.ebe:12:"), "{out}");
    assert_contains(&out, "src/main.ebe:13: Error");

    // through a generic function the type is only known when the function is instantiated
    let out = errors(
        r#"
use core::reflect::TypeInfo;

struct Hidden { n: i32 }

fn describe<T>(value: &T) -> &TypeInfo { type_info::<T>() }

fn main() {
    println("{}", describe(&Hidden { n: 1 }).name);
}
"#,
    );
    assert_contains(
        &out,
        "src/main.ebe:9: Error: cannot describe the type `Hidden`: `Hidden` is not marked `#[reflect]`\n  \
         `main` needs `describe<Hidden>` at src/main.ebe:9\n  \
         `describe<Hidden>` needs the description of `Hidden` at src/main.ebe:6\n",
    );
}

#[test]
fn descriptions_are_cached_and_follow_the_type() {
    let main = |extra: &str| {
        format!(
            "#[reflect]\nstruct Config {{ name: String, {extra} }}\n\nfn main() {{\n    \
             for f in type_info::<Config>().fields {{ print(\"{{}}:{{}} \", f.name, f.ty.name); }}\n    \
             println(\"\");\n}}\n"
        )
    };
    let ws = Workspace::single(&main("port: u16"));
    let engine = ws.engine();
    let run = |engine: &ebe_engine::Engine| {
        let result = engine.build();
        let Some(exe) = &result.output else { panic!("{}", render(&ws.root, &result)) };
        String::from_utf8(std::process::Command::new(exe).output().unwrap().stdout).unwrap()
    };
    assert_eq!(run(&engine), "name:String port:u16 \n");

    // nothing changed: nothing is recomputed
    engine.reset_counters();
    assert_eq!(run(&engine), "name:String port:u16 \n");
    assert_eq!(engine.counters(), Counters::default());

    // the type changed: so does its description
    ws.write("src/main.ebe", &main("port: u32, verbose: bool"));
    engine.reset_counters();
    assert_eq!(run(&engine), "name:String port:u32 verbose:bool \n");
    assert!(engine.counters().instances >= 1, "{:?}", engine.counters());
}

#[test]
fn an_editor_shows_what_reflection_reads() {
    let main = r#"#[reflect]
struct Player {
    /// Shown on the scoreboard.
    #[json(rename = "player_name")]
    name: String,
    hp: i32,
}

#[reflect]
enum State {
    /// Standing still.
    Idle,
    Moving { dx: f32 },
}

fn main() {
    let p = Player { name: String::new(), hp: 1 };
    let s = State::Idle;
    println("{} {} {}", p.name, p.hp, type_info::<Player>().name);
}
"#;
    let ws = Workspace::single(main);
    let engine = ws.engine();
    let path = ws.path("src/main.ebe");
    let hover = |needle: &str| {
        let offset = main.rfind(needle).unwrap() as u32 + 1;
        engine.hover(&path, offset).map(|h| h.contents)
    };
    assert_eq!(
        hover("name, p.hp").as_deref(),
        Some(
            "```ebe\nname: String  // offset 0, size 24, align 8\n```\n\nShown on the scoreboard."
        )
    );
    assert_eq!(
        hover("hp, type_info").as_deref(),
        Some("```ebe\nhp: i32  // offset 24, size 4, align 4\n```")
    );
    assert_eq!(
        hover("Idle;").as_deref(),
        Some("```ebe\nState::Idle  // uses 4 of 8 bytes\n```\n\nStanding still.")
    );
    let builtin = hover("type_info::<Player>").unwrap();
    assert!(builtin.contains("the description of a `#[reflect]` type"), "{builtin}");
    let labels: Vec<String> = engine
        .completions(&path, main.rfind("type_info").unwrap() as u32 + 4)
        .into_iter()
        .map(|c| c.label)
        .collect();
    assert!(labels.iter().any(|l| l == "type_info"), "{labels:?}");
}

#[test]
fn an_attribute_of_a_type_needs_a_reflect_type() {
    let out = errors("#[about(\"x\")]\nstruct Plain { x: i32 }\nfn main() {}\n");
    assert!(out.contains("unknown attribute `about`"), "{out}");
}

/// `#[default]` on an array, which has no `Default`, is found when the type is compiled and
/// not when a document first leaves the field out.
#[test]
fn a_bare_default_on_an_array_field_is_an_error() {
    let out = common::diagnostics(
        r#"
#[reflect]
struct Grid {
    #[default]
    cells: [u16; 2],
    #[default]
    origin: (i32, f32),
}

fn main() {}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:3: Error: field `cells` of `Grid` is `#[default]`, but an array does not implement \
         `Default`; write the value in the attribute, or make the field an `Option`\n"
    );
}
