use ebe_doc_model::{DocItem, DocKind, DocLink, DocMember, DocPackage, DocPiece, Docs};

use super::*;

fn plain(text: &str) -> DocPiece {
    DocPiece { text: text.to_string(), link: None }
}

fn linked(text: &str, package: &str, kind: DocKind) -> DocPiece {
    DocPiece {
        text: text.to_string(),
        link: Some(DocLink { package: package.to_string(), name: text.to_string(), kind }),
    }
}

fn item(name: &str, kind: DocKind, signature: Vec<DocPiece>, doc: Option<&str>) -> DocItem {
    DocItem {
        name: name.to_string(),
        kind,
        signature,
        doc: doc.map(str::to_string),
        ..DocItem::default()
    }
}

fn member(name: &str, signature: &str, doc: Option<&str>) -> DocMember {
    DocMember {
        name: name.to_string(),
        signature: vec![plain(signature)],
        doc: doc.map(str::to_string),
        fields: Vec::new(),
    }
}

fn sample() -> Docs {
    let mut circle = item(
        "Circle",
        DocKind::Struct,
        vec![plain(
            "#[copy]\npub struct Circle {\n    pub radius: f64,\n    /* private fields */\n}",
        )],
        Some(
            "A round shape.\n\n```\nlet c = Circle::new(1.5); // big\n```\n\n```text\nlet <not> ebe\n```",
        ),
    );
    circle.fields = vec![member("radius", "radius: f64", Some("From the centre to the edge."))];
    circle.methods = vec![item(
        "grow",
        DocKind::Fn,
        vec![
            plain("pub fn grow(&self, by: f64) -> "),
            linked("Circle", "geometry/shapes", DocKind::Struct),
        ],
        Some("A larger circle."),
    )];
    let mut shape = item(
        "Shape",
        DocKind::Enum,
        vec![plain("pub enum Shape {\n    Empty,\n    Box { w: f64 },\n}")],
        None,
    );
    let mut boxed = member("Box", "Box { w: f64 }", None);
    boxed.fields = vec![member("w", "w: f64", Some("Left to right."))];
    shape.variants = vec![member("Empty", "Empty", Some("Nothing at all.")), boxed];
    let pick = item(
        "pick",
        DocKind::Fn,
        vec![
            plain("pub fn pick<T>(from: &Vec<"),
            linked("Shape", "geometry/shapes", DocKind::Enum),
            plain(">, label: str) -> Option<T>"),
        ],
        Some(
            "Choose *one*.\nSecond line.\n\n# Notes\n\n<script>alert(1)</script> and <b>bold</b>\n\n[site](https://example.com) [bad](javascript:alert(1))",
        ),
    );
    Docs {
        name: "app".to_string(),
        version: Some("1.2.0".to_string()),
        libraries: Vec::new(),
        packages: vec![
            DocPackage {
                path: String::new(),
                doc: Some("Draws shapes.".to_string()),
                library: String::new(),
                files: Vec::new(),
                items: vec![
                    item(
                        "LIMIT",
                        DocKind::Const,
                        vec![plain("pub const LIMIT: i32 = 10")],
                        Some("How many fit."),
                    ),
                    item(
                        "first",
                        DocKind::Fn,
                        vec![
                            plain("pub fn first() -> "),
                            linked("Circle", "geometry/shapes", DocKind::Struct),
                        ],
                        None,
                    ),
                ],
            },
            DocPackage {
                path: "geometry/shapes".to_string(),
                doc: Some("Shapes and their `sizes`.\n\nMore about them.".to_string()),
                items: vec![circle, shape, pick],
                ..DocPackage::default()
            },
        ],
        warnings: Vec::new(),
    }
}

fn page<'a>(pages: &'a [Page], path: &str) -> &'a str {
    &pages.iter().find(|p| p.path == path).unwrap_or_else(|| panic!("no page `{path}`")).contents
}

#[test]
fn a_page_for_every_package_and_type() {
    let pages = render(&sample());
    let paths: Vec<&str> = pages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "index.html",
            "geometry/shapes/index.html",
            "geometry/shapes/struct.Circle.html",
            "geometry/shapes/enum.Shape.html",
            "search-index.js",
            "search.js",
            "style.css",
        ]
    );

    let index = page(&pages, "index.html");
    assert!(index.contains("<title>app - app</title>"), "{index}");
    assert!(
        index.contains(
            "<span class=\"kind\">Package</span> app <span class=\"version\">1.2.0</span>"
        ),
        "{index}"
    );
    assert!(index.contains("<p>Draws shapes.</p>"), "{index}");
    // the other packages, with what their comment opens with
    assert!(
        index.contains("<a href=\"geometry/shapes/index.html\">geometry::shapes</a></td><td>Shapes and their <code>sizes</code>.</td>"),
        "{index}"
    );
    assert!(index.contains("<section class=\"item\" id=\"const.LIMIT\">"), "{index}");
    assert!(index.contains("<section class=\"item\" id=\"fn.first\">"), "{index}");
    assert!(index.contains("href=\"style.css\""), "{index}");
    assert!(!index.contains("no public items"), "{index}");
}

#[test]
fn links_are_relative_to_the_page_they_are_on() {
    let pages = render(&sample());
    // from the root package down
    let index = page(&pages, "index.html");
    assert!(
        index.contains("-&gt; <a href=\"geometry/shapes/struct.Circle.html\">Circle</a>"),
        "{index}"
    );

    // from two directories down: up to the top, then down again
    let shapes = page(&pages, "geometry/shapes/index.html");
    assert!(shapes.contains("<body data-root=\"../../\">"), "{shapes}");
    assert!(shapes.contains("href=\"../../style.css\""), "{shapes}");
    assert!(shapes.contains("<script src=\"../../search-index.js\"></script>"), "{shapes}");
    assert!(shapes.contains("<a class=\"project\" href=\"../../index.html\">app</a>"), "{shapes}");
    assert!(
        shapes.contains(
            "<a class=\"current\" href=\"../../geometry/shapes/index.html\">geometry::shapes</a>"
        ),
        "{shapes}"
    );
    assert!(
        shapes.contains(
            "<a href=\"struct.Circle.html\"><code>Circle</code></a></td><td>A round shape.</td>"
        ),
        "{shapes}"
    );
    assert!(
        shapes.contains("&lt;<a href=\"../../geometry/shapes/enum.Shape.html\">Shape</a>&gt;"),
        "{shapes}"
    );

    let circle = page(&pages, "geometry/shapes/struct.Circle.html");
    assert!(circle.contains("<a href=\"index.html\">Package geometry::shapes</a>"), "{circle}");
    assert!(circle.contains("<section class=\"item\" id=\"field.radius\">"), "{circle}");
    assert!(circle.contains("<section class=\"item\" id=\"method.grow\">"), "{circle}");

    let shape = page(&pages, "geometry/shapes/enum.Shape.html");
    assert!(shape.contains("<span class=\"kind\">Enum</span> Shape"), "{shape}");
    assert!(shape.contains("id=\"variant.Empty\""), "{shape}");
    // the fields of a variant are listed when one of them is documented
    assert!(shape.contains("id=\"variant.Box.field.w\""), "{shape}");
    assert!(shape.contains("<p>Left to right.</p>"), "{shape}");
}

#[test]
fn code_is_coloured_and_escaped() {
    let pages = render(&sample());
    let shapes = page(&pages, "geometry/shapes/index.html");
    assert!(
        shapes.contains("<span class=\"kw\">pub</span> <span class=\"kw\">fn</span> pick&lt;T&gt;(from: &amp;Vec&lt;"),
        "{shapes}"
    );
    assert!(shapes.contains(", label: str) -&gt; Option&lt;T&gt;</code></pre>"), "{shapes}");

    let circle = page(&pages, "geometry/shapes/struct.Circle.html");
    assert!(circle.contains("<span class=\"cm\">/* private fields */</span>"), "{circle}");
    // a code block without a language is Ebe
    assert!(
        circle.contains(
            "<pre><code><span class=\"kw\">let</span> c = Circle::new(<span class=\"nu\">1.5</span>); <span class=\"cm\">// big</span>\n</code></pre>"
        ),
        "{circle}"
    );
    // one in another language is left as it is
    assert!(circle.contains("<pre><code>let &lt;not&gt; ebe\n</code></pre>"), "{circle}");

    assert_eq!(
        highlight("c\"a<b\" 'x' 1_000 // <i>"),
        "<span class=\"st\">c&quot;a&lt;b&quot;</span> <span class=\"st\">&#39;x&#39;</span> <span class=\"nu\">1_000</span> <span class=\"cm\">// &lt;i&gt;</span>"
    );
    assert_eq!(highlight(""), "");
    assert_eq!(highlight("\"never closed <"), "<span class=\"st\">&quot;never closed &lt;</span>");
}

#[test]
fn doc_comments_cannot_put_markup_on_the_page() {
    let pages = render(&sample());
    let shapes = page(&pages, "geometry/shapes/index.html");
    assert!(shapes.contains("<p>Choose <em>one</em>.\nSecond line.</p>"), "{shapes}");
    // a heading of a comment sits below the headings of the page
    assert!(shapes.contains("<h3>Notes</h3>"), "{shapes}");
    assert!(!shapes.contains("<script>alert"), "{shapes}");
    assert!(
        shapes.contains("&lt;script&gt;alert(1)&lt;/script&gt; and &lt;b&gt;bold&lt;/b&gt;"),
        "{shapes}"
    );
    assert!(shapes.contains("<a href=\"https://example.com\">site</a>"), "{shapes}");
    assert!(!shapes.contains("javascript:"), "{shapes}");
    assert!(shapes.contains("<a href=\"\">bad</a>"), "{shapes}");

    assert!(safe_address("https://example.com/a:b"));
    assert!(safe_address("HTTP://example.com"));
    assert!(safe_address("mailto:someone@example.com"));
    assert!(safe_address("struct.Circle.html#method.grow"));
    assert!(safe_address("../index.html?a:b"));
    assert!(safe_address("#a:b"));
    assert!(!safe_address("javascript:alert(1)"));
    assert!(!safe_address("JaVaScript:alert(1)"));
    assert!(!safe_address("data:text/html,<script>"));
    assert!(!safe_address("file:///etc/passwd"));

    // names are text too
    let mut docs = sample();
    docs.name = "<app>".to_string();
    docs.packages[0].items[0].name = "A&B".to_string();
    let pages = render(&docs);
    let index = page(&pages, "index.html");
    assert!(index.contains("<title>&lt;app&gt; - &lt;app&gt;</title>"), "{index}");
    assert!(index.contains("id=\"const.A&amp;B\""), "{index}");
    assert!(!index.contains("<app>"), "{index}");
}

#[test]
fn the_search_index_lists_everything_with_a_name() {
    let pages = render(&sample());
    let script = page(&pages, "search-index.js");
    let json = script
        .strip_prefix("window.SEARCH_INDEX = ")
        .and_then(|s| s.strip_suffix(";\n"))
        .expect(script);
    let entries: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
    let lines: Vec<String> = entries
        .iter()
        .map(|e| {
            let field = |key: &str| e[key].as_str().unwrap().to_string();
            format!("{} {} {} | {}", field("k"), field("q"), field("u"), field("d"))
        })
        .collect();
    assert_eq!(
        lines,
        [
            "package app index.html | Draws shapes.",
            "const LIMIT index.html#const.LIMIT | How many fit.",
            "fn first index.html#fn.first | ",
            "package geometry::shapes geometry/shapes/index.html | Shapes and their sizes.",
            "struct geometry::shapes::Circle geometry/shapes/struct.Circle.html | A round shape.",
            "field geometry::shapes::Circle::radius geometry/shapes/struct.Circle.html#field.radius | From the centre to the edge.",
            "method geometry::shapes::Circle::grow geometry/shapes/struct.Circle.html#method.grow | A larger circle.",
            "enum geometry::shapes::Shape geometry/shapes/enum.Shape.html | ",
            "variant geometry::shapes::Shape::Empty geometry/shapes/enum.Shape.html#variant.Empty | Nothing at all.",
            "variant geometry::shapes::Shape::Box geometry/shapes/enum.Shape.html#variant.Box | ",
            "fn geometry::shapes::pick geometry/shapes/index.html#fn.pick | Choose one. Second line.",
        ]
    );
    assert_eq!(entries[4]["n"], "Circle");
}

#[test]
fn a_project_without_a_root_package_still_has_a_front_page() {
    let mut docs = sample();
    docs.packages.remove(0);
    let pages = render(&docs);
    let index = page(&pages, "index.html");
    assert!(
        index.contains("<a href=\"geometry/shapes/index.html\">geometry::shapes</a>"),
        "{index}"
    );
    assert!(!index.contains("no public items"), "{index}");

    docs.packages.clear();
    let pages = render(&docs);
    assert_eq!(pages.len(), 4);
    assert!(page(&pages, "index.html").contains("This package has no public items."));
}

#[test]
fn names_become_addresses() {
    assert_eq!(url("struct.Circle.html"), "struct.Circle.html");
    assert_eq!(url("a b/ł"), "a%20b%2F%C5%82");
    assert_eq!(dir_url("geo metry/shapes"), "geo%20metry/shapes/");
    assert_eq!(dir_url(""), "");
    assert_eq!(up(""), "");
    assert_eq!(up("a/b"), "../../");
}

#[test]
fn writing_makes_the_directory_hold_the_pages_and_nothing_else() {
    let out = std::env::temp_dir().join(format!("ebe-doc-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let file = |path: &str, contents: &str| Page {
        path: path.to_string(),
        contents: contents.to_string(),
    };

    write(
        &[file("index.html", "one"), file("a/b/index.html", "two"), file("old/gone.html", "three")],
        &out,
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(out.join("a/b/index.html")).unwrap(), "two");
    let stamp = |path: &str| std::fs::metadata(out.join(path)).unwrap().modified().unwrap();
    let before = stamp("index.html");

    // something of the user's, linked from the directory, is not to be touched
    let outside = out.with_extension("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "mine").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, out.join("link")).unwrap();
    // Windows lets only some users make symbolic links; without one there is nothing to keep.
    #[cfg(windows)]
    let _ = std::os::windows::fs::symlink_dir(&outside, out.join("link"));

    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&[file("index.html", "one"), file("a/b/index.html", "changed")], &out).unwrap();
    assert_eq!(stamp("index.html"), before, "an unchanged page is not written again");
    assert_eq!(std::fs::read_to_string(out.join("a/b/index.html")).unwrap(), "changed");
    assert!(!out.join("old").exists());
    assert!(out.join("link").symlink_metadata().is_err());
    assert_eq!(std::fs::read_to_string(outside.join("keep.txt")).unwrap(), "mine");

    for path in ["../escape.html", "/tmp/escape.html", "a/../../escape.html", ""] {
        let error = write(&[file(path, "no")], &out).unwrap_err();
        assert!(error.contains("is not a place for a page"), "{error}");
    }
    assert!(!out.parent().unwrap().join("escape.html").exists());

    std::fs::remove_dir_all(&out).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn examples_hide_their_hash_lines_and_know_their_attributes() {
    assert_eq!(
        shown_lines("# let hidden = 1;\nlet shown = 2;\n    # also hidden\n#[test]\n"),
        "let shown = 2;\n#[test]\n"
    );
    assert!(is_ebe(&CodeBlockKind::Fenced("should_panic".into())));
    assert!(is_ebe(&CodeBlockKind::Fenced("ebe,no_run".into())));
    assert!(!is_ebe(&CodeBlockKind::Fenced("text".into())));
}

#[test]
fn what_an_example_prints_is_shown_under_it() {
    let html = markdown("```\nprintln(\"<hi>\");\n// Output:\n// <hi>\n```", None);
    assert!(html.contains("<div class=\"output\"><span class=\"output-label\">Output</span><pre><code>&lt;hi&gt;\n</code></pre></div>"), "{html}");
    assert!(!html.contains("// Output:"), "{html}");
}

#[test]
fn names_in_brackets_link_to_what_they_name() {
    let mut point = item(
        "Point",
        DocKind::Struct,
        vec![plain("pub struct Point")],
        Some("See [`Point::norm`] and [shapes::Circle]."),
    );
    point.methods = vec![item("norm", DocKind::Fn, vec![plain("pub fn norm(&self) -> f64")], None)];
    let size = item(
        "size",
        DocKind::Fn,
        vec![plain("pub fn size() -> i32")],
        Some("Unlike [Point], [Nowhere] is not documented; [1, 2] is no link."),
    );
    let circle =
        item("Circle", DocKind::Struct, vec![plain("pub struct Circle")], Some("Back to [Point]."));
    let docs = Docs {
        name: "geo".to_string(),
        version: None,
        libraries: Vec::new(),
        packages: vec![
            DocPackage { items: vec![point, size], ..DocPackage::default() },
            DocPackage { path: "shapes".to_string(), items: vec![circle], ..DocPackage::default() },
        ],
        warnings: Vec::new(),
    };
    let (pages, warnings) = render_with_warnings(&docs);
    let page = |path: &str| {
        pages.iter().find(|p| p.path == path).map(|p| p.contents.clone()).unwrap_or_default()
    };
    let point_page = page("struct.Point.html");
    assert!(point_page.contains("href=\"struct.Point.html#method.norm\""), "{point_page}");
    assert!(point_page.contains("href=\"shapes/struct.Circle.html\""), "{point_page}");
    // from a page one package down, the way back up
    assert!(page("shapes/struct.Circle.html").contains("href=\"../struct.Point.html\""));
    // the warning names the comment the link is in
    assert_eq!(
        warnings,
        ["the link `[Nowhere]` in the documentation of `size` names nothing that is documented"]
    );
    assert!(page("index.html").contains("[1, 2]"));
    // the project's own name is a prefix `show` takes, as for a dependency
    assert!(show(&docs, "geo::Point::norm").unwrap().starts_with("# method `Point::norm`"));
    assert!(show(&docs, "geo::shapes::Circle").unwrap().starts_with("# Struct `shapes::Circle`"));
    assert_eq!(
        show(&docs, "geo::Nowhere").unwrap_err(),
        "nothing documented is called `geo::Nowhere`"
    );
}

/// A small library: a package with a trait, a type that implements it, a free function, and
/// a file of generated bindings.
fn library() -> Docs {
    use ebe_doc_model::{DocFile, DocImpl, DocLibrary, DocSource};
    let source = |file: &str, line: u32| Some(DocSource { file: file.to_string(), line });
    let mut area = item(
        "Area",
        DocKind::Trait,
        vec![plain("pub trait Area {\n    fn area(&self) -> f64;\n}")],
        Some("What covers space. See [Circle] and [Circle::area]."),
    );
    area.source = source("geo/shapes/area.ebe", 3);
    area.methods =
        vec![item("area", DocKind::Fn, vec![plain("fn area(&self) -> f64")], Some("How much."))];
    let imp = DocImpl {
        signature: vec![
            plain("impl "),
            linked("Area", "geo/shapes", DocKind::Trait),
            plain(" for "),
            linked("Circle", "geo/shapes", DocKind::Struct),
        ],
        trait_link: Some(DocLink {
            package: "geo/shapes".to_string(),
            name: "Area".to_string(),
            kind: DocKind::Trait,
        }),
        ty_link: Some(DocLink {
            package: "geo/shapes".to_string(),
            name: "Circle".to_string(),
            kind: DocKind::Struct,
        }),
        negative: false,
        source: source("geo/shapes/circle.ebe", 9),
    };
    area.implementors = vec![imp.clone()];
    let mut circle = item(
        "Circle",
        DocKind::Struct,
        vec![plain("pub struct Circle {\n    pub r: f64,\n}")],
        Some(
            "Round.\n\n# Example\n\n```\n# let hidden = 1;\nlet c = Circle { r: 1.0 };\n```\n\nNot [Nowhere].",
        ),
    );
    circle.source = source("geo/shapes/circle.ebe", 2);
    circle.fields = vec![member("r", "r: f64", Some("The radius."))];
    circle.methods = vec![item(
        "area",
        DocKind::Fn,
        vec![plain("pub fn area(&self) -> f64")],
        Some("Pi r squared."),
    )];
    circle.impls = vec![imp];
    let mut unit = item(
        "unit",
        DocKind::Fn,
        vec![plain("pub fn unit() -> "), linked("Circle", "geo/shapes", DocKind::Struct)],
        Some("The [Circle] of radius one."),
    );
    unit.source = source("geo/shapes/circle.ebe", 20);
    unit.cfg = vec!["family = \"unix\"".to_string()];
    let mut raw = item(
        "DrawCircle",
        DocKind::Fn,
        vec![plain("pub fn DrawCircle(x: i32)")],
        Some("Draw a circle [x] marks the spot."),
    );
    raw.source = source("geo/shapes/ffi.ebe", 7);
    raw.is_extern = true;
    let shapes = DocPackage {
        path: "geo/shapes".to_string(),
        library: "geo".to_string(),
        doc: Some("Shapes: [Circle], measured by [Area].".to_string()),
        files: vec![
            DocFile { path: "geo/shapes/area.ebe".to_string(), doc: None, generated: false },
            DocFile {
                path: "geo/shapes/circle.ebe".to_string(),
                doc: Some("Circles, see [unit].".to_string()),
                generated: false,
            },
            DocFile { path: "geo/shapes/ffi.ebe".to_string(), doc: None, generated: true },
        ],
        items: vec![area, circle, raw, unit],
    };
    Docs {
        name: "app".to_string(),
        version: None,
        libraries: vec![DocLibrary {
            name: "geo".to_string(),
            version: Some("0.3.0".to_string()),
            description: Some("Points and shapes.".to_string()),
            dir: Some("deps/geo".to_string()),
            readme: Some("# geo\n\nSee <b>this</b> and [the guide](docs/guide.md).\n".to_string()),
            deps: Vec::new(),
            examples: Vec::new(),
        }],
        packages: vec![shapes],
        warnings: Vec::new(),
    }
}

fn json_page(pages: &[Page], path: &str) -> serde_json::Value {
    serde_json::from_str(page(pages, path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn the_json_description_names_things_by_id() {
    let options = JsonOptions { generator: "ebe test".to_string(), target: "test-os".to_string() };
    let (pages, warnings) = render_json(&library(), &options);
    let paths: Vec<&str> = pages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["manifest.json", "pkg/geo/shapes.json", "symbols.json"]);
    assert_eq!(
        warnings,
        [
            "the link `[Nowhere]` in the documentation of `Circle` (geo/shapes/circle.ebe:2) names nothing that is documented"
        ]
    );

    let manifest = json_page(&pages, "manifest.json");
    assert_eq!(manifest["schema"], 1);
    assert_eq!(manifest["generator"], "ebe test");
    assert_eq!(manifest["target"], "test-os");
    let lib = &manifest["libraries"][0];
    assert_eq!(lib["description"], "Points and shapes.");
    assert_eq!(lib["dir"], "deps/geo");
    // a README's markup is left out, its links kept for the website to point somewhere
    let readme = lib["readme_html"].as_str().unwrap();
    assert!(!readme.contains("<b>") && !readme.contains("&lt;b&gt;"), "{readme}");
    assert!(readme.contains("<a href=\"docs/guide.md\">the guide</a>"), "{readme}");
    let summary = &manifest["packages"][0];
    assert_eq!(summary["id"], "geo/shapes");
    assert_eq!(summary["name"], "geo::shapes");
    // brackets are links elsewhere, names in a summary
    assert_eq!(summary["summary"], "Shapes: Circle, measured by Area.");
    assert_eq!(summary["counts"], serde_json::json!({ "fn": 2, "struct": 1, "trait": 1 }));
    assert_eq!(summary["platform_specific"], true);

    let package = json_page(&pages, "pkg/geo/shapes.json");
    let doc = package["doc_html"].as_str().unwrap();
    assert!(doc.contains("<a href=\"ebe:geo/shapes/struct.Circle\">Circle</a>"), "{doc}");
    assert!(doc.contains("<a href=\"ebe:geo/shapes/trait.Area\">Area</a>"), "{doc}");
    let files = package["files"].as_array().unwrap();
    assert_eq!(
        files[1]["items"],
        serde_json::json!(["geo/shapes/struct.Circle", "geo/shapes#fn.unit"])
    );
    assert!(files[1]["doc_html"].as_str().unwrap().contains("ebe:geo/shapes#fn.unit"));
    assert_eq!(files[2]["generated"], true);

    let items = package["items"].as_array().unwrap();
    let find =
        |id: &str| items.iter().find(|i| i["id"] == id).unwrap_or_else(|| panic!("no item {id}"));
    let area = find("geo/shapes/trait.Area");
    assert_eq!(area["kind"], "trait");
    assert_eq!(area["path"], "geo::shapes::Area");
    assert!(
        area["doc_html"]
            .as_str()
            .unwrap()
            .contains("href=\"ebe:geo/shapes/struct.Circle#method.area\"")
    );
    assert_eq!(area["implementors"][0]["type"], "geo/shapes/struct.Circle");
    assert_eq!(area["source"], serde_json::json!({ "file": "geo/shapes/area.ebe", "line": 3 }));
    let circle = find("geo/shapes/struct.Circle");
    assert_eq!(circle["fields"][0]["id"], "geo/shapes/struct.Circle#field.r");
    assert_eq!(circle["methods"][0]["id"], "geo/shapes/struct.Circle#method.area");
    assert_eq!(circle["methods"][0]["path"], "geo::shapes::Circle::area");
    assert_eq!(circle["impls"][0]["trait"], "geo/shapes/trait.Area");
    assert_eq!(
        circle["impls"][0]["signature"],
        serde_json::json!([
            ["impl ", null],
            ["Area", "geo/shapes/trait.Area"],
            [" for ", null],
            ["Circle", "geo/shapes/struct.Circle"]
        ])
    );
    let unit = find("geo/shapes#fn.unit");
    assert_eq!(unit["cfg"], serde_json::json!(["family = \"unix\""]));
    assert_eq!(unit["summary"], "The Circle of radius one.");
    // the comments of generated bindings come from C, where brackets are no links
    let raw = find("geo/shapes#fn.DrawCircle");
    assert_eq!(raw["extern"], true);
    assert_eq!(raw["generated"], true);
    assert!(raw["doc_html"].as_str().unwrap().contains("[x] marks"), "{}", raw["doc_html"]);

    let symbols = json_page(&pages, "symbols.json");
    let lines: Vec<String> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            format!(
                "{} {} {} {}",
                s[1].as_str().unwrap(),
                s[2].as_str().unwrap(),
                s[3].as_str().unwrap(),
                s[4]
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            "geo::shapes package geo/shapes 0",
            "geo::shapes::Area trait geo/shapes/trait.Area 0",
            "geo::shapes::Area::area method geo/shapes/trait.Area#method.area 0",
            "geo::shapes::Circle struct geo/shapes/struct.Circle 0",
            "geo::shapes::Circle::r field geo/shapes/struct.Circle#field.r 0",
            "geo::shapes::Circle::area method geo/shapes/struct.Circle#method.area 0",
            "geo::shapes::DrawCircle fn geo/shapes#fn.DrawCircle 1",
            "geo::shapes::unit fn geo/shapes#fn.unit 0",
        ]
    );
    // the same description twice is the same bytes
    assert_eq!(render_json(&library(), &options).0, pages);
}

#[test]
fn markdown_files_link_to_each_other() {
    let (pages, warnings) = render_markdown(&library());
    let paths: Vec<&str> = pages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        ["index.md", "geo/shapes.md", "geo/shapes/trait.Area.md", "geo/shapes/struct.Circle.md"]
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");

    let index = page(&pages, "index.md");
    assert!(
        index.contains("- [`geo::shapes`](geo/shapes.md): Shapes: Circle, measured by Area."),
        "{index}"
    );

    let package = page(&pages, "geo/shapes.md");
    assert!(package.starts_with("# geo::shapes\n\nPackage `geo::shapes` of the library `geo` 0.3.0. Import it with `use geo::shapes;`.\n"), "{package}");
    assert!(
        package.contains(
            "Shapes: [Circle](shapes/struct.Circle.md), measured by [Area](shapes/trait.Area.md)."
        ),
        "{package}"
    );
    assert!(package.contains("## Traits\n\n- [`Area`](shapes/trait.Area.md): What covers space. See Circle and Circle::area.\n"), "{package}");
    assert!(package.contains("### `unit`\n\n```ebe\npub fn unit() -> Circle\n```\n\nThe [Circle](shapes/struct.Circle.md) of radius one."), "{package}");
    assert!(
        package.contains(
            "Declared in `geo/shapes/circle.ebe` line 20. Only where `family = \"unix\"`."
        ),
        "{package}"
    );
    // generated bindings, one line each
    assert!(package.contains("## Generated bindings"), "{package}");
    assert!(
        package.contains("- `pub fn DrawCircle(x: i32)`: Draw a circle x marks the spot."),
        "{package}"
    );
    assert!(!package.contains("### `DrawCircle`"), "{package}");

    let circle = page(&pages, "geo/shapes/struct.Circle.md");
    assert!(circle.starts_with("# Struct `geo::shapes::Circle`\n\nIn package [`geo::shapes`](../shapes.md).\n\n```ebe\npub struct Circle {"), "{circle}");
    // headings sit below the file's, examples are Ebe without their hidden lines
    assert!(circle.contains("### Example\n\n```ebe\nlet c = Circle { r: 1.0 };\n```"), "{circle}");
    assert!(circle.contains("Not [Nowhere]."), "{circle}");
    assert!(
        circle.contains("## Fields\n\n### `r`\n\n```ebe\nr: f64\n```\n\nThe radius."),
        "{circle}"
    );
    assert!(
        circle.contains(
            "## Trait implementations\n\n- `impl Area for Circle` ([`Area`](trait.Area.md))"
        ),
        "{circle}"
    );
    let area = page(&pages, "geo/shapes/trait.Area.md");
    assert!(
        area.contains("See [Circle](struct.Circle.md) and [Circle::area](struct.Circle.md)."),
        "{area}"
    );
    assert!(
        area.contains("## Implementors\n\n- `impl Area for Circle` ([`Circle`](struct.Circle.md))"),
        "{area}"
    );
}

#[test]
fn one_thing_can_be_shown_by_its_name() {
    let docs = library();
    let circle = show(&docs, "geo::shapes::Circle").unwrap();
    assert!(circle.starts_with("# Struct `geo::shapes::Circle`"), "{circle}");
    // no files to link to: names stay as they are written
    assert!(circle.contains("In package `geo::shapes`."), "{circle}");
    assert!(circle.contains("Not [Nowhere]."), "{circle}");

    let method = show(&docs, "Circle::area").unwrap();
    assert_eq!(
        method,
        "# method `geo::shapes::Circle::area`\n\nOf struct `geo::shapes::Circle`.\n\n```ebe\npub fn area(&self) -> f64\n```\n\nPi r squared.\n"
    );
    let unit = show(&docs, "unit").unwrap();
    assert!(
        unit.starts_with(
            "# Function `geo::shapes::unit`\n\nPackage `geo::shapes` of the library `geo` 0.3.0."
        ),
        "{unit}"
    );
    assert!(
        unit.contains("```ebe\npub fn unit() -> Circle\n```\n\nThe [Circle] of radius one."),
        "{unit}"
    );
    assert!(show(&docs, "geo::shapes").unwrap().starts_with("# geo::shapes\n"));
    assert!(show(&docs, "Circle::r").unwrap().contains("The radius."));

    assert_eq!(show(&docs, "Nowhere").unwrap_err(), "nothing documented is called `Nowhere`");
    let both = show(&docs, "area").unwrap_err();
    assert_eq!(
        both,
        "`area` could be any of these; name one in full:\n  geo::shapes::Area::area\n  geo::shapes::Circle::area"
    );
}

#[test]
fn traits_and_built_in_types_have_pages_on_the_site() {
    let mut docs = library();
    docs.packages[0].items.push(item("str", DocKind::Prim, vec![plain("str")], Some("Text.")));
    let (pages, _) = render_with_warnings(&docs);
    let area = page(&pages, "geo/shapes/trait.Area.html");
    assert!(area.contains("<span class=\"kind\">Trait</span> Area"), "{area}");
    assert!(area.contains("<h2 id=\"implementors\">Implementors</h2>"), "{area}");
    assert!(area.contains("<a href=\"../../geo/shapes/struct.Circle.html\">Circle</a>"), "{area}");
    let circle = page(&pages, "geo/shapes/struct.Circle.html");
    assert!(circle.contains("<h2 id=\"impls\">Trait implementations</h2>"), "{circle}");
    let s = page(&pages, "geo/shapes/prim.str.html");
    assert!(s.contains("<span class=\"kind\">Primitive type</span> str"), "{s}");
    let package = page(&pages, "geo/shapes/index.html");
    assert!(package.contains("<h2 id=\"traits\">Traits</h2>"), "{package}");
    assert!(package.contains("<h2 id=\"primitives\">Primitive types</h2>"), "{package}");
    assert!(package.contains("[x] marks the spot"), "{package}");
}

/// What the website builds its API pages from when no compiler is at hand (`site/src/api-fixture`):
/// a little of each kind of thing the real description has, under the names of real packages.
fn website_fixture() -> Docs {
    use ebe_doc_model::{DocFile, DocImpl, DocLibrary, DocSource};
    let at = |file: &str, line: u32| Some(DocSource { file: file.to_string(), line });
    let link = |package: &str, name: &str, kind: DocKind| DocLink {
        package: package.to_string(),
        name: name.to_string(),
        kind,
    };

    let mut clone = item(
        "Clone",
        DocKind::Trait,
        vec![plain("pub trait Clone {\n    fn clone(&self) -> Self;\n}")],
        Some(
            "A copy of a value that owns what the original owns. The compiler writes it for every type without a destructor.",
        ),
    );
    clone.source = at("core/traits.ebe", 40);
    clone.methods =
        vec![item("clone", DocKind::Fn, vec![plain("fn clone(&self) -> Self")], Some("The copy."))];
    let vec_clone = DocImpl {
        signature: vec![
            plain("impl<T> "),
            linked("Clone", "core", DocKind::Trait),
            plain(" for "),
            linked("Vec", "core", DocKind::Struct),
            plain("<T>"),
        ],
        trait_link: Some(link("core", "Clone", DocKind::Trait)),
        ty_link: Some(link("core", "Vec", DocKind::Struct)),
        negative: false,
        source: at("core/vec.ebe", 300),
    };
    clone.implementors = vec![vec_clone.clone()];
    let mut vec = item(
        "Vec",
        DocKind::Struct,
        vec![plain("#[reflect]\npub struct Vec<T> { /* private fields */ }")],
        Some("A growable array.\n\n```\nlet mut v = Vec::new();\nv.push(1);\n```"),
    );
    vec.source = at("core/vec.ebe", 7);
    vec.methods = vec![
        item(
            "new",
            DocKind::Fn,
            vec![plain("pub fn new() -> "), linked("Vec", "core", DocKind::Struct), plain("<T>")],
            Some("An empty vector. It allocates nothing until the first element is added."),
        ),
        item(
            "push",
            DocKind::Fn,
            vec![plain("pub fn push(&mut self, value: T)")],
            Some("Add `value` at the end, growing when full."),
        ),
        item(
            "len",
            DocKind::Fn,
            vec![plain("pub fn len(&self) -> "), linked("usize", "core", DocKind::Prim)],
            Some("The number of elements."),
        ),
    ];
    vec.impls = vec![vec_clone];
    let mut option = item(
        "Option",
        DocKind::Enum,
        vec![plain("pub enum Option<T> {\n    None,\n    Some(T),\n}")],
        Some("A value that may be missing. See [Result] for one that says why."),
    );
    option.source = at("core/option.ebe", 5);
    option.variants =
        vec![member("None", "None", Some("Nothing.")), member("Some", "Some(T)", Some("A value."))];
    let mut result = item(
        "Result",
        DocKind::Enum,
        vec![plain("pub enum Result<T, E> {\n    Ok(T),\n    Err(E),\n}")],
        Some("The value of something that worked, or why it did not."),
    );
    result.source = at("core/result.ebe", 5);
    result.variants = vec![member("Ok", "Ok(T)", None), member("Err", "Err(E)", None)];
    let mut s = item(
        "str",
        DocKind::Prim,
        vec![plain("str")],
        Some("Text: a run of UTF-8 bytes, which `String` owns and `str` views."),
    );
    s.methods = vec![item(
        "trim",
        DocKind::Fn,
        vec![plain("pub fn trim(self) -> "), linked("str", "core", DocKind::Prim)],
        Some("Without the white space at either end."),
    )];
    let usize = item(
        "usize",
        DocKind::Prim,
        vec![plain("usize")],
        Some("The pointer-sized unsigned integer type."),
    );
    let mut min = item(
        "min",
        DocKind::Fn,
        vec![
            plain("pub fn min<T: "),
            linked("Ord", "core", DocKind::Trait),
            plain(">(a: T, b: T) -> T"),
        ],
        Some("The smaller of two values; `a` when they are equal."),
    );
    min.source = at("core/cmp.ebe", 12);
    let core = DocPackage {
        path: "core".to_string(),
        library: "core".to_string(),
        doc: Some("The standard library: what every Ebe program can use without declaring a dependency.\n\n- **Collections:** [Vec].\n- **Absence and failure:** [Option] and [Result].".to_string()),
        files: vec![
            DocFile { path: "core/cmp.ebe".to_string(), doc: Some("Comparing values.".to_string()), generated: false },
            DocFile { path: "core/core.ebe".to_string(), doc: None, generated: false },
            DocFile { path: "core/option.ebe".to_string(), doc: Some("[Option]: a value or nothing.".to_string()), generated: false },
            DocFile { path: "core/result.ebe".to_string(), doc: None, generated: false },
            DocFile { path: "core/traits.ebe".to_string(), doc: Some("The traits the language knows.".to_string()), generated: false },
            DocFile { path: "core/vec.ebe".to_string(), doc: Some("[Vec], the growable array.".to_string()), generated: false },
        ],
        items: vec![clone, option, result, vec, min, s, usize],
    };
    let mut read = item(
        "read_to_string",
        DocKind::Fn,
        vec![
            plain("pub fn read_to_string<P: AsPath>(path: P) -> "),
            linked("Result", "core", DocKind::Enum),
            plain("<String, Error>"),
        ],
        Some("Everything in a file, as UTF-8 text."),
    );
    read.source = at("core/fs/fs.ebe", 519);
    let mut is_hidden = item(
        "is_hidden",
        DocKind::Fn,
        vec![plain("pub fn is_hidden(name: str) -> bool")],
        Some("Whether a file of this name is hidden from listings."),
    );
    is_hidden.source = at("core/fs/fs.ebe", 600);
    is_hidden.cfg = vec!["family = \"unix\"".to_string()];
    let fs = DocPackage {
        path: "core/fs".to_string(),
        library: "core".to_string(),
        doc: Some("Files and directories: read and write them, list and walk directories. Paths are in `core::path`.".to_string()),
        files: vec![DocFile { path: "core/fs/fs.ebe".to_string(), doc: None, generated: false }],
        items: vec![is_hidden, read],
    };
    let mut color = item(
        "Color",
        DocKind::Struct,
        vec![plain(
            "#[copy]\npub struct Color {\n    pub r: u8,\n    pub g: u8,\n    pub b: u8,\n    pub a: u8,\n}",
        )],
        Some("A colour with its opacity, a byte each."),
    );
    color.source = at("raylib/types.ebe", 20);
    color.fields = ["r", "g", "b", "a"]
        .iter()
        .map(|f| member(f, &format!("{f}: u8"), Some("From 0 to 255.")))
        .collect();
    let mut init = item(
        "init_window",
        DocKind::Fn,
        vec![plain("pub fn init_window(width: i32, height: i32, title: str)")],
        Some("Open the window and its OpenGL context."),
    );
    init.source = at("raylib/window.ebe", 10);
    let mut raw = item(
        "InitWindow",
        DocKind::Fn,
        vec![plain("pub fn InitWindow(width: i32, height: i32, title: *u8)")],
        Some("Initialize window and OpenGL context."),
    );
    raw.source = at("raylib/ffi.ebe", 12);
    raw.is_extern = true;
    let mut key = item(
        "KEY_SPACE",
        DocKind::Const,
        vec![plain("pub const KEY_SPACE: i32 = 32")],
        Some("Key: Space"),
    );
    key.source = at("raylib/enums.ebe", 40);
    let raylib = DocPackage {
        path: "raylib".to_string(),
        library: "raylib".to_string(),
        doc: Some("raylib 6.2, a library for games and graphics programs. Open a window with [init_window] and draw in [Color].".to_string()),
        files: vec![
            DocFile { path: "raylib/enums.ebe".to_string(), doc: None, generated: true },
            DocFile { path: "raylib/ffi.ebe".to_string(), doc: None, generated: true },
            DocFile { path: "raylib/raylib.ebe".to_string(), doc: None, generated: false },
            DocFile { path: "raylib/types.ebe".to_string(), doc: Some("Plain data: colours, vectors, rectangles.".to_string()), generated: false },
            DocFile { path: "raylib/window.ebe".to_string(), doc: Some("The window and the frame.".to_string()), generated: false },
        ],
        items: vec![color, raw, key, init],
    };
    let mut sdl_init = item(
        "SDL_Init",
        DocKind::Fn,
        vec![plain("pub fn SDL_Init(flags: u32) -> bool")],
        Some("Initialize the SDL library. See [SDL_Quit]."),
    );
    sdl_init.source = at("sdl3/sys/ffi.ebe", 30);
    sdl_init.is_extern = true;
    let sys = DocPackage {
        path: "sdl3/sys".to_string(),
        library: "sdl3".to_string(),
        doc: Some(
            "SDL's C API under its C names. Prefer the safe functions of `sdl3`.".to_string(),
        ),
        files: vec![
            DocFile { path: "sdl3/sys/ffi.ebe".to_string(), doc: None, generated: true },
            DocFile { path: "sdl3/sys/sys.ebe".to_string(), doc: None, generated: false },
        ],
        items: vec![sdl_init],
    };
    let library = |name: &str, version: &str, description: &str, deps: &[&str]| DocLibrary {
        name: name.to_string(),
        version: Some(version.to_string()),
        description: Some(description.to_string()),
        dir: Some(format!("../../vendor/{name}")),
        readme: Some(format!(
            "# {name}\n\n{description}\n\nSee [the example](examples/demo.ebe).\n"
        )),
        deps: deps.iter().map(|d| d.to_string()).collect(),
        examples: Vec::new(),
    };
    let mut raylib_library =
        library("raylib", "6.2.0", "raylib 6.2: windows, 2D and 3D drawing, input and audio.", &[]);
    raylib_library.examples = vec![ebe_doc_model::DocExample {
        name: "window".to_string(),
        doc: Some("Opens a window with [init_window] and clears it to a [Color].".to_string()),
        files: vec![ebe_doc_model::DocExampleFile {
            path: "examples/window.ebe".to_string(),
            source: "use raylib::{Color, init_window};\n\nfn main() {\n    init_window(800, 450, \"window\");\n    println(\"open\");\n}\n".to_string(),
        }],
        output: Some("open\n".to_string()),
    }];
    Docs {
        name: "ebe_api".to_string(),
        version: Some("0.0.0".to_string()),
        libraries: vec![
            DocLibrary { name: "core".to_string(), ..DocLibrary::default() },
            raylib_library,
            library("sdl3", "3.4.20", "SDL 3: windows, input, audio and 2D rendering.", &[]),
        ],
        packages: vec![core, fs, raylib, sys],
        warnings: Vec::new(),
    }
}

/// `site/src/api-fixture` holds what the renderers make of `website_fixture`; with
/// `UPDATE_EXPECT` set, this writes it again.
#[test]
fn the_websites_fixture_is_up_to_date() {
    let docs = website_fixture();
    let options =
        JsonOptions { generator: "ebe (fixture)".to_string(), target: "fixture".to_string() };
    let (json, json_warnings) = render_json(&docs, &options);
    let (md, md_warnings) = render_markdown(&docs);
    // a package of bindings is one, though a file of its own says what it is
    let manifest: serde_json::Value = serde_json::from_str(page(&json, "manifest.json")).unwrap();
    let generated: Vec<&str> = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["generated"] == true)
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(generated, ["sdl3/sys"]);
    assert!(json_warnings.is_empty() && md_warnings.is_empty(), "{json_warnings:?}");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/src/api-fixture");
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        write(&json, &dir.join("json")).unwrap();
        write(&md, &dir.join("markdown")).unwrap();
        return;
    }
    for (pages, sub) in [(&json, "json"), (&md, "markdown")] {
        for page in pages.iter() {
            let path = dir.join(sub).join(&page.path);
            let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                on_disk.replace("\r\n", "\n") == page.contents,
                "{} is out of date: run `UPDATE_EXPECT=1 cargo test -p ebe-doc the_websites_fixture`",
                path.display()
            );
        }
    }
}

#[test]
fn descriptions_from_several_systems_merge() {
    let linux = library();
    let mut mac = library();
    let shapes = &mut mac.packages[0];
    shapes.items.retain(|i| i.name != "unit");
    shapes.items.push(item(
        "mac_only",
        DocKind::Fn,
        vec![plain("pub fn mac_only()")],
        Some("Only here."),
    ));
    let circle = shapes.items.iter_mut().find(|i| i.name == "Circle").unwrap();
    circle.methods.push(item("metal", DocKind::Fn, vec![plain("pub fn metal(&self)")], None));

    let merged = merge(&[("linux-x86_64".to_string(), linux), ("macos-aarch64".to_string(), mac)]);
    let shapes = &merged.packages[0];
    assert_eq!(
        shapes.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["Area", "Circle", "DrawCircle", "mac_only", "unit"]
    );
    let on = |name: &str| shapes.items.iter().find(|i| i.name == name).unwrap().platforms.clone();
    assert_eq!(on("unit"), ["linux-x86_64"]);
    assert_eq!(on("mac_only"), ["macos-aarch64"]);
    assert!(on("Circle").is_empty());
    let circle = shapes.items.iter().find(|i| i.name == "Circle").unwrap();
    let methods: Vec<(&str, Vec<String>)> =
        circle.methods.iter().map(|m| (m.name.as_str(), m.platforms.clone())).collect();
    assert_eq!(methods, [("area", vec![]), ("metal", vec!["macos-aarch64".to_string()])]);

    let (pages, _) = render_json(&merged, &JsonOptions::default());
    let package = json_page(&pages, "pkg/geo/shapes.json");
    let unit = package["items"].as_array().unwrap().iter().find(|i| i["name"] == "unit").unwrap();
    assert_eq!(unit["platforms"], serde_json::json!(["linux-x86_64"]));
    let (md, _) = render_markdown(&merged);
    assert!(page(&md, "geo/shapes.md").contains("Only on macos-aarch64."));
    // one description merges into itself
    assert_eq!(merge(&[("a".to_string(), library())]), library());
}

#[test]
fn use_declarations_say_what_their_names_stand_for() {
    let code = "use raylib::{Color, draw::{self, text as label}, *};\npub use geo::Point;\nfn main() { let x = \"use a::b;\"; }\n";
    assert_eq!(
        crate::imported_names(code),
        [
            ("Color".to_string(), "raylib::Color".to_string()),
            ("draw".to_string(), "raylib::draw".to_string()),
            ("label".to_string(), "raylib::draw::text".to_string()),
            ("Point".to_string(), "geo::Point".to_string()),
        ]
    );
}

#[test]
fn a_dependencys_examples_have_pages_under_its_package() {
    let docs = website_fixture();
    let pages = render(&docs);
    let raylib = page(&pages, "raylib/index.html");
    assert!(raylib.contains("<a href=\"../raylib/examples/window.html\">window</a>"), "{raylib}");
    assert!(raylib.contains("<code class=\"command\">cd ../../vendor/raylib &amp;&amp; ebe run --example window</code>"), "{raylib}");
    let window = page(&pages, "raylib/examples/window.html");
    assert!(window.contains("<a href=\"../../raylib/struct.Color.html\">Color</a>"), "{window}");
    assert!(window.contains("<a href=\"../../raylib/index.html#fn.init_window\">init_window</a>(<span class=\"nu\">800"), "{window}");
    assert!(window.contains("src=\"../../search-index.js\""), "{window}");
    assert!(
        window.contains("<p class=\"crumbs\"><a href=\"../index.html\">Package raylib</a></p>"),
        "{window}"
    );
    // a library whose files are all in sub-packages gets a page for its examples
    let mut docs = website_fixture();
    docs.libraries[2].examples = docs.libraries[1].examples.clone();
    let pages = render(&docs);
    assert!(page(&pages, "sdl3/index.html").contains("<h2 id=\"examples\">Examples</h2>"));
    page(&pages, "sdl3/examples/window.html");
    let (md, _) = render_markdown(&docs);
    assert!(page(&md, "sdl3.md").contains("## Examples"));
    assert!(
        show(&docs, "raylib::examples::window")
            .unwrap()
            .contains("## Output\n\n```text\nopen\n```")
    );
}
