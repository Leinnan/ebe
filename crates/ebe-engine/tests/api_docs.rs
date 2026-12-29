//! What `ebe doc` describes: the public items of the project's own packages.

mod common;

use common::Workspace;
use ebe_engine::{DocItem, DocKind, DocPackage, DocPiece, DocScope, Docs, View};

const APP: &str = "[package]\nname = \"app\"\nversion = \"1.2.0\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n\n[lints]\ndead-code = \"allow\"\n";

const GEO: &str = r#"
#[copy]
pub struct Point { pub x: i32, pub y: i32 }
"#;

const MAIN: &str = r#"//! Draws shapes.

use shapes;

/// How many shapes fit on a page.
pub const LIMIT: i32 = 10;

const HIDDEN: i32 = 1;

fn main() {
    println("{}", shapes::unit().area() as i32 + HIDDEN);
}
"#;

const SHAPES: &str = r#"//! Shapes and their sizes.
//!
//! Everything is measured in metres.

use geo::Point;

/// A round shape.
///
/// ```
/// let c = Circle::new(1.0);
/// if c.area() > 3.0 {
///     println("big");
/// }
/// ```
#[copy]
pub struct Circle {
    /// Distance from the centre to the edge.
    pub radius: f64,
    id: u32,
}

impl Circle {
    pub fn new(radius: f64) -> Circle { Circle { radius: radius, id: 0 } }

    /// The space it covers.
    pub fn area(&self) -> f64 { self.radius * self.radius * 3.14 }

    fn secret(&self) -> u32 { self.id }
}

/// What can be drawn.
pub enum Shape {
    /// Nothing at all.
    Empty,
    Round(Circle),
    Box {
        /// Left to right.
        w: f64,
        h: f64,
    },
}

#[copy]
pub enum Level { Low = 1, Mid, High = 10 }

pub struct Marker;

pub struct Sealed { key: u64 }

struct Internal { value: i32 }

/// The circle of radius one.
pub fn unit() -> Circle { Circle::new(1.0) }

pub fn pick<T>(shapes: &Vec<Shape>, at: Point, fallback: T) -> Option<T> {
    if shapes.len() as i32 > at.x { Some(fallback) } else { None }
}

fn helper() -> Internal { Internal { value: 0 } }

#[test]
pub fn unit_has_an_area() { assert(unit().area() > 3.0); }
"#;

const EXTRA: &str = "//! More of the same package.\n\npub fn extra() {}\n";

fn docs() -> Docs {
    let ws = Workspace::with_manifest(
        APP,
        &[
            ("src/main.ebe", MAIN),
            ("src/shapes/shapes.ebe", SHAPES),
            ("src/shapes/zz_extra.ebe", EXTRA),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            ("deps/geo/src/geo.ebe", GEO),
        ],
    );
    let engine = ws.engine();
    let problems: Vec<_> =
        engine.diagnostics(View::Disk).into_iter().filter(|(_, d)| !d.is_empty()).collect();
    assert!(problems.is_empty(), "{problems:?}");
    engine.docs(View::Disk)
}

fn text(pieces: &[DocPiece]) -> String {
    pieces.iter().map(|p| p.text.as_str()).collect()
}

/// The pieces that are links, as `text -> package/kind.name`.
fn links(pieces: &[DocPiece]) -> Vec<String> {
    pieces
        .iter()
        .filter_map(|p| {
            let link = p.link.as_ref()?;
            Some(format!("{} -> {}/{:?}.{}", p.text, link.package, link.kind, link.name))
        })
        .collect()
}

fn item<'a>(package: &'a DocPackage, name: &str) -> &'a DocItem {
    package.items.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("no item `{name}`"))
}

fn names(items: &[DocItem]) -> Vec<&str> {
    items.iter().map(|i| i.name.as_str()).collect()
}

#[test]
fn only_the_projects_own_packages_and_their_public_items() {
    let docs = docs();
    assert_eq!(docs.name, "app");
    assert_eq!(docs.version.as_deref(), Some("1.2.0"));
    let paths: Vec<&str> = docs.packages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["", "shapes"]);

    let root = &docs.packages[0];
    assert_eq!(root.doc.as_deref(), Some("Draws shapes."));
    assert_eq!(names(&root.items), ["LIMIT"]);
    let limit = item(root, "LIMIT");
    assert_eq!(limit.kind, DocKind::Const);
    assert_eq!(text(&limit.signature), "pub const LIMIT: i32 = 10");
    assert_eq!(limit.doc.as_deref(), Some("How many shapes fit on a page."));

    // the file named after the package says what it is about; the others speak for themselves
    let shapes = &docs.packages[1];
    assert_eq!(
        shapes.doc.as_deref(),
        Some("Shapes and their sizes.\n\nEverything is measured in metres.")
    );
    let files: Vec<(&str, Option<&str>)> =
        shapes.files.iter().map(|f| (f.path.as_str(), f.doc.as_deref())).collect();
    assert_eq!(
        files,
        [
            ("src/shapes/shapes.ebe", None),
            ("src/shapes/zz_extra.ebe", Some("More of the same package."))
        ]
    );
    assert_eq!(
        names(&shapes.items),
        ["Circle", "Level", "Marker", "Sealed", "Shape", "extra", "pick", "unit"]
    );
}

#[test]
fn types_show_what_is_public_about_them() {
    let docs = docs();
    let shapes = &docs.packages[1];

    let circle = item(shapes, "Circle");
    assert_eq!(circle.kind, DocKind::Struct);
    assert_eq!(
        text(&circle.signature),
        "#[copy]\npub struct Circle {\n    pub radius: f64,\n    /* private fields */\n}"
    );
    assert_eq!(
        circle.doc.as_deref(),
        Some(
            "A round shape.\n\n```\nlet c = Circle::new(1.0);\nif c.area() > 3.0 {\n    println(\"big\");\n}\n```"
        )
    );
    assert_eq!(circle.fields.len(), 1);
    assert_eq!(text(&circle.fields[0].signature), "radius: f64");
    assert_eq!(circle.fields[0].doc.as_deref(), Some("Distance from the centre to the edge."));
    // methods come in the order they are written, without the private ones
    assert_eq!(names(&circle.methods), ["new", "area"]);
    assert_eq!(text(&circle.methods[0].signature), "pub fn new(radius: f64) -> Circle");
    assert_eq!(links(&circle.methods[0].signature), ["Circle -> shapes/Struct.Circle"]);
    assert_eq!(text(&circle.methods[1].signature), "pub fn area(&self) -> f64");
    assert_eq!(circle.methods[1].doc.as_deref(), Some("The space it covers."));

    let shape = item(shapes, "Shape");
    assert_eq!(shape.kind, DocKind::Enum);
    assert_eq!(
        text(&shape.signature),
        "pub enum Shape {\n    Empty,\n    Round(Circle),\n    Box { w: f64, h: f64 },\n}"
    );
    assert_eq!(links(&shape.signature), ["Circle -> shapes/Struct.Circle"]);
    let variants: Vec<String> = shape.variants.iter().map(|v| text(&v.signature)).collect();
    assert_eq!(variants, ["Empty", "Round(Circle)", "Box { w: f64, h: f64 }"]);
    assert_eq!(shape.variants[0].doc.as_deref(), Some("Nothing at all."));
    assert_eq!(shape.variants[2].fields[0].doc.as_deref(), Some("Left to right."));

    assert_eq!(
        text(&item(shapes, "Level").signature),
        "#[copy]\npub enum Level {\n    Low = 1,\n    Mid,\n    High = 10,\n}"
    );
    assert_eq!(text(&item(shapes, "Marker").signature), "pub struct Marker;");
    assert_eq!(
        text(&item(shapes, "Sealed").signature),
        "pub struct Sealed { /* private fields */ }"
    );
}

#[test]
fn signatures_link_to_the_types_that_are_documented() {
    let docs = docs();
    let shapes = &docs.packages[1];
    let unit = item(shapes, "unit");
    assert_eq!(text(&unit.signature), "pub fn unit() -> Circle");
    assert_eq!(unit.doc.as_deref(), Some("The circle of radius one."));

    // `Vec`, `Option` and the dependency's `Point` have no page here
    let pick = item(shapes, "pick");
    assert_eq!(
        text(&pick.signature),
        "pub fn pick<T>(shapes: &Vec<Shape>, at: Point, fallback: T) -> Option<T>"
    );
    assert_eq!(links(&pick.signature), ["Shape -> shapes/Enum.Shape"]);
}

#[test]
fn the_core_library_and_dependencies_can_be_documented_too() {
    let ws = common::Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n",
        &[
            ("src/main.ebe", "use geo;\n\nfn main() {\n    println(\"{}\", geo::size());\n}\n"),
            ("deps/geo/ebe.toml", "[package]\nname = \"geo\"\n"),
            ("deps/geo/src/geo.ebe", "/// How big.\npub fn size() -> i32 { 1 }\n"),
        ],
    );
    let engine = ws.engine();
    let paths = |scope: DocScope| {
        engine.docs_of(View::Disk, scope).packages.into_iter().map(|p| p.path).collect::<Vec<_>>()
    };
    assert_eq!(paths(DocScope::Project), [""]);
    assert_eq!(paths(DocScope::WithDependencies), ["", "geo"]);
    let core = engine.docs_of(View::Disk, DocScope::Core);
    assert_eq!(core.name, "core");
    assert!(
        core.packages.iter().all(|p| p.path == "core" || p.path.starts_with("core/")),
        "{:?}",
        core.packages.iter().map(|p| &p.path).collect::<Vec<_>>()
    );
    let root = core.packages.iter().find(|p| p.path == "core").expect("the core package");
    assert!(root.items.iter().any(|i| i.name == "Vec"));
}

const MEASURE: &str = r#"//! Things that can be measured.

/// What has a size.
pub trait Measure: Clone {
    /// The size.
    fn size(&self) -> f64;

    /// Twice the size.
    fn double(&self) -> f64 {
        self.size() * 2.0
    }
}

/// A square.
#[copy]
pub struct Square {
    pub side: f64,
}

impl Measure for Square {
    fn size(&self) -> f64 {
        self.side * self.side
    }
}

/// The bigger size of two.
pub fn bigger<M: Measure>(a: M, b: M) -> f64 {
    if a.size() > b.size() { a.size() } else { b.size() }
}

/// The sizes of all of them.
pub fn sizes<I: Iterator<Item = Square>>(all: I) -> Vec<f64> {
    all.map(|s| s.size()).collect()
}

/// Where this runs.
#[cfg(family = "unix")]
pub fn here() -> str {
    "unix"
}

/// Where this runs.
#[cfg(family = "windows")]
pub fn here() -> str {
    "windows"
}
"#;

fn measured() -> Docs {
    let manifest = "[package]\nname = \"app\"\n\n[lints]\ndead-code = \"allow\"\n";
    let ws = Workspace::with_manifest(
        manifest,
        &[
            (
                "src/main.ebe",
                "use measure;\n\nfn main() {\n    println(\"{}\", measure::here());\n}\n",
            ),
            ("src/measure/measure.ebe", MEASURE),
        ],
    );
    let engine = ws.engine();
    let problems: Vec<_> =
        engine.diagnostics(View::Disk).into_iter().filter(|(_, d)| !d.is_empty()).collect();
    assert!(problems.is_empty(), "{problems:?}");
    engine.docs(View::Disk)
}

#[test]
fn traits_list_their_methods_and_impls() {
    let docs = measured();
    let measure = docs.packages.iter().find(|p| p.path == "measure").expect("the package");
    let tr = item(measure, "Measure");
    assert_eq!(tr.kind, DocKind::Trait);
    assert_eq!(
        text(&tr.signature),
        "pub trait Measure: Clone {\n    fn size(&self) -> f64;\n    fn double(&self) -> f64 { ... }\n}"
    );
    assert_eq!(tr.doc.as_deref(), Some("What has a size."));
    assert_eq!(names(&tr.methods), ["size", "double"]);
    assert_eq!(tr.methods.iter().map(|m| m.provided).collect::<Vec<_>>(), [false, true]);
    assert_eq!(text(&tr.methods[1].signature), "fn double(&self) -> f64");
    assert_eq!(tr.methods[1].doc.as_deref(), Some("Twice the size."));
    // who implements it, linked
    assert_eq!(tr.implementors.len(), 1);
    assert_eq!(text(&tr.implementors[0].signature), "impl Measure for Square");
    assert_eq!(
        links(&tr.implementors[0].signature),
        ["Measure -> measure/Trait.Measure", "Square -> measure/Struct.Square"]
    );
    assert_eq!(tr.implementors[0].ty_link.as_ref().map(|l| l.name.as_str()), Some("Square"));

    // and the type says what it implements
    let square = item(measure, "Square");
    let impls: Vec<String> = square.impls.iter().map(|i| text(&i.signature)).collect();
    assert_eq!(impls, ["impl Measure for Square"]);
    assert_eq!(
        square.impls[0].trait_link.as_ref().map(|l| (l.name.as_str(), l.kind)),
        Some(("Measure", DocKind::Trait))
    );
    assert_eq!(
        square.impls[0].source.as_ref().map(|s| (s.file.as_str(), s.line)),
        Some(("src/measure/measure.ebe", 20))
    );
}

#[test]
fn signatures_keep_their_bounds_and_say_where_they_are() {
    let docs = measured();
    let measure = docs.packages.iter().find(|p| p.path == "measure").expect("the package");
    let bigger = item(measure, "bigger");
    assert_eq!(text(&bigger.signature), "pub fn bigger<M: Measure>(a: M, b: M) -> f64");
    assert_eq!(links(&bigger.signature), ["Measure -> measure/Trait.Measure"]);
    let sizes = item(measure, "sizes");
    assert_eq!(
        text(&sizes.signature),
        "pub fn sizes<I: Iterator<Item = Square>>(all: I) -> Vec<f64>"
    );

    let source = bigger.source.as_ref().expect("a source");
    assert_eq!((source.file.as_str(), source.line), ("src/measure/measure.ebe", 27));
    assert_eq!(item(measure, "Measure").source.as_ref().map(|s| s.line), Some(4));

    // the one `here` the build keeps, with the condition it is kept under
    let here = item(measure, "here");
    let family = if cfg!(windows) { "windows" } else { "unix" };
    assert_eq!(here.cfg, [format!("family = \"{family}\"")]);
    assert!(bigger.cfg.is_empty());
}

#[test]
fn built_in_types_have_pages_of_their_methods() {
    let ws = Workspace::single("fn main() {\n    println(\"{}\", \"a\".len());\n}\n");
    let core = ws.engine().docs_of(View::Disk, DocScope::Core);
    let root = core.packages.iter().find(|p| p.path == "core").expect("the core package");
    let s = item(root, "str");
    assert_eq!(s.kind, DocKind::Prim);
    assert_eq!(text(&s.signature), "str");
    assert!(s.doc.is_some());
    assert!(s.methods.iter().any(|m| m.name == "trim"), "{:?}", names(&s.methods));
    let slice = item(root, "slice");
    assert_eq!(text(&slice.signature), "[T]");
    assert!(!slice.methods.is_empty());
    // a signature that names a built-in type with a page links to it
    let starts = s.methods.iter().find(|m| m.name == "split_once").expect("split_once");
    assert!(text(&starts.signature).contains("<P: Pattern>"), "{}", text(&starts.signature));
    assert!(
        links(&starts.signature).iter().any(|l| l == "str -> core/Prim.str"),
        "{:?}",
        links(&starts.signature)
    );
    // traits of the core library have pages and say who implements them
    let clone = item(root, "Clone");
    assert_eq!(clone.kind, DocKind::Trait);
    assert!(!clone.implementors.is_empty());
    assert_eq!(core.libraries.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["core"]);
    assert!(core.packages.iter().all(|p| p.library == "core"));
}

#[test]
fn the_libraries_a_project_can_use_are_documented_together() {
    let ws = Workspace::with_manifest(
        "[package]\nname = \"app\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n",
        &[
            ("src/main.ebe", "use geo;\n\nfn main() {\n    println(\"{}\", geo::size());\n}\n"),
            (
                "deps/geo/ebe.toml",
                "[package]\nname = \"geo\"\nversion = \"0.3.0\"\ndescription = \"Points and sizes.\"\n",
            ),
            ("deps/geo/README.md", "# geo\n"),
            ("deps/geo/src/geo.ebe", "/// How big.\npub fn size() -> Vec<i32> { Vec::new() }\n"),
        ],
    );
    let engine = ws.engine();
    let docs = engine.docs_of(View::Disk, DocScope::Libraries);
    assert!(docs.packages.iter().all(|p| !p.path.is_empty()), "no package of the project's own");
    assert!(docs.packages.iter().any(|p| p.path == "core"));
    let geo = docs.packages.iter().find(|p| p.path == "geo").expect("the dependency");
    assert_eq!(geo.library, "geo");
    // a dependency's signature links to the core library's pages
    assert_eq!(
        links(&item(geo, "size").signature),
        ["Vec -> core/Struct.Vec", "i32 -> core/Prim.i32"]
    );
    let names: Vec<&str> = docs.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["core", "geo"]);
    let lib = &docs.libraries[1];
    assert_eq!(lib.version.as_deref(), Some("0.3.0"));
    assert_eq!(lib.description.as_deref(), Some("Points and sizes."));
    assert_eq!(lib.dir.as_deref(), Some("deps/geo"));
    assert_eq!(lib.readme.as_deref(), Some("# geo\n"));

    let all = engine.docs_of(View::Disk, DocScope::All);
    assert!(
        all.packages.iter().any(|p| p.path.is_empty())
            && all.packages.iter().any(|p| p.path == "core")
    );
    assert_eq!(
        all.libraries.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["", "core", "geo"]
    );

    // the description travels from the daemon as JSON
    let json = serde_json::to_string(&docs).unwrap();
    assert_eq!(serde_json::from_str::<Docs>(&json).unwrap(), docs);
}
