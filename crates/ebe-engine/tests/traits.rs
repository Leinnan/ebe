mod common;

use common::{Workspace, errors, render, run_workspace};

fn assert_contains(output: &str, needle: &str) {
    assert!(output.contains(needle), "expected `{needle}` in:\n{output}");
}

fn workspace_errors(ws: &Workspace) -> String {
    let result = ws.engine().build();
    assert!(result.output.is_none(), "expected the build to fail");
    render(&ws.root, &result)
}

#[test]
fn impls_are_checked_against_the_trait() {
    let out = errors(
        r#"
trait Shape {
    fn area(&self) -> f64;
    fn name(&self) -> str;
    fn grow<T>(&mut self, by: T);
}

struct Circle { r: f64 }
struct Square { side: f64 }

impl Shape for Circle {
    fn area(self) -> f64 { 0.0 }
    fn name(&self) -> String { String::new() }
    fn grow(&mut self, by: f64) {}
    fn aera(&self) -> f64 { 0.0 }
}

impl Shape for Square {
    fn area(&self) -> f64 { 0.0 }
}

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":12: Error: `area` does not match the trait: `Shape` declares it as `fn area(&self) -> f64`",
    );
    assert_contains(
        &out,
        ":13: Error: `name` does not match the trait: `Shape` declares it as `fn name(&self) -> str`",
    );
    assert_contains(
        &out,
        ":14: Error: `grow` does not match the trait: `Shape` declares it as `fn grow<T>(&mut self, by: T)`",
    );
    assert_contains(
        &out,
        ":15: Error: `aera` is not a method of trait `Shape`; did you mean `area`?",
    );
    assert_contains(&out, ":18: Error: the impl of `Shape` for `Square` is missing `name`, `grow`");
}

#[test]
fn trait_declarations_and_impl_heads_are_checked() {
    let out = errors(
        r#"
trait Shape {
    fn area(&self) -> f64;
    fn area(&self) -> f64;
    pub fn name(&self) -> str;
}

struct Circle { r: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 0.0 }
    fn area(&self) -> f64 { 1.0 }
    fn name(&self) -> str { "" }
}
impl Circle for Shape {}
impl Missing for Circle {}
impl<T> Shape for T {}
impl<T> Shape for Option<bool> {}
impl Shape for &Circle {}
impl Shape<i32> for f64 {}

fn takes(s: Shape) {}
fn free(self) {}

fn main() {
    let x = Shape;
}
"#,
    );
    assert_contains(&out, ":4: Error: method `area` is declared more than once");
    assert_contains(
        &out,
        ":5: Error: a method of a trait is as visible as the trait; remove `pub`",
    );
    assert_contains(&out, ":12: Error: method `area` is defined more than once");
    assert_contains(&out, ":15: Error: `Circle` is a type, not a trait");
    assert_contains(&out, ":16: Error: cannot find trait `Missing`");
    assert_contains(&out, ":17: Error: a trait is implemented for one type at a time");
    assert_contains(
        &out,
        ":18: Error: type parameter `T` does not appear in the type the impl is for",
    );
    assert_contains(
        &out,
        ":19: Error: a trait can be implemented for a struct, an enum, a built-in type",
    );
    assert_contains(&out, ":20: Error: trait `Shape` takes 0 type arguments but 1 was supplied");
    assert_contains(&out, ":22: Error: `Shape` is a trait, not a type");
    assert_contains(
        &out,
        ":23: Error: `self` parameter is only allowed in methods inside an `impl` block or a trait",
    );
    assert_contains(&out, ":26: Error: `Shape` is a trait, not a value");
}

#[test]
fn calls_that_no_impl_answers() {
    let out = errors(
        r#"
trait Shape {
    fn area(&self) -> f64;
    fn unit() -> Self;
}
trait Solid {
    fn area(&self) -> f64;
}

struct Circle { r: f64 }
struct Cube { side: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 1.0 }
    fn unit() -> Circle { Circle { r: 1.0 } }
}
impl Shape for Cube {
    fn area(&self) -> f64 { 6.0 }
    fn unit() -> Cube { Cube { side: 1.0 } }
}
impl Solid for Cube {
    fn area(&self) -> f64 { 6.0 }
}

fn main() {
    let c = Circle { r: 1.0 };
    let cube = Cube { side: 1.0 };
    c.perimeter();
    1.5.area();
    Shape::area(&2);
    Shape::unit();
    Shape::volume(&c);
    cube.area();
    c.unit();
}
"#,
    );
    assert_contains(&out, ":28: Error: no method `perimeter` found for type `Circle`");
    assert_contains(&out, ":29: Error: no method `area` found for type `f64`");
    assert_contains(&out, ":30: Error: `i32` does not implement `Shape`");
    assert_contains(
        &out,
        ":31: Error: cannot tell which type's `unit` is meant; name the type, as in `Type::unit(..)`",
    );
    assert_contains(&out, ":32: Error: trait `Shape` has no method named `volume`");
    assert_contains(
        &out,
        ":33: Error: `area` is a method of both `Shape` and `Solid` here; say which one, as in `Shape::area(..)`",
    );
    assert_contains(
        &out,
        ":34: Error: `unit` is an associated function, not a method; call it as `Circle::unit(..)`",
    );
}

#[test]
fn a_trait_must_be_in_scope_to_call_its_methods() {
    let shapes = r#"
pub trait Shape {
    fn area(&self) -> f64;
}
pub struct Circle { pub r: f64 }
impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
}
trait Hidden { fn secret(&self) -> i32; }
"#;
    let ws = Workspace::new(&[
        ("src/shapes/shapes.ebe", shapes),
        (
            "src/main.ebe",
            r#"
use shapes::Circle;

fn main() {
    let c = Circle { r: 1.0 };
    println("{}", c.area());
}
"#,
        ),
    ]);
    let out = workspace_errors(&ws);
    assert_contains(&out, "src/main.ebe:6: Error: no method `area` found for type `Circle`");

    ws.write("src/main.ebe", "use shapes::Hidden;\nfn main() {}\n");
    assert_contains(
        &workspace_errors(&ws),
        "src/main.ebe:1: Error: `Hidden` is private to package `shapes`",
    );
}

#[test]
fn two_impls_for_one_type_conflict() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
struct Pair<A, B> { a: A, b: B }

impl Shape for i32 { fn area(&self) -> f64 { 1.0 } }
impl Shape for i32 { fn area(&self) -> f64 { 2.0 } }
impl<T> Shape for Vec<T> { fn area(&self) -> f64 { 1.0 } }
impl Shape for Vec<i32> { fn area(&self) -> f64 { 2.0 } }
impl<T> Shape for Pair<T, i32> { fn area(&self) -> f64 { 1.0 } }
impl<T> Shape for Pair<bool, T> { fn area(&self) -> f64 { 2.0 } }
impl Shape for Pair<u8, u8> { fn area(&self) -> f64 { 3.0 } }

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":6: Error: conflicting implementations of `Shape` for `i32`\n  note at line 5: the other implementation",
    );
    assert_contains(&out, ":8: Error: conflicting implementations of `Shape` for `Vec<i32>`");
    assert_contains(&out, ":10: Error: conflicting implementations of `Shape` for `Pair<bool, T>`");
    assert!(!out.contains(":11:"), "{out}");
}

#[test]
fn impls_in_different_packages_conflict() {
    let ws = Workspace::new(&[
        ("src/shapes/shapes.ebe", "pub trait Shape { fn area(&self) -> f64; }\n"),
        (
            "src/a/a.ebe",
            "use shapes::Shape;\nimpl Shape for bool { fn area(&self) -> f64 { 1.0 } }\npub fn a() {}\n",
        ),
        (
            "src/b/b.ebe",
            "use shapes::Shape;\n\nimpl Shape for bool { fn area(&self) -> f64 { 2.0 } }\npub fn b() {}\n",
        ),
        ("src/main.ebe", "use a;\nuse b;\nfn main() { a::a(); b::b(); }\n"),
    ]);
    let out = workspace_errors(&ws);
    assert_contains(
        &out,
        "src/b/b.ebe:3: Error: conflicting implementations of `Shape` for `bool`: the other one is in `src/a/a.ebe`",
    );
}

#[test]
fn a_dependency_does_not_see_the_impls_of_the_project() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"lib\" }\n",
        &[
            ("lib/ebe.toml", "[package]\nname = \"lib\"\n"),
            (
                "lib/src/lib.ebe",
                r#"
pub trait Shape { fn area(&self) -> f64; }
pub fn of_number() -> f64 { 2.area() }
"#,
            ),
            (
                "src/main.ebe",
                r#"
use lib;
use lib::Shape;
impl Shape for i32 { fn area(&self) -> f64 { 1.0 } }
fn main() { println("{} {}", 4.area(), lib::of_number()); }
"#,
            ),
        ],
    );
    let out = workspace_errors(&ws);
    assert_contains(&out, "lib/src/lib.ebe:3: Error: no method `area` found for type `i32`");

    // the other way round is how it is meant: the project uses what the dependency implements
    ws.write(
        "lib/src/lib.ebe",
        r#"
pub trait Shape { fn area(&self) -> f64; }
impl Shape for i32 { fn area(&self) -> f64 { 1.5 } }
pub fn of_number() -> f64 { 2.area() }
"#,
    );
    ws.write(
        "src/main.ebe",
        "use lib;\nuse lib::Shape;\nfn main() { println(\"{} {}\", 4.area(), lib::of_number()); }\n",
    );
    assert_eq!(run_workspace(&ws).stdout, "1.5 1.5\n");
}

#[test]
fn generic_traits_and_associated_types_are_checked() {
    let out = errors(
        r#"
trait Iter { type Item; fn next(&mut self) -> Option<Item>; }
trait Scale<By> { fn scale(self, by: By) -> Self; }
trait Twice { type Item; type Item; }

struct Counter { n: i32 }
struct Words {}
struct Broken {}
struct Holder<I> { first: I::Item }

impl Iter for Counter { type Item = i32; fn next(&mut self) -> Option<i32> { None } }
impl Iter for Words { type Item = str; fn next(&mut self) -> Option<str> { None } }
impl Iter for Broken { type Itme = i32; fn next(&mut self) -> Option<bool> { None } }
impl Iter<Item = i32> for i32 { fn next(&mut self) -> Option<i32> { None } }
impl Scale<f64> for Counter { fn scale(self, by: f64) -> Counter { self } }
impl Scale<i32> for Counter { fn scale(self, by: i32) -> Counter { self } }
impl Scale for Words { fn scale(self, by: i32) -> Words { self } }

fn sum<I: Iter<Item = i32>>(it: I) -> i32 { 0 }
fn item<T>(t: &T) -> T::Item { panic("no") }
fn named<I: Iter<Itme = i32>>(it: I) {}
fn scaled<T: Scale<bool>>(t: T) {}

fn main() {
    sum(Words {});
    Counter { n: 1 }.scale("x");
    Counter { n: 1 }.scale(panic("which"));
    scaled(Counter { n: 1 });
    let x: bool = Counter { n: 1 }.next();
}
"#,
    );
    assert_contains(&out, ":4: Error: `Item` is declared more than once");
    assert_contains(
        &out,
        ":9: Error: `I` has no associated type `Item`: no bound on `I` names a trait that declares one",
    );
    assert_contains(
        &out,
        ":13: Error: `Itme` is not an associated type of trait `Iter`; did you mean `Item`?",
    );
    assert_contains(&out, ":13: Error: the impl of `Iter` is missing `type Item = ..;`");
    assert_contains(
        &out,
        ":14: Error: an impl says what an associated type is in its body: `type Item = ..;`",
    );
    assert_contains(&out, ":17: Error: trait `Scale` takes 1 type argument but 0 were supplied");
    assert_contains(&out, ":20: Error: `T` has no associated type `Item`");
    assert_contains(
        &out,
        ":21: Error: trait `Iter` has no associated type `Itme`; did you mean `Item`?",
    );
    assert_contains(
        &out,
        ":25: Error: `Words` implements `Iter` with `Item = str`, not `Item = i32`, which `sum` asks of `I`",
    );
    assert_contains(&out, ":26: Error: `Counter` does not implement `Scale<str>`");
    assert_contains(
        &out,
        ":27: Error: cannot tell which `Scale` of `Counter` is meant here: more than one fits; give the types involved",
    );
    assert_contains(
        &out,
        ":28: Error: `Counter` does not implement `Scale<bool>`, which `scaled` asks of `T`",
    );
    assert_contains(&out, ":29: Error: mismatched types: expected `bool`, found `Option<i32>`");
}

#[test]
fn bounds_are_checked_where_generic_code_is_used() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; fn unit() -> Self; }
trait Named { fn name(&self) -> str; }
struct Circle { r: f64 }
struct Blob {}
impl Shape for Circle { fn area(&self) -> f64 { 1.0 } fn unit() -> Circle { Circle { r: 1.0 } } }
impl<T: Shape> Shape for Vec<T> { fn area(&self) -> f64 { 0.0 } fn unit() -> Vec<T> { Vec::new() } }
impl<T: Named> Named for Option<T> { fn name(&self) -> str { "" } }

fn total<T: Shape>(items: &Vec<T>) -> f64 { 0.0 }
fn both<T: Shape + Named, U>(a: &T, b: U) where U: Named {}
struct Holder<T> { item: T }
impl<T: Shape> Holder<T> { fn area(&self) -> f64 { self.item.area() } }

fn main() {
    let blobs: Vec<Blob> = Vec::new();
    total(&blobs);
    blobs.area();
    Shape::area(&blobs);
    both(&Circle { r: 1.0 }, 3);
    Holder { item: 5 }.area();
    let f: fn(&Vec<i32>) -> f64 = total;
    let nested: Vec<Vec<Blob>> = Shape::unit();
    Some(Blob {}).name();
}
"#,
    );
    assert_contains(
        &out,
        ":17: Error: `Blob` does not implement `Shape`, which `total` asks of `T`",
    );
    assert_contains(
        &out,
        ":18: Error: `Blob` does not implement `Shape`, which `area` asks of `T`",
    );
    assert_contains(
        &out,
        ":19: Error: `Vec<Blob>` does not implement `Shape`: `Blob` does not implement `Shape`",
    );
    assert_contains(
        &out,
        ":20: Error: `Circle` does not implement `Named`, which `both` asks of `T`",
    );
    assert_contains(&out, ":20: Error: `i32` does not implement `Named`, which `both` asks of `U`");
    assert_contains(&out, ":21: Error: `i32` does not implement `Shape`, which `area` asks of `T`");
    assert_contains(
        &out,
        ":22: Error: `i32` does not implement `Shape`, which `total` asks of `T`",
    );
    assert_contains(
        &out,
        ":23: Error: `Vec<Vec<Blob>>` does not implement `Shape`: `Blob` does not implement `Shape`",
    );
    assert_contains(
        &out,
        ":24: Error: `Blob` does not implement `Named`, which `name` asks of `T`",
    );
}

#[test]
fn generic_code_is_checked_against_its_bounds() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; fn unit() -> Self; }
trait Solid { fn area(&self) -> f64; fn volume(&self) -> f64; }
trait Named { fn name(&self) -> str; }

fn no_bound<T>(s: &T) -> f64 { s.area() }
fn no_bound_static<T>() -> T { T::unit() }
fn no_bound_path<T>(s: &T) -> f64 { Shape::area(s) }
fn other_bound<T: Named>(s: &T) -> f64 { s.volume() }
fn two<T: Shape + Solid>(s: &T) -> f64 { s.volume() + s.area() }
fn fine<T: Shape + Solid>(s: &T) -> f64 { Shape::area(s) + Solid::area(s) }
fn needs<T: Shape>(s: &T) -> f64 { 0.0 }
fn forwards<T: Named>(s: &T) -> f64 { needs(s) }
fn assoc<T: Shape>(s: &T) -> f64 { s.unit() }
fn value<T: Shape>(s: &T) -> f64 { let f: fn(&T) -> f64 = Shape::area; f(s) }
fn unknown<T: Shape>() { T::missing(); }

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":6: Error: no method `area` found for type `T`; add the bound `T: Shape`",
    );
    assert_contains(
        &out,
        ":7: Error: no function named `unit` found for type `T`; add the bound `T: Shape`",
    );
    assert_contains(
        &out,
        ":8: Error: `T` is not known to implement `Shape`; add the bound `T: Shape`",
    );
    assert_contains(
        &out,
        ":9: Error: no method `volume` found for type `T`; add the bound `T: Solid`",
    );
    assert_contains(
        &out,
        ":10: Error: `area` is a method of both `Shape` and `Solid` here; say which one, as in `Shape::area(..)`",
    );
    assert!(!out.contains(":11:"), "{out}");
    assert_contains(&out, ":13: Error: `T` does not implement `Shape`, which `needs` asks of `T`");
    assert_contains(
        &out,
        ":14: Error: `unit` is an associated function, not a method; call it as `T::unit(..)`",
    );
    assert_contains(
        &out,
        ":15: Error: a method of `Shape` cannot be used as a value for a type parameter",
    );
    assert_contains(&out, ":16: Error: no function named `missing` found for type `T`");
}

#[test]
fn impls_must_keep_the_traits_promises() {
    let out = errors(
        r#"
trait Named { fn name(&self) -> str; }
trait Shape: Named {
    fn area(&self) -> f64;
    fn fits<T: Named>(&self, other: &T) -> bool;
    fn twice(&self) -> f64 { self.missing() }
}
trait A: B {}
trait B: C {}
trait C: A {}

struct Circle { r: f64 }
struct Wrap<T> { item: T }

impl Shape for Circle {
    fn area(&self) -> f64 { 1.0 }
    fn fits<T>(&self, other: &T) -> bool { true }
}
impl Named for i32 { fn name(&self) -> str { "int" } }
impl<T> Named for Wrap<T> { fn name(&self) -> str { "wrap" } }
impl<T: Named> Shape for Wrap<T> {
    fn area(&self) -> f64 { 2.0 }
    fn fits<U: Named>(&self, other: &U) -> bool { self.item.name() == other.name() }
}

fn main() {}
"#,
    );
    assert_contains(&out, ":6: Error: no method `missing` found for type `Self`");
    assert_contains(&out, ":8: Error: trait `A` is its own supertrait");
    assert_contains(&out, ":9: Error: trait `B` is its own supertrait");
    assert_contains(&out, ":10: Error: trait `C` is its own supertrait");
    assert_contains(
        &out,
        ":15: Error: `Circle` does not implement `Named`, which every type that implements `Shape` has to",
    );
    assert_contains(
        &out,
        ":17: Error: `fits` does not match the trait: `Shape` declares it as `fn fits<T: Named>(&self, other: &T) -> bool`",
    );
    assert!(!out.contains(":21:") && !out.contains(":23:"), "{out}");
}

#[test]
fn an_added_impl_rechecks_only_the_code_that_asked() {
    let ws = Workspace::new(&[
        (
            "src/shapes/shapes.ebe",
            "pub trait Shape { fn area(&self) -> i32; }\npub struct Circle { pub r: i32 }\n\
             impl Shape for Circle { fn area(&self) -> i32 { self.r } }\n",
        ),
        ("src/shapes/more.ebe", "pub fn nothing() {}\n"),
        (
            "src/a/a.ebe",
            "use shapes::{Circle, Shape};\npub fn circle() -> i32 { Circle { r: 2 }.area() }\n",
        ),
        ("src/b/b.ebe", "use shapes::Shape;\npub fn number() -> i32 { 5.area() }\n"),
        (
            "src/main.ebe",
            "use a;\nuse b;\nfn main() { println(\"{} {}\", a::circle(), b::number()); }\n",
        ),
    ]);
    let engine = ws.engine();
    let first = engine.build();
    assert_contains(
        &render(&ws.root, &first),
        "src/b/b.ebe:2: Error: no method `area` found for type `i32`",
    );

    // the impl `b` was missing: `b` is looked at again, `a` and `main` are not
    let for_i32 =
        "pub fn nothing() {}\nimpl Shape for i32 { fn area(&self) -> i32 { *self * 2 } }\n";
    ws.write("src/shapes/more.ebe", for_i32);
    engine.reset_counters();
    let second = engine.build();
    assert!(!second.has_errors(), "{}", render(&ws.root, &second));
    let c = engine.counters();
    assert_eq!((c.parse, c.checked), (1, 2), "{c:?}");
    let run = std::process::Command::new(second.output.unwrap()).output().unwrap();
    assert_eq!(run.stdout, b"2 10\n");

    // an impl nobody asked about
    ws.write(
        "src/shapes/more.ebe",
        &format!("{for_i32}impl Shape for bool {{ fn area(&self) -> i32 {{ 1 }} }}\n"),
    );
    engine.reset_counters();
    let third = engine.build();
    assert!(!third.has_errors(), "{}", render(&ws.root, &third));
    let c = engine.counters();
    assert_eq!((c.parse, c.checked), (1, 1), "{c:?}");

    // and one that takes an answer away: what was found for `b` before the impl existed
    // holds again, so `b` is not even looked at
    ws.write("src/shapes/more.ebe", "pub fn nothing() {}\n");
    engine.reset_counters();
    let fourth = engine.build();
    assert_contains(
        &render(&ws.root, &fourth),
        "src/b/b.ebe:2: Error: no method `area` found for type `i32`",
    );
    let c = engine.counters();
    assert_eq!((c.parse, c.checked), (1, 1), "{c:?}");
}

#[test]
fn an_import_used_only_for_its_methods_is_not_unused() {
    let ws = Workspace::new(&[
        (
            "src/shapes/shapes.ebe",
            "pub trait Shape { fn area(&self) -> i32; }\nimpl Shape for i32 { fn area(&self) -> i32 { 1 } }\n",
        ),
        ("src/main.ebe", "use shapes::Shape;\nfn main() { println(\"{}\", 4.area()); }\n"),
    ]);
    let result = ws.engine().build();
    assert_eq!(render(&ws.root, &result), "");
}

#[test]
fn a_dependency_calls_the_methods_the_project_gives_its_types() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"lib\" }\n",
        &[
            ("lib/ebe.toml", "[package]\nname = \"lib\"\n"),
            (
                "lib/src/lib.ebe",
                r#"
pub trait Shape {
    fn area(&self) -> i32;
    fn doubled(&self) -> i32 { self.area() * 2 }
}

pub fn total<T: Shape>(items: &Vec<T>) -> i32 {
    let mut sum = 0;
    for item in &items { sum += item.doubled(); }
    sum
}

impl Shape for bool { fn area(&self) -> i32 { 1 } }
"#,
            ),
            (
                "src/main.ebe",
                r#"
use lib;
use lib::Shape;

struct Tile { side: i32 }
impl Shape for Tile { fn area(&self) -> i32 { self.side * self.side } }

fn main() {
    let mut tiles: Vec<Tile> = Vec::new();
    tiles.push(Tile { side: 2 });
    tiles.push(Tile { side: 3 });
    let mut flags: Vec<bool> = Vec::new();
    flags.push(true);
    println("{} {} {}", lib::total(&tiles), lib::total(&flags), true.doubled());
}
"#,
            ),
        ],
    );
    assert_eq!(run_workspace(&ws).stdout, "26 2 2\n");
}

#[test]
fn what_used_to_be_a_method_name_is_now_a_trait() {
    let out = errors(
        r#"
struct File { handle: *u8 }
struct Pair<A, B> { a: A, b: B }

impl File {
    fn drop(&mut self) {}
    fn clone(&self) -> File { File { handle: self.handle } }
    fn as_str(&self) -> str { "" }
    // a method that only shares the name is an ordinary method
    fn as_slice(&self, from: usize) -> [u8] { panic("{}", from) }
}
impl<A, B> Pair<A, B> {
    fn as_slice(&self) -> [A] { panic("no") }
    fn clone(&self) -> Pair<A, B> { panic("no") }
}

fn main() {}
"#,
    );
    assert_contains(
        &out,
        ":6: Error: a destructor is given by an impl of `Drop`: `impl Drop for File { fn drop(&mut self) { .. } }`",
    );
    assert_contains(
        &out,
        ":7: Error: what `.clone()` does is given by an impl of `Clone`: `impl Clone for File { fn clone(&self) -> Self { .. } }`",
    );
    assert_contains(
        &out,
        ":8: Error: the `str` a type can be seen as is given by an impl of `AsStr`",
    );
    assert!(!out.contains(":10:"), "{out}");
    assert_contains(
        &out,
        ":13: Error: the view a type can be indexed and looped over as is given by an impl of `AsSlice`: \
         `impl<A, B> AsSlice for Pair<A, B> { type Item = ..; fn as_slice(&self) -> [Item] { .. } }`",
    );
    assert_contains(
        &out,
        ":14: Error: what `.clone()` does is given by an impl of `Clone`: `impl<A, B> Clone for Pair<A, B>",
    );
}

#[test]
fn the_language_traits_have_rules_of_their_own() {
    let out = errors(
        r#"
use core::io;

struct Pair<A, B> { a: A, b: B }
#[copy]
struct Small { n: i32 }
struct Loose { n: i32 }
struct Handle { p: *u8 }
trait Marker {}

impl Fmt for i32 { fn fmt(&self, out: &mut String) {} }
impl Eq for io::Error { fn eq(&self, other: &io::Error) -> bool { true } }
impl<A> Eq for Pair<A, i32> { fn eq(&self, other: &Pair<A, i32>) -> bool { true } }
impl<A: Marker, B> Drop for Pair<A, B> { fn drop(&mut self) {} }
impl Clone for Small { fn clone(&self) -> Small { Small { n: 0 } } }
impl Drop for Small { fn drop(&mut self) {} }
impl Eq for Loose { fn eq(&self, other: &Loose) -> bool { true } }
impl Drop for Handle { fn drop(&mut self) {} }
impl Ord for Handle { fn cmp(&self, other: &Handle) -> bool { true } }

fn dup<T: Clone>(value: &T) -> T { value.clone() }

fn main() {
    let mut h = Handle { p: null() };
    h.drop();
    Drop::drop(&mut h);
    dup(&h);
    hash_of(&Loose { n: 1 }, 0);
    let mut keys: Map<Loose, i32> = Map::new();
    keys.insert(Loose { n: 1 }, 1);
}
"#,
    );
    let rule = "is implemented where the type is declared, for the type as a whole";
    assert_contains(&out, &format!(":11: Error: `Fmt` {rule}"));
    assert_contains(&out, &format!(":12: Error: `Eq` {rule}"));
    assert_contains(&out, &format!(":13: Error: `Eq` {rule}"));
    assert_contains(
        &out,
        ":14: Error: `Drop` is implemented where the type is declared, for the type as a whole and without bounds",
    );
    assert_contains(
        &out,
        ":15: Error: `#[copy]` type `Small` is cloned by copying it and cannot implement `Clone`",
    );
    assert_contains(&out, ":16: Error: `#[copy]` type `Small` cannot have a destructor");
    assert_contains(
        &out,
        ":19: Error: `cmp` does not match the trait: `Ord` declares it as `fn cmp(&self, other: &Self) -> Ordering`",
    );
    assert_contains(&out, ":25: Error: the destructor of `Handle` cannot be called explicitly");
    assert_contains(&out, ":26: Error: a destructor cannot be called explicitly");
    assert_contains(
        &out,
        ":27: Error: `Handle` does not implement `Clone`, which `dup` asks of `T`",
    );
    assert_contains(
        &out,
        ":28: Error: cannot hash a value of type `Loose`: `Loose` has an impl of `Eq` and none of `Hash`",
    );
}

#[test]
fn a_key_with_its_own_equality_needs_its_own_hash() {
    let out = errors(
        r#"
struct Loose { n: i32 }
impl Eq for Loose { fn eq(&self, other: &Loose) -> bool { true } }

fn main() {
    let mut keys: Map<Loose, i32> = Map::new();
    keys.insert(Loose { n: 1 }, 1);
}
"#,
    );
    assert_contains(
        &out,
        "cannot hash a value of type `Loose`: `Loose` has an impl of `Eq` and none of `Hash`, and equal values have to hash alike",
    );
}

#[test]
fn operators_are_checked() {
    let out = errors(
        r#"
#[copy]
struct V { x: f64 }
struct Grid { cells: Vec<i32> }
impl Add<V> for V { type Output = V; fn add(self, rhs: V) -> V { self } }
impl Mul<V> for V { type Output = f64; fn mul(self, rhs: V) -> f64 { 0.0 } }
impl Index<usize> for Grid { type Output = i32; fn index(&self, at: usize) -> &i32 { &self.cells[at] } }

fn sum<T>(a: T, b: T) -> T { a + b }
fn half<T: Add<T>>(a: T, b: T) -> T { a + b }

fn main() {
    let v = V { x: 1.0 };
    let mut grid = Grid { cells: Vec::new() };
    let a = v + 1.0;
    let b = v - v;
    let c = -grid;
    let mut d = v;
    d *= v;
    grid[0] = 1;
    let e = grid["x"];
    let f = "a" + "b";
    let g = true[0];
    let h = &v + v;
}
"#,
    );
    assert_contains(
        &out,
        ":9: Error: `T` is not known to implement `Add<T>`; add the bound `T: Add<T>`",
    );
    assert!(!out.contains(":9: Error: mismatched"), "{out}");
    assert_contains(&out, ":10: Error: mismatched types: expected `T`, found `T::Output`");
    // one impl of `Add` for `V`: its argument is what is expected
    assert_contains(&out, ":15: Error: mismatched types: expected `V`, found `f64`");
    assert_contains(&out, ":16: Error: `V` does not implement `Sub<V>`");
    assert_contains(&out, ":17: Error: `Grid` does not implement `Neg`");
    assert_contains(
        &out,
        ":19: Error: this assigns the result back to a `V`, and `Mul::mul` gives a `f64` here",
    );
    assert_contains(&out, ":20: Error: `Grid` does not implement `IndexMut<usize>`");
    assert_contains(&out, ":21: Error: mismatched types: expected `usize`, found `str`");
    assert_contains(&out, ":22: Error: `str` does not implement `Add<str>`");
    assert_contains(&out, ":23: Error: type `bool` cannot be indexed");
    assert_contains(&out, ":24: Error: `&V` does not implement `Add<V>`");
}

#[test]
fn iteration_is_checked() {
    let out = errors(
        r#"
struct Countdown { from: i32 }
impl Iterator for Countdown {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { None }
}
struct Plain {}

fn main() {
    let it = Countdown { from: 3 };
    for n in &it {}
    for n in (Plain {}) {}
    let mut numbers: Vec<i32> = Vec::new();
    numbers.map(|n| *n + 1);
    for (a, b) in (Countdown { from: 1 }) {}
    let fixed = Countdown { from: 2 };
    for n in &mut fixed {}
}
"#,
    );
    assert_contains(
        &out,
        ":11: Error: an iterator moves on as it is looped over: write `for x in &mut it`",
    );
    assert_contains(
        &out,
        ":12: Error: `Plain` cannot be iterated; expected a range, an array, a `[T]`, a type that implements `AsSlice`, or an `Iterator`",
    );
    assert_contains(
        &out,
        ":14: Error: no method `map` found for type `Vec<i32>`; it is a method of iterators: `.iter().map(..)`",
    );
    assert!(!out.contains(":11: Error: cannot borrow"), "{out}");
    assert_contains(
        &out,
        ":15: Error: mismatched pattern: expected `i32`, found a tuple of 2 elements",
    );
    assert_contains(&out, ":17: Error: cannot borrow as mutable `fixed`: it is not declared `mut`");

    let out = errors(
        r#"
struct Countdown { from: i32 }
impl Iterator for Countdown {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { None }
}
fn main() {
    let mut it = Countdown { from: 3 };
    for n in it { println("{}", n); }
    println("{}", it.next());
}
"#,
    );
    assert_contains(&out, ":10: Error: use of moved value `it`");
}

#[test]
fn trait_objects_are_checked() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; fn grow<T>(&self, by: T) -> f64 { 0.0 } fn copy(&self) -> Self; }
trait Plain { fn size(&self) -> usize; fn double(self) -> usize { 0 } }
trait Iter { type Item; fn next(&mut self) -> Option<Item>; }
struct Circle { r: f64 }
struct Other {}
impl Plain for Circle { fn size(&self) -> usize { 1 } }

extern "C" { fn takes(p: &dyn Plain); }

fn by_value(p: dyn Plain) {}
fn list(items: Vec<dyn Plain>) {}
fn open(it: &dyn Iter) {}

fn main() {
    let c = Circle { r: 1.0 };
    let a: &dyn Shape = &c;
    let b: &dyn Plain = &Other {};
    let p: &dyn Plain = &c;
    p.double();
    p.nothing();
    let q: &mut dyn Plain = &c;
    let same = p == p;
    hash_of(&p, 0);
}
"#,
    );
    assert_contains(&out, ":9: Error: parameter `p` of extern function `takes` must be");
    assert_contains(&out, "a pointer to a `dyn` value is two words, which C has no type for");
    assert_contains(
        &out,
        ":11: Error: a `dyn` value has no size of its own: it lives behind a pointer, as in `&dyn Plain` or `Box<dyn Plain>`",
    );
    assert_contains(&out, ":12: Error: a `dyn` value has no size of its own");
    assert_contains(
        &out,
        ":13: Error: `dyn Iter` has to say what `Item` is: `dyn Iter<Item = ..>`",
    );
    assert_contains(
        &out,
        ":17: Error: `Shape` cannot be used as `dyn Shape`: method `copy` of `Shape` cannot be called on it: it speaks of `Self`, the type that is not known",
    );
    assert_contains(
        &out,
        ":17: Error: `Circle` does not implement `Shape`, which it has to for a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":18: Error: `Other` does not implement `Plain`, which it has to for a `dyn Plain`",
    );
    assert_contains(
        &out,
        ":20: Error: `double` cannot be called on a `dyn Plain`: it takes `self` by value, and the value has no known size",
    );
    assert_contains(&out, ":21: Error: no method `nothing` found for type `dyn Plain`");
    assert_contains(
        &out,
        ":22: Error: mismatched types: expected `&mut dyn Plain`, found `&Circle`",
    );
    assert_contains(
        &out,
        ":23: Error: cannot compare values of type `&dyn Plain`: they hold a `dyn Plain`",
    );
    assert_contains(
        &out,
        ":24: Error: cannot hash a value of type `&dyn Plain`: it holds a `dyn Plain`",
    );
}

#[test]
fn boxes_and_unsized_parameters_are_checked() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
struct Other {}
impl Shape for Circle { fn area(&self) -> f64 { 1.0 } }

struct Holder<T: ?Sized> { value: *T }
fn keep<T: ?Sized>(value: T) {}
fn give<T: ?Sized>(value: &T) -> T { panic("no") }
fn size<T: ?Sized>(value: &T) -> usize { size_of::<T>() }
fn local<T: ?Sized>(value: &T) { let copy = unchecked { (value as *T).read() }; }
fn sized<T>(value: &T) -> usize { size_of::<T>() }
fn odd<T: ?Shape>(value: &T) {}

fn main() {
    let boxed: Box<dyn Shape> = Box::new(Other {});
    let shape: Box<dyn Shape> = Box::new(Circle { r: 1.0 });
    let copy = shape.clone();
    let same = shape == shape;
    let inner = shape.into_inner();
    sized(shape.as_ref());
    let direct = Box::<dyn Shape>::new(Circle { r: 1.0 });
    let list: Vec<dyn Shape> = Vec::new();
    unchecked { drop_in_place(shape.as_ref() as *dyn Shape); }
    drop_in_place(&shape as *Box<dyn Shape>);
}
"#,
    );
    assert_contains(
        &out,
        ":8: Error: `T` may be a `dyn` type, which has no size of its own: `value` has to be behind a pointer, as in `&T`",
    );
    assert_contains(
        &out,
        ":9: Error: `T` may be a `dyn` type, which has no size of its own: the result has to be behind a pointer",
    );
    assert_contains(
        &out,
        ":10: Error: `T` has no size of its own and cannot be used for the size of a type here",
    );
    assert_contains(
        &out,
        ":11: Error: `copy` would be a value of type `T`, which may be a `dyn` type",
    );
    assert_contains(&out, ":13: Error: `?` is only written in `T: ?Sized`");
    assert_contains(
        &out,
        ":16: Error: `Other` does not implement `Shape`, which it has to for a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":18: Error: cannot clone a value of type `Box<dyn Shape>`: it holds a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":19: Error: cannot compare values of type `Box<dyn Shape>`: they hold a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":20: Error: `dyn Shape` has no size of its own and cannot be used for `into_inner` here",
    );
    assert_contains(
        &out,
        ":21: Error: `dyn Shape` has no size of its own and cannot be used for `sized` here",
    );
    assert!(!out.contains(":8: Error: `value` would be"), "{out}");
    assert_contains(&out, ":22: Error: a `dyn` value has no size of its own");
    assert_contains(&out, ":23: Error: a `dyn` value has no size of its own");
    assert_contains(
        &out,
        ":25: Error: `drop_in_place` is only allowed inside an `unchecked` block",
    );
}

#[test]
fn trait_objects_inside_other_things() {
    let out = errors(
        "struct Holder<T: ?Sized> { value: T }\nstruct Fine<T: ?Sized> { value: *T }\nfn main() {}\n",
    );
    assert_contains(
        &out,
        ":1: Error: `T` may be a `dyn` type, which has no size of its own: a field holds it behind a pointer, as in `*T`",
    );
    assert!(!out.contains(":2:"), "{out}");
}

#[test]
fn a_dyn_pointer_is_only_made_where_one_is_expected() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
struct Square { side: f64 }
struct Plain {}
impl Shape for Circle { fn area(&self) -> f64 { self.r } }
impl Shape for Square { fn area(&self) -> f64 { self.side } }

fn pick(round: bool) -> Box<dyn Shape> {
    if round { Box::new(Circle { r: 1.0 }) } else { Box::new(Plain {}) }
}

fn main() {
    let circle = Circle { r: 1.0 };
    let square = Square { side: 2.0 };
    let alone = if circle.r > 0.5 { &circle } else { &square };
    let both = match 1 { 0 => Some(&circle), _ => Some(&square) };
    let array = [&circle, &square];
    let bad: Option<Box<dyn Shape>> = Some(Box::new(Plain {}));
    let worse: [&dyn Shape; 2] = [&circle, &Plain {}];
    let written: Option<Box<dyn Shape>> = Some::<Box<Circle>>(Box::new(Circle { r: 1.0 }));
    let number: (i32, &dyn Shape) = (1, 2);
    let fine: (Option<&dyn Shape>, [Box<dyn Shape>; 1]) = (Some(&circle), [Box::new(Square { side: 1.0 })]);
}
"#,
    );
    assert_contains(
        &out,
        ":10: Error: `Plain` does not implement `Shape`, which it has to for a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":16: Error: `if` and `else` have incompatible types: `&Circle` and `&Square`",
    );
    assert_contains(
        &out,
        ":17: Error: match arms have incompatible types: `Option<&Circle>` and `Option<&Square>`",
    );
    assert_contains(&out, ":18: Error: mismatched types: expected `&Circle`, found `&Square`");
    assert_contains(
        &out,
        ":19: Error: `Plain` does not implement `Shape`, which it has to for a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":20: Error: `Plain` does not implement `Shape`, which it has to for a `dyn Shape`",
    );
    assert_contains(
        &out,
        ":21: Error: mismatched types: expected `Option<Box<dyn Shape>>`, found `Option<Box<Circle>>`",
    );
    assert_contains(&out, ":22: Error: mismatched types: expected `&dyn Shape`, found `i32`");
    assert!(!out.contains(":23:"), "{out}");
    assert_eq!(out.matches(" Error: ").count(), 8, "{out}");
}

#[test]
fn pointers_to_dyn_values_are_not_plain_pointers() {
    let out = errors(
        r#"
trait Shape { fn area(&self) -> f64; }
struct Circle { r: f64 }
impl Shape for Circle { fn area(&self) -> f64 { self.r } }

fn main() {
    let circle = Circle { r: 1.0 };
    let thin = &circle as *Circle;
    let wide: *dyn Shape = thin;
    let made = thin as *dyn Shape;
    let number = wide as usize;
    let back = wide as *u8;
    unchecked {
        let value = *wide;
        wide.is_null();
        let moved = wide.add(1);
    }
}
"#,
    );
    assert_contains(&out, ":10: Error: cannot cast `*Circle` to `*dyn Shape`");
    assert_contains(&out, ":11: Error: cannot cast `*dyn Shape` to `usize`");
    assert!(!out.contains(":9:") && !out.contains(":12:"), "{out}");
    assert_contains(
        &out,
        ":14: Error: `value` would be a value of type `dyn Shape`, which has no size of its own",
    );
    assert_contains(
        &out,
        ":15: Error: `*dyn Shape` is a pointer to a value of a type that is only known when the program runs: it has no `is_null`",
    );
    assert_contains(
        &out,
        ":16: Error: `*dyn Shape` is a pointer to a value of a type that is only known when the program runs: it has no `add`",
    );
}

#[test]
fn p0_lang_trait_bounds_coherence_and_ord_pointer_checks() {
    let out = errors(
        r#"
struct Handle { p: *u8 }
impl Drop for Handle { fn drop(&mut self) {} }
struct Loose { n: i32 }
impl Eq for Loose { fn eq(&self, other: &Loose) -> bool { self.n == other.n } }
struct PtrWrap { p: *u8 }

fn need_clone<T: Clone>(_x: &T) {}
fn need_hash<T: Hash>(_x: &T) {}
fn need_ord<T: Ord>(_x: &T) {}

trait Scale<R> { fn scale(&self) -> R; }
trait Gen { type Out; }
struct Boxed {}
impl<I: Gen> Scale<I::Out> for Boxed { fn scale(&self) -> I::Out { panic("x") } }
impl Scale<i32> for Boxed { fn scale(&self) -> i32 { 1 } }

fn main() {
    let v: Vec<Handle> = Vec::new();
    need_clone(&v);
    let l = Loose { n: 1 };
    need_hash(&l);
    let a = PtrWrap { p: null() };
    let b = PtrWrap { p: null() };
    let _ = a < b;
    need_ord(&a);
}
"#,
    );
    assert_contains(&out, "does not implement `Clone`");
    assert_contains(&out, "does not implement `Hash`");
    assert_contains(&out, "ordering comparison is not supported for type `PtrWrap`");
    assert_contains(&out, "does not implement `Ord`");
    assert_contains(&out, "conflicting implementations of `Scale` for `Boxed`");
}

#[test]
fn p0_dyn_impl_matching_float_total_ord_hash_and_array_loops() {
    let ws = Workspace::new(&[(
        "src/main.ebe",
        r#"
trait Named { fn name(&self) -> str; }
struct Dog {}
impl Named for Dog { fn name(&self) -> str { "dog" } }

trait Wrap { fn label(&self) -> str; }
impl Wrap for Box<dyn Named> {
    fn label(&self) -> str { self.as_ref().name() }
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    Ord::cmp(&a, &b)
}

fn main() {
    let d: Box<dyn Named> = Box::new(Dog {});
    println("{}", d.label());

    // IEEE 754 total_cmp ordering for floats, including NaN and -0.0 / +0.0
    let nan = 0.0 / 0.0;
    let inf = 1.0 / 0.0;
    let ninf = -1.0 / 0.0;
    let nzero = -0.0;
    let pzero = 0.0;
    let mut xs = Vec::new();
    xs.push(nan);
    xs.push(inf);
    xs.push(1.0);
    xs.push(pzero);
    xs.push(nzero);
    xs.push(-1.0);
    xs.push(ninf);
    xs.sort();
    // (the sign of 0.0 / 0.0 differs between x86 and ARM, and between folding and running,
    // so where a NaN sorts against the infinities is not checked)
    println("{} {} {}", cmp_f64(ninf, -1.0) == Ordering::Less, cmp_f64(nzero, pzero) == Ordering::Less, cmp_f64(nan, nan) == Ordering::Equal);
    println("{}", hash_of(&nzero, 0) == hash_of(&pzero, 0));

    // Loop-based array Clone & Drop for a non-Copy array
    let arr = [
        String::from("a"),
        String::from("b"),
        String::from("c"),
        String::from("d"),
        String::from("e"),
        String::from("f"),
        String::from("g"),
        String::from("h"),
    ];
    let cloned = arr.clone();
    println("{} {}", cloned.len(), cloned[7]);
}
"#,
    )]);
    let out = common::run_workspace(&ws);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "dog\ntrue true true\ntrue\n8 h\n");
}

/// A bound is followed through as many impls as the type nests, well past the 32 it gave up
/// at; where it does give up, it says so and does not claim the type lacks the impl.
#[test]
fn a_bound_is_followed_through_deeply_nested_impls() {
    let nested = |levels: usize, inner: &str| {
        format!("{}{inner}{}", "W<".repeat(levels), ">".repeat(levels))
    };
    let program = |main: &str| {
        format!(
            "struct W<T> {{ t: T }}\n\
             trait Depth {{ fn depth() -> i32; }}\n\
             impl Depth for i32 {{ fn depth() -> i32 {{ 0 }} }}\n\
             impl<T: Depth> Depth for W<T> {{ fn depth() -> i32 {{ 1 + T::depth() }} }}\n\
             type A = {};\ntype B = {};\ntype P = {};\ntype Q = {};\ntype C = {};\n\
             fn main() {{\n{main}\n}}\n",
            nested(30, "i32"),
            nested(30, "A"),
            nested(100, "i32"),
            nested(100, "P"),
            nested(100, "Q"),
        )
    };
    // 60 levels: a type nested more than 64 deep is not instantiated at all
    let out = common::run(&program("    println(\"{} {}\", A::depth(), B::depth());"));
    assert_eq!(out.stdout, "30 60\n");
    let out = common::diagnostics(&program("    println(\"{}\", C::depth());"));
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("src/main.ebe:11: Error: cannot tell whether `W<W<"), "{out}");
    assert!(
        out.ends_with(
            "implements `Depth`: the impls that say so are nested more than 256 levels deep\n"
        ),
        "{out}"
    );
    // 34 adapters, each an impl that asks its inner iterator to be one
    let chain = format!(
        "fn main() {{\n    let v: Vec<i32> = (0..3){}.collect();\n    println(\"{{}}\", v);\n}}\n",
        ".map(|x| x + 1)".repeat(34)
    );
    assert_eq!(common::run(&chain).stdout, "[34, 35, 36]\n");
}

/// A full path through a package that is not imported says which `use` is missing, the
/// same in a signature and in a body.
#[test]
fn a_full_path_through_a_package_that_is_not_imported_names_the_use() {
    let out = common::diagnostics(
        r#"
struct S { a: core::sync::Arc<i32> }
fn pass(a: core::sync::Arc<i32>) -> i32 { 1 }
fn main() {
    let a: core::sync::Arc<i32> = core::sync::Arc::new(1);
    let text = core::json::to_string(&1);
}
"#,
    );
    assert_eq!(
        out,
        "src/main.ebe:2: Error: package `core::sync` is not imported; add `use core::sync;`\n\
         src/main.ebe:3: Error: package `core::sync` is not imported; add `use core::sync;`\n\
         src/main.ebe:5: Error: package `core::sync` is not imported; add `use core::sync;`\n\
         src/main.ebe:5: Error: package `core::sync` is not imported; add `use core::sync;`\n\
         src/main.ebe:6: Error: package `core::json` is not imported; add `use core::json;`\n"
    );
    let out = common::run(
        r#"
use core::sync;
struct S { a: core::sync::Arc<i32> }
fn pass(a: core::sync::Arc<i32>) -> core::sync::Arc<i32> { a }
fn main() {
    let s = S { a: core::sync::Arc::new(1) };
    println("{}", pass(s.a.clone()));
}
"#,
    );
    assert_eq!(out.stdout, "1\n");
}

#[test]
fn a_dyn_value_converts_to_a_supertrait_only() {
    let out = errors(
        r#"
trait Named { fn name(&self) -> str; }
trait Shape: Named { fn area(&self) -> f64; }

fn down(x: &dyn Named) -> &dyn Shape { x }

fn main() {}
"#,
    );
    assert_eq!(out.matches("Error:").count(), 1, "{out}");
    assert_contains(&out, ":5: Error: mismatched types: expected `&dyn Shape`, found `&dyn Named`");
    assert_contains(
        &out,
        "`Shape` is not a supertrait of `Named`, and a `dyn Named` value does not keep its type",
    );
}

#[test]
fn a_boxed_dyn_value_does_not_convert_to_an_unrelated_trait() {
    let out = errors(
        r#"
trait Named { fn name(&self) -> str; }
trait Shape: Named { fn area(&self) -> f64; }
trait Other {}

fn side(x: Box<dyn Shape>) -> Box<dyn Other> { x }

fn main() {}
"#,
    );
    assert_eq!(out.matches("Error:").count(), 1, "{out}");
    assert_contains(&out, "`Other` is not a supertrait of `Shape`");
}

#[test]
fn a_supertrait_that_fits_twice_needs_its_type_arguments() {
    let out = errors(
        r#"
trait Holds<T> { fn held(&self) -> T; }
trait Both: Holds<i32> + Holds<str> {}

fn take<T>(_h: &dyn Holds<T>) {}
fn pass(b: &dyn Both) { take(b); }

fn main() {}
"#,
    );
    assert_eq!(out.matches("Error:").count(), 1, "{out}");
    assert_contains(
        &out,
        "`Both` has more than one supertrait `Holds`, so write its type arguments",
    );
}
