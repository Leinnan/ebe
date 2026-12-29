//! Constants that traits declare and impls give.

mod common;

use common::{Workspace, errors, run_built, run_workspace};
use ebe_engine::{BuildOptions, BuildProfile, View};

/// The traits and types the table below reads from, in a package of their own.
const UNITS: &str = r#"const BASE: i32 = 100;

pub struct Info {
    pub size: i32,
    pub tag: str,
}

#[copy]
pub enum Kind {
    Small,
    Big(i32),
}

pub const fn twice(x: i32) -> i32 {
    x * 2
}

pub trait Named {
    const NAME: str = "shape";
}

pub trait Shape: Named {
    const SIDES: i32;
    const DOUBLE: i32 = Self::SIDES * 2;
    const SCALED: i32 = Self::SIDES * BASE;
    const INFO: Info = Info { size: Self::SIDES, tag: "s" };
    const KIND: Kind = Kind::Big(Self::SIDES);
    const DIMS: [i32; 3] = [1, Self::SIDES, 3];
    const WIDE: bool = Self::SIDES > 3;
    const RATIO: f64 = 1.5;
    const BYTES: usize = size_of::<Self>();
    const CALLED: i32 = twice(21);

    fn sides(&self) -> i32 {
        Self::SIDES
    }

    fn title(&self) -> str {
        Self::NAME
    }
}

pub fn double_of<T: Shape>() -> i32 {
    T::DOUBLE
}
"#;

const SHAPES: &str = r#"use app::units::{Info, Kind, Named, Shape, double_of};

pub struct Square {}
impl Named for Square {
    const NAME: str = "square";
}
impl Shape for Square {
    const SIDES: i32 = 4;
}

pub struct Tri {}
impl Named for Tri {}
impl Shape for Tri {
    const SIDES: i32 = 3;
    const DOUBLE: i32 = Self::SIDES + 100;
    const CALLED: i32 = 1;
}

pub struct Wrap<T> {
    v: T,
}
impl<T> Named for Wrap<T> {}
impl<T: Shape> Shape for Wrap<T> {
    const SIDES: i32 = T::SIDES + 10;
}

impl Named for i32 {}
impl Shape for i32 {
    const SIDES: i32 = 2;
}

trait Zeroed {
    const ZERO: Self;
}

pub struct Point {
    x: i32,
}
impl Zeroed for Point {
    const ZERO: Self = Self { x: 7 };
}

trait Container {
    type Item;
    const FIRST: Self::Item;

    fn first(&self) -> Self::Item {
        Self::FIRST
    }
}

pub struct Bytes {}
impl Container for Bytes {
    type Item = u8;
    const FIRST: u8 = 65;
}

trait Scale<T> {
    const FACTOR: T;
}
impl Scale<i64> for Square {
    const FACTOR: i64 = 7;
}

trait Other {
    const SIDES: i32 = 9;
}
pub struct Both {}
impl Named for Both {}
impl Shape for Both {
    const SIDES: i32 = 5;
}
impl Other for Both {}

const COUNT: i32 = Tri::DOUBLE + 1;
static TOTAL: i32 = Wrap::<Square>::DOUBLE + i32::SIDES;

struct Grid {
    cells: [u8; Tri::SIDES as usize],
}

fn name<T: Named>() -> str {
    T::NAME
}

fn through_supertrait<T: Shape>() -> str {
    T::NAME
}

fn whered<T>() -> i32
where
    T: Shape,
{
    T::DOUBLE + Shape::SIDES::<T>
}

fn block<T: Shape>() -> i32 {
    const { T::SIDES * 1000 + T::DOUBLE }
}

fn borrowed<T: Shape>() -> i32 {
    let value = &T::SIDES;
    *value
}

fn element<T: Shape>(i: usize) -> i32 {
    T::DIMS[i]
}

fn info<T: Shape>() -> String {
    let info = T::INFO;
    let big = match T::KIND {
        Kind::Big(n) => n,
        Kind::Small => 0,
    };
    format("{} {} {}", info.size, info.tag, big)
}

fn rest<T: Shape>() -> String {
    format("{} {} {} {} {}", T::WIDE, T::RATIO, T::BYTES, T::CALLED, T::SCALED)
}

fn zero<T: Zeroed>() -> T {
    T::ZERO
}

fn item<C: Container>() -> C::Item {
    C::FIRST
}

fn factor<T: Scale<i64>>() -> i64 {
    T::FACTOR
}

pub fn run() {
"#;

/// An expression and what it prints.
const TABLE: &[(&str, &str)] = &[
    ("Square::SIDES", "4"),
    ("Square::NAME", "square"),
    ("Tri::NAME", "shape"),
    ("Square::DOUBLE", "8"),
    ("Tri::DOUBLE", "103"),
    ("i32::DOUBLE", "4"),
    ("Wrap::<Tri>::SIDES", "13"),
    ("Wrap::<Tri>::DOUBLE", "26"),
    ("Wrap::<Wrap<i32>>::SIDES", "22"),
    ("(Square {}).sides()", "4"),
    ("(Wrap { v: Tri {} }).sides()", "13"),
    ("(Square {}).title()", "square"),
    ("name::<Square>()", "square"),
    ("through_supertrait::<Tri>()", "shape"),
    ("double_of::<Square>()", "8"),
    ("double_of::<Wrap<Square>>()", "28"),
    ("whered::<Square>()", "12"),
    ("Shape::SIDES::<Square>", "4"),
    ("Other::SIDES::<Both>", "9"),
    ("Shape::SIDES::<Both>", "5"),
    ("block::<Square>()", "4008"),
    ("block::<Tri>()", "3103"),
    ("borrowed::<Tri>()", "3"),
    ("element::<Square>(1)", "4"),
    ("element::<Wrap<Square>>(1)", "14"),
    ("Square::DIMS[1]", "4"),
    ("info::<Square>()", "4 s 4"),
    ("info::<Wrap<Tri>>()", "13 s 13"),
    ("Square::INFO.size", "4"),
    ("rest::<Square>()", "true 1.5 0 42 400"),
    ("rest::<Tri>()", "false 1.5 0 1 300"),
    ("Square::CALLED", "42"),
    ("zero::<Point>().x", "7"),
    ("Point::ZERO.x", "7"),
    ("item::<Bytes>()", "65"),
    ("(Bytes {}).first()", "65"),
    ("factor::<Square>()", "7"),
    ("COUNT", "104"),
    ("TOTAL", "30"),
    ("(Grid { cells: [0; 3] }).cells.len()", "3"),
    ("([0u8; Square::DOUBLE as usize]).len()", "8"),
    ("match 4 { Square::SIDES => \"four\", _ => \"other\" }", "four"),
    ("match 9 { Square::DOUBLE..=Tri::DOUBLE => \"within\", _ => \"outside\" }", "within"),
    ("dynamic(&Square {})", "4 square"),
];

#[test]
fn constants_are_read_wherever_a_type_is_known() {
    let mut shapes = SHAPES.to_string();
    for (expr, _) in TABLE {
        shapes.push_str(&format!("    println(\"{{}}\", {expr});\n"));
    }
    shapes.push_str(
        "    const_assert(Square::SIDES == 4);\n}\n\nfn dynamic(shape: &dyn Shape) -> String {\n    \
         format(\"{} {}\", shape.sides(), shape.title())\n}\n",
    );
    let ws = Workspace::new(&[
        ("src/main.ebe", "use app::shapes;\n\nfn main() {\n    shapes::run();\n}\n"),
        ("src/units/units.ebe", UNITS),
        ("src/shapes/shapes.ebe", &shapes),
    ]);
    let expected: String = TABLE.iter().map(|(_, shown)| format!("{shown}\n")).collect();
    let out = run_workspace(&ws);
    assert_eq!((out.stdout.as_str(), out.code), (expected.as_str(), 0), "{}", out.stderr);
    let release = BuildOptions { profile: BuildProfile::Release, ..BuildOptions::default() };
    assert_eq!(run_built(&ws, release), out);
}

#[test]
fn what_is_wrong_is_said_once_where_it_is_written() {
    let out = errors(
        "trait Shape {\n    const SIDES: i32;\n    const BIG: i32 = Self::SIDES * 1000000000;\n}\nstruct A {}\nimpl Shape for A {}\nstruct B {}\nimpl Shape for B {\n    const SIDE: i32 = 3;\n    const SIDES: i64 = 3;\n}\nstruct C {}\nimpl Shape for C {\n    const SIDES: i32 = 3000000;\n}\nfn main() {}\n",
    );
    assert_contains(&out, ":6: Error: the impl of `Shape` is missing `const SIDES: i32;`");
    assert_contains(
        &out,
        ":9: Error: `SIDE` is not a constant of trait `Shape`; did you mean `SIDES`?",
    );
    assert_contains(
        &out,
        ":10: Error: `SIDES` is a `i64` here, but trait `Shape` declares it as a `i32`",
    );
    assert_contains(
        &out,
        ":13: Error: `C::BIG`, from the default in `Shape`: constant out of range for `i32`",
    );

    let out = errors(
        "trait Shape {\n    const SIDES: i32;\n    const HALF: i32 = Self::WHOLE;\n    const WHOLE: i32 = Self::HALF;\n}\nstruct F {}\nimpl Shape for F {\n    const SIDES: i32 = G::SIDES;\n}\nstruct G {}\nimpl Shape for G {\n    const SIDES: i32 = F::SIDES;\n}\nfn main() {}\n",
    );
    assert_contains(&out, "constant `F::SIDES` depends on itself");
    assert_contains(&out, "constant `Self::HALF` depends on itself");

    // of a generic impl it is only known once a type is
    let out = errors(
        "trait Cycle {\n    const A: i32 = Self::B;\n    const B: i32 = Self::A;\n}\nstruct W<T> {\n    v: T,\n}\nimpl<T> Cycle for W<T> {}\nfn main() {\n    println(\"{}\", W::<u8>::A);\n}\n",
    );
    assert_contains(&out, ":10: Error: constant `A` depends on itself");

    let out = errors(
        "trait Shape {\n    const SIDES: i32;\n}\ntrait Other {\n    const SIDES: i32 = 9;\n}\nstruct H {}\nimpl Shape for H {\n    const SIDES: i32 = 1;\n}\nimpl Other for H {}\nfn f<T: Shape>() {\n    let a: [u8; T::SIDES as usize] = [0; 1];\n    let b = [0u8; T::SIDES as usize];\n    let c = T::SIDE;\n}\nfn g<T>() -> i32 {\n    T::SIDES\n}\nfn two<T: Shape + Other>() -> i32 {\n    T::SIDES\n}\nfn unsized_one<T: Shape + ?Sized>() -> i32 {\n    T::SIDES\n}\nfn main() {\n    let h = H {};\n    let d: &dyn Shape = &h;\n    println(\"{} {}\", H::SIDES, h.SIDES);\n    println(\"{} {}\", d.SIDES, Shape::SIDES);\n    println(\"{}\", Shape::SIDES::<i32>);\n}\n",
    );
    for expected in [
        ":13: Error: an array length cannot depend on a type parameter: `T::SIDES` is known only for a given type",
        ":14: Error: `T::SIDES` depends on a type parameter, so it is not known here; read it inside `const { .. }`",
        ":15: Error: no constant named `SIDE` found for type `T`; did you mean `SIDES`?",
        ":18: Error: no constant named `SIDES` found for type `T`; add the bound `T: Shape`",
        ":21: Error: `SIDES` is a constant of both `Shape` and `Other` here; say which one, as in `Shape::SIDES::<T>`",
        ":24: Error: `T` may be a `dyn` type, which has no constant `SIDES`; remove `?Sized` from `T`",
        ":29: Error: `SIDES` is a constant of both `Shape` and `Other` here; say which one, as in `Shape::SIDES::<H>`",
        ":29: Error: no field `SIDES` on type `H`; `SIDES` is a constant, so write `H::SIDES`",
        ":30: Error: no field `SIDES` on type `dyn Shape`; a `dyn Shape` value has no constants",
        ":30: Error: say which type's `SIDES` this is: write `Shape::SIDES::<Type>`, or `Type::SIDES`",
        ":31: Error: `i32` does not implement `Shape`",
    ] {
        assert_contains(&out, expected);
    }

    let out = errors(
        "trait Shape {\n    pub const SIDES: i32;\n    const NAME: str;\n    const NAME: str;\n}\nfn main() {}\n",
    );
    assert_contains(
        &out,
        ":2: Error: a constant of a trait is as visible as the trait; remove `pub`",
    );
    assert_contains(&out, ":4: Error: `NAME` is declared more than once");
}

#[test]
fn an_edited_value_reaches_the_files_that_read_it() {
    let units =
        "pub trait Vertex {\n    const FLOATS: i32;\n    const BYTES: i32 = Self::FLOATS * 4;\n}\n";
    let formats = |floats: u32| {
        format!(
            "use app::units::Vertex;\n\npub struct Flat {{}}\nimpl Vertex for Flat {{\n    const FLOATS: i32 = {floats};\n}}\n"
        )
    };
    let main = "use app::formats::Flat;\nuse app::units::Vertex;\n\nfn size<V: Vertex>() -> i32 {\n    V::BYTES\n}\n\nfn main() {\n    let buffer: [u8; Flat::BYTES as usize] = [0; 8];\n    println(\"{} {}\", buffer.len(), size::<Flat>());\n}\n";
    let ws = Workspace::new(&[
        ("src/main.ebe", main),
        ("src/units/units.ebe", units),
        ("src/formats/formats.ebe", &formats(2)),
    ]);
    let engine = ws.engine();
    let messages = |engine: &ebe_engine::Engine| {
        let found = engine.diagnostics(View::Disk);
        found.values().flatten().map(|d| d.message.clone()).collect::<Vec<_>>()
    };
    assert!(messages(&engine).is_empty());
    let built = engine.build();
    assert!(built.output.is_some(), "{}", common::render(&ws.root, &built));
    let run = |exe: std::path::PathBuf| {
        String::from_utf8_lossy(&std::process::Command::new(exe).output().unwrap().stdout)
            .into_owned()
    };
    assert_eq!(run(built.output.unwrap()), "8 8\n");

    ws.write("src/formats/formats.ebe", &formats(3));
    engine.sync_disk();
    let after = messages(&engine);
    assert!(after.iter().any(|m| m.contains("12") && m.contains("8")), "{after:?}");
    let cold = Workspace::new(&[
        ("src/main.ebe", main),
        ("src/units/units.ebe", units),
        ("src/formats/formats.ebe", &formats(3)),
    ]);
    assert_eq!(
        after,
        messages(&cold.engine()),
        "an engine that saw the edit agrees with a new one"
    );

    ws.write("src/main.ebe", &main.replace("[0; 8]", "[0; 12]"));
    engine.sync_disk();
    assert!(messages(&engine).is_empty());
    let built = engine.build();
    assert!(built.output.is_some(), "{}", common::render(&ws.root, &built));
    assert_eq!(run(built.output.unwrap()), "12 12\n");
}

fn assert_contains(out: &str, expected: &str) {
    assert!(out.contains(expected), "no `{expected}` in:\n{out}");
}
