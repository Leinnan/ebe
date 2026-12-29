//! What is only known once a generic function meets its types: the errors have a place, all
//! of them are reported, and a check finds them as a build does.

mod common;

use common::{Workspace, errors, run};
use ebe_engine::{Severity, View};

/// What a check of the workspace reports: `path:line: message` for each error, the lines
/// of a message that tell how the program gets there included.
fn check(ws: &Workspace) -> String {
    let engine = ws.engine();
    engine.sync_disk();
    let mut out = String::new();
    for (path, diags) in engine.diagnostics(View::Disk) {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for d in diags.iter().filter(|d| d.severity == Severity::Error) {
            let line = text[..(d.span.0 as usize).min(text.len())].matches('\n').count() + 1;
            let rel = path
                .strip_prefix(&ws.root)
                .unwrap_or(&path)
                .display()
                .to_string()
                .replace('\\', "/");
            out.push_str(&format!("{rel}:{line}: {}\n", d.message));
            for (span, note) in &d.notes {
                let line = text[..(span.0 as usize).min(text.len())].matches('\n').count() + 1;
                out.push_str(&format!("  note at line {line}: {note}\n"));
            }
        }
    }
    out
}

fn assert_contains(out: &str, wanted: &str) {
    assert!(out.contains(wanted), "expected {wanted:?} in:\n{out}");
}

const HANDLE: &str = r#"struct Handle { fd: i32 }
impl Drop for Handle { fn drop(&mut self) {} }

fn dup<T>(t: &T) -> T { t.clone() }
fn dup_twice<T>(t: &T) -> (T, T) { (dup(t), dup(t)) }

fn main() {
    let h = Handle { fd: 3 };
    let pair = dup_twice(&h);
    println("{}", pair.0.fd);
}
"#;

#[test]
fn an_error_found_at_instantiation_names_the_call_and_the_way_there() {
    let wanted = "src/main.ebe:9: Error: cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`\n  \
                  `main` needs `dup_twice<Handle>` at src/main.ebe:9\n  \
                  `dup_twice<Handle>` needs `dup<Handle>` at src/main.ebe:5\n  \
                  `dup<Handle>` needs to clone a `Handle` at src/main.ebe:4\n";
    assert_eq!(errors(HANDLE), wanted);
    // a check, which builds nothing, says the same
    let ws = Workspace::single(HANDLE);
    assert_eq!(check(&ws), wanted.replace(" Error:", ""));
    // and again, from what it kept; then not once the program is put right
    assert_eq!(check(&ws), wanted.replace(" Error:", ""));
    ws.write("src/main.ebe", &HANDLE.replace("impl Drop for Handle { fn drop(&mut self) {} }", ""));
    assert_eq!(check(&ws), "");
    ws.write("src/main.ebe", HANDLE);
    assert_eq!(check(&ws), wanted.replace(" Error:", ""));
}

#[test]
fn a_body_edit_keeps_an_instantiation_error_until_its_calls_change() {
    let base = r#"struct Handle { fd: i32 }
impl Drop for Handle { fn drop(&mut self) {} }

fn dup<T>(t: &T) -> T { t.clone() }

fn main() {
    let h = Handle { fd: 3 };
    let n = 0; // edit:body
    println("{}", h.fd + n);
}
"#;
    let ws = Workspace::single(base);
    let engine = ws.engine();
    let check = |ws: &Workspace, engine: &ebe_engine::Engine| {
        engine.sync_disk();
        let mut out = String::new();
        for (path, diags) in engine.diagnostics(View::Disk) {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for d in diags.iter().filter(|d| d.severity == Severity::Error) {
                let line = text[..(d.span.0 as usize).min(text.len())].matches('\n').count() + 1;
                let rel = path
                    .strip_prefix(&ws.root)
                    .unwrap_or(&path)
                    .display()
                    .to_string()
                    .replace('\\', "/");
                out.push_str(&format!("{rel}:{line}: {}\n", d.message));
            }
        }
        out
    };
    assert_eq!(check(&ws, &engine), "");
    // A call that cannot be made from this type is found when only this body changed.
    let bad = base.replace(
        "println(\"{}\", h.fd + n);",
        "let copy = dup(&h);\n    println(\"{}\", h.fd + copy.fd + n);",
    );
    ws.write("src/main.ebe", &bad);
    let found = check(&ws, &engine);
    assert_contains(&found, "cannot clone a value of type `Handle`");
    // Arithmetic between calls does not change what is instantiated, so the same error
    // stays without checking the generic body again.
    ws.write("src/main.ebe", &bad.replace("// edit:body", "// edit:body\n    let other = 1;"));
    assert_contains(&check(&ws, &engine), "cannot clone a value of type `Handle`");
    // Removing the call clears it.
    ws.write("src/main.ebe", base);
    assert_eq!(check(&ws, &engine), "");
}

#[test]
fn every_error_found_at_instantiation_is_reported() {
    let out = errors(
        r#"struct Handle { fd: i32 }
impl Drop for Handle { fn drop(&mut self) {} }

struct Plain { a: i32 }

struct Key { a: i32 }
impl Eq for Key { fn eq(&self, other: &Key) -> bool { self.a == other.a } }

trait Shape { fn sides(&self) -> i32; }
struct Square { side: i32 }
impl Shape for Square { fn sides(&self) -> i32 { 4 } }

fn dup<T>(t: &T) -> T { t.clone() }
fn describe<T>() -> usize { type_info::<Vec<T>>().size }
fn count<T>(t: T) -> usize {
    let mut keys: Map<Option<T>, i32> = Map::new();
    keys.insert(Some(t), 1);
    keys.len()
}
fn same<T: ?Sized>(a: &T, b: &T) -> bool { *a == *b }
fn deep<T>(t: T, n: i32) { if n > 0 { deep(Some(t), n - 1) } }

fn main() {
    let h = Handle { fd: 3 };
    let c = dup(&h);
    println("{}", c.fd);
    println("{}", describe::<Plain>());
    println("{}", count(Key { a: 1 }));
    let s: &dyn Shape = &Square { side: 1 };
    println("{}", same(s, s));
    deep(1, 3);
}
"#,
    );
    assert_contains(
        &out,
        "src/main.ebe:25: Error: cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`\n  \
         `main` needs `dup<Handle>` at src/main.ebe:25\n  \
         `dup<Handle>` needs to clone a `Handle` at src/main.ebe:13\n",
    );
    assert_contains(
        &out,
        "src/main.ebe:27: Error: cannot describe the type `Vec<Plain>`: `Plain` is not marked `#[reflect]`\n  \
         `main` needs `describe<Plain>` at src/main.ebe:27\n  \
         `describe<Plain>` needs the description of `Vec<Plain>` at src/main.ebe:14\n",
    );
    // through the core library: the way there goes through its files
    assert_contains(
        &out,
        "src/main.ebe:28: Error: cannot hash a value of type `Option<Key>`: `Key` has an impl of `Eq` and none of `Hash`",
    );
    assert_contains(
        &out,
        "\n  `main` needs `count<Key>` at src/main.ebe:28\n  `count<Key>` needs `Map<Option<Key>, i32>::insert` at src/main.ebe:17\n",
    );
    assert_contains(&out, " needs to hash a `Option<Key>` at core/map.ebe:");
    assert_contains(
        &out,
        "src/main.ebe:30: Error: cannot compare values of type `dyn Shape`: it holds a `dyn Shape`, a value of a type that is only known when the program runs\n  \
         `main` needs `same<dyn Shape>` at src/main.ebe:30\n  \
         `same<dyn Shape>` needs to compare two `dyn Shape` at src/main.ebe:20\n",
    );
    // a function that calls itself with a larger type each time uses itself at one place
    assert_contains(
        &out,
        "src/main.ebe:31: Error: reached the instantiation limit while instantiating `deep`: a generic function that calls itself with a larger type argument each time has no end\n  \
         `main` needs `deep<i32>` at src/main.ebe:31\n  \
         `deep<i32>` needs `deep<Option<i32>>` at src/main.ebe:21\n",
    );
    assert_eq!(out.matches(": Error: ").count(), 5, "{out}");
}

/// A check starts from all of the project's code: what a test or another package of the
/// project instantiates is found too, and reported where the code that is not generic is.
#[test]
fn a_check_finds_what_tests_and_other_packages_instantiate() {
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use tools;\n\nfn main() {\n    println(\"{}\", tools::twice(&1).0);\n}\n",
        ),
        (
            "src/tools/tools.ebe",
            "pub struct Handle { pub fd: i32 }\nimpl Drop for Handle { fn drop(&mut self) {} }\n\n\
             pub fn twice<T>(t: &T) -> (T, T) { (t.clone(), t.clone()) }\n",
        ),
        (
            "src/tools/tools_test.ebe",
            "#[test]\nfn handles_are_copied() {\n    let h = Handle { fd: 3 };\n    assert_eq(twice(&h).0.fd, 3);\n}\n",
        ),
    ]);
    assert_eq!(
        check(&ws),
        "src/tools/tools_test.ebe:4: cannot clone a value of type `Handle`: `Handle` has a destructor and no `impl Clone`\n  \
         `handles_are_copied` needs `twice<Handle>` at src/tools/tools_test.ebe:4\n  \
         `twice<Handle>` needs to clone a `Handle` at src/tools/tools.ebe:4\n"
    );
    // the program itself, which a build makes without its tests, is fine
    let result = ws.engine().build();
    assert!(result.output.is_some(), "{}", common::render(&ws.root, &result));
}

#[test]
fn a_method_named_through_its_trait_is_a_value() {
    let out = run(r#"trait Shape {
    fn sides(&self) -> i32;
    fn unit() -> Self;
}
struct Circle { r: f64 }
impl Shape for Circle {
    fn sides(&self) -> i32 { 0 }
    fn unit() -> Circle { Circle { r: 1.0 } }
}
struct Square { side: f64 }
impl Shape for Square {
    fn sides(&self) -> i32 { 4 }
    fn unit() -> Square { Square { side: 1.0 } }
}

fn count<T: Shape>(shapes: &Vec<T>) -> Vec<i32> { shapes.iter().map(Shape::sides).collect() }

fn main() {
    let mut circles: Vec<Circle> = Vec::new();
    circles.push(Circle { r: 1.0 });
    let sides: Vec<i32> = circles.iter().map(Shape::sides).collect();
    println("{}", sides);
    let f: |&Square| -> i32 = Shape::sides;
    let make: || -> Circle = Shape::unit;
    println("{} {}", f(&Square { side: 2.0 }), make().r);
    let mut squares: Vec<Square> = Vec::new();
    squares.push(Shape::unit());
    println("{} {}", count(&squares), count(&circles));
}
"#);
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, "[0]\n4 1.0\n[4] [0]\n");

    // the type has to show somewhere
    let out = errors(
        "trait Shape { fn unit() -> Self; }\nstruct Circle { r: f64 }\n\
         impl Shape for Circle { fn unit() -> Circle { Circle { r: 1.0 } } }\n\n\
         fn main() {\n    let make = Shape::unit;\n    make();\n}\n",
    );
    assert_contains(&out, "src/main.ebe:6: Error: ");
    assert!(!out.contains("cannot be instantiated"), "{out}");
}

const NAMED: &str = r#"trait Named { fn name(&self) -> str; }
impl Named for str { fn name(&self) -> str { *self } }

struct Q<T> { a: T }
"#;

#[test]
fn the_bounds_of_an_impl_of_a_language_trait_hold_where_it_is_used() {
    let eq = format!(
        "{NAMED}\nimpl<T: Named> Eq for Q<T> {{\n    fn eq(&self, other: &Q<T>) -> bool {{ self.a.name() == other.a.name() }}\n}}\n\n\
         fn main() {{\n    println(\"{{}}\", Q {{ a: \"ab\" }} == Q {{ a: \"ab\" }});\n    println(\"{{}}\", Q {{ a: 1 }} == Q {{ a: 1 }});\n}}\n"
    );
    let wanted = "src/main.ebe:12: Error: cannot compare values of type `Q<i32>`: the impl of `Eq` for it needs `i32` to implement `Named`\n  \
                  `main` needs to compare two `Q<i32>` at src/main.ebe:12\n";
    assert_eq!(errors(&eq), wanted);
    assert_eq!(check(&Workspace::single(&eq)), wanted.replace(" Error:", ""));
    // with the comparison that the bound does not allow gone, the other one runs
    let fine = eq.replace("    println(\"{}\", Q { a: 1 } == Q { a: 1 });\n", "");
    assert_eq!(run(&fine).stdout, "true\n");

    // printed and cloned as parts of something else, where the core library gets to them
    let fmt = format!(
        "{NAMED}\nimpl<T: Named> Fmt for Q<T> {{\n    fn fmt(&self, out: &mut String) {{ out.push_str(self.a.name()); }}\n}}\n\n\
         fn main() {{\n    let mut v: Vec<Q<i32>> = Vec::new();\n    v.push(Q {{ a: 1 }});\n    println(\"{{}}\", v);\n}}\n"
    );
    let out = errors(&fmt);
    assert_contains(
        &out,
        "src/main.ebe:13: Error: cannot print a value of type `Q<i32>`: the impl of `Fmt` for it needs `i32` to implement `Named`\n  \
         `main` needs to print a `Vec<Q<i32>>` at src/main.ebe:13\n",
    );
    assert_contains(&out, " needs to print a `Q<i32>` at core/fmt.ebe:");
    let clone = format!(
        "{NAMED}\nimpl<T: Named> Clone for Q<T> {{\n    fn clone(&self) -> Q<T> {{ panic(\"never\") }}\n}}\n\n\
         fn main() {{\n    let mut v: Vec<Q<i32>> = Vec::new();\n    v.push(Q {{ a: 1 }});\n    let w = v.clone();\n    println(\"{{}}\", w.len());\n}}\n"
    );
    let out = errors(&clone);
    assert_contains(
        &out,
        "src/main.ebe:13: Error: cannot clone a value of type `Q<i32>`: the impl of `Clone` for it needs `i32` to implement `Named`\n  \
         `main` needs to clone a `Vec<Q<i32>>` at src/main.ebe:13\n",
    );
    assert_contains(&out, " needs to clone a `Q<i32>` at core/vec.ebe:");
    for out in [errors(&eq), errors(&fmt), errors(&clone)] {
        assert!(!out.contains("internal error"), "{out}");
    }
}

#[test]
fn bounds_in_terms_of_the_language_traits_and_of_send_are_as_before() {
    let out = run(r#"use core::thread;

struct Pair<T> { a: T, b: T }
impl<T: Eq> Eq for Pair<T> {
    fn eq(&self, other: &Pair<T>) -> bool { self.a == other.a }
}
impl<T: Clone> Clone for Pair<T> {
    fn clone(&self) -> Pair<T> { Pair { a: self.a.clone(), b: self.a.clone() } }
}

struct Slot<T> { value: *T }
unchecked impl<T: Send> Send for Slot<T> {}

fn main() {
    let p = Pair { a: String::from("x"), b: String::from("y") };
    let q = p.clone();
    println("{} {}", p == q, q.b);
    let mut n = 5;
    let slot = Slot { value: &mut n as *i32 };
    let worker = thread::spawn_with(slot, |slot| unchecked { slot.value.read() } + 1);
    println("{}", worker.join());
}
"#);
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, "true x\n6\n");
}

#[test]
fn two_exports_of_one_name_are_an_error_where_they_are_written() {
    let out = errors(
        "#[export(\"dup\")] fn first() -> i32 { 1 }\n#[export(\"dup\")] fn second() -> i32 { 2 }\n\n\
         fn main() { println(\"{}\", first() + second()); }\n",
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Error: `dup` is exported twice\n  note at line 1: the other export of the name\n"
    );
    // in two files, and found by a check
    let ws = Workspace::new(&[
        (
            "src/main.ebe",
            "use tools;\n\n#[export(\"dup\")] fn first() -> i32 { 1 }\n\nfn main() { println(\"{}\", first() + tools::second()); }\n",
        ),
        ("src/tools/tools.ebe", "#[export(\"dup\")] pub fn second() -> i32 { 2 }\n"),
    ]);
    assert_eq!(
        check(&ws),
        "src/tools/tools.ebe:1: `dup` is exported twice: the other export is in `src/main.ebe`\n"
    );
    let result = ws.engine().build();
    assert!(
        result.output.is_none() && result.error.is_none(),
        "{}",
        common::render(&ws.root, &result)
    );
}

/// Two programs of one project are never linked together.
#[test]
fn two_programs_of_a_project_may_export_the_same_name() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"game\"\n\n[bin.editor]\npackage = \"editor\"\n\n[bin.viewer]\npackage = \"viewer\"\n",
        &[
            ("src/main.ebe", "fn main() {}\n"),
            (
                "src/editor/main.ebe",
                "#[export(\"entry\")] fn entry() -> i32 { 1 }\n\nfn main() { println(\"{}\", entry()); }\n",
            ),
            (
                "src/viewer/main.ebe",
                "#[export(\"entry\")] fn entry() -> i32 { 2 }\n\nfn main() { println(\"{}\", entry()); }\n",
            ),
        ],
    );
    assert_eq!(check(&ws), "");
    ws.write("src/shared/shared.ebe", "#[export(\"entry\")] pub fn entry() -> i32 { 3 }\n");
    ws.write("src/main.ebe", "use shared;\n\nfn main() { println(\"{}\", shared::entry()); }\n");
    let out = check(&ws);
    assert_contains(
        &out,
        "`entry` is exported twice: the other export is in `src/editor/main.ebe`",
    );
}
