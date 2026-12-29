//! End-to-end tests of `ebe doc`: the pages it writes, and the server that keeps them up to
//! date.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const EBE: &str = env!("CARGO_BIN_EXE_ebe");

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Project {
        let base = std::env::temp_dir().join(format!("ebe-doc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let out = Command::new(EBE).args(["new", "demo"]).current_dir(&base).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Project { root: dunce::canonicalize(base.join("demo")).unwrap() }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(EBE);
        command.args(args).current_dir(&self.root).env("EBE_DAEMON_IDLE_SECS", "600");
        command
    }

    fn ebe(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&self.root).output();
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

/// A running `ebe doc --serve`, stopped when the test is over.
struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn start(project: &Project) -> Server {
        let mut child = project
            .command(&["doc", "--serve", "--port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let address = line
            .strip_prefix("Serving documentation at http://")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
            .to_string();
        Server { child, address }
    }

    /// Send one request; returns the status line's code, the headers and the body.
    fn request(&self, method: &str, path: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(stream, "{method} {path} HTTP/1.0\r\nHost: {}\r\n\r\n", self.address).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
        let status = head
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_else(|| panic!("{head}"));
        (status, head.to_string(), body.to_string())
    }

    fn get(&self, path: &str) -> (u16, String, String) {
        self.request("GET", path)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

const MAIN: &str = r#"//! A demo of documented code.

use shapes;

/// Twice the given number.
pub fn double(n: i32) -> i32 { n * 2 }

fn main() {
    println("{}", double(shapes::unit().sides));
}
"#;

const SHAPES: &str = r#"//! Shapes with corners.

/// A shape with straight edges.
#[copy]
pub struct Polygon {
    /// How many edges it has.
    pub sides: i32,
}

impl Polygon {
    /// One more edge.
    pub fn grow(&self) -> Polygon { Polygon { sides: self.sides + 1 } }
}

/// The simplest polygon.
pub fn unit() -> Polygon { Polygon { sides: 3 } }

fn hidden() {}
"#;

#[test]
fn doc_writes_the_pages_of_the_projects_packages() {
    let p = Project::new("pages");
    p.write("src/main.ebe", MAIN);
    p.write("src/shapes/shapes.ebe", SHAPES);

    let out = p.ebe(&["doc"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).replace('\\', "/"), "Generated .ebe/doc/index.html\n");

    let index = p.read(".ebe/doc/index.html");
    assert!(index.contains("<p>A demo of documented code.</p>"), "{index}");
    assert!(index.contains("id=\"fn.double\""), "{index}");
    assert!(index.contains("<p>Twice the given number.</p>"), "{index}");
    assert!(index.contains("<a href=\"shapes/index.html\">shapes</a>"), "{index}");
    assert!(!index.contains("fn.main"), "private items have no place in the pages: {index}");

    let shapes = p.read(".ebe/doc/shapes/index.html");
    assert!(shapes.contains("<p>Shapes with corners.</p>"), "{shapes}");
    assert!(
        shapes.contains("-&gt; <a href=\"../shapes/struct.Polygon.html\">Polygon</a>"),
        "{shapes}"
    );
    assert!(!shapes.contains("fn.hidden"), "{shapes}");
    let polygon = p.read(".ebe/doc/shapes/struct.Polygon.html");
    assert!(polygon.contains("id=\"field.sides\""), "{polygon}");
    assert!(polygon.contains("id=\"method.grow\""), "{polygon}");
    assert!(p.read(".ebe/doc/search-index.js").contains("\"q\":\"shapes::Polygon::grow\""));
    for shared in ["style.css", "search.js"] {
        assert!(!p.read(&format!(".ebe/doc/{shared}")).is_empty());
    }

    // what is no longer in the sources is no longer in the pages
    p.write("src/main.ebe", "fn main() {}\n");
    std::fs::remove_dir_all(p.root.join("src/shapes")).unwrap();
    assert!(p.ebe(&["doc"]).status.success());
    assert!(!p.root.join(".ebe/doc/shapes").exists());
    assert!(p.read(".ebe/doc/index.html").contains("This package has no public items."));

    // a body that does not type-check does not keep the declarations from being documented
    p.write("src/main.ebe", "/// Still here.\npub fn broken() -> i32 { true }\n\nfn main() {}\n");
    let out = p.ebe(&["doc"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(p.read(".ebe/doc/index.html").contains("<p>Still here.</p>"));

    // `clean` takes the pages along with everything else that was generated
    assert!(p.ebe(&["clean"]).status.success());
    assert!(!p.root.join(".ebe").exists());
}

#[test]
fn doc_arguments() {
    let p = Project::new("arguments");
    let out = p.ebe(&["doc", "--port", "9000"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("--serve"), "{}", stderr(&out));

    let outside = p.root.parent().unwrap();
    let out = Command::new(EBE).args(["doc"]).current_dir(outside).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("no `ebe.toml` found"), "{}", stderr(&out));
}

#[test]
fn doc_writes_json_and_markdown_too() {
    let p = Project::new("formats");
    p.write("src/main.ebe", MAIN);
    p.write("src/shapes/shapes.ebe", SHAPES);

    let out = p.ebe(&["doc", "--format", "markdown"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).replace('\\', "/"), "Generated .ebe/doc-md\n");
    let shapes = p.read(".ebe/doc-md/shapes.md");
    assert!(shapes.starts_with("# shapes\n"), "{shapes}");
    assert!(
        shapes.contains("- [`Polygon`](shapes/struct.Polygon.md): A shape with straight edges."),
        "{shapes}"
    );
    assert!(p.read(".ebe/doc-md/shapes/struct.Polygon.md").contains("### `grow`"));
    assert!(p.read(".ebe/doc-md/index.md").contains("Twice the given number."));

    // several formats, each in a directory of its own below `--out`
    let out = p.ebe(&["doc", "--format", "json", "--format", "html", "--out", "site"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let manifest = p.read("site/json/manifest.json");
    assert!(manifest.contains("\"schema\": 1"), "{manifest}");
    assert!(p.read("site/json/pkg/shapes.json").contains("\"id\":\"shapes/struct.Polygon\""));
    assert!(p.read("site/json/symbols.json").contains("\"shapes::Polygon::grow\""));
    assert!(p.read("site/html/index.html").contains("Twice the given number."));

    // a link that names nothing is a warning, and with `--deny-warnings` a failure
    p.write("src/main.ebe", "/// See [Nowhere].\npub fn f() {}\n\nfn main() {}\n");
    let out = p.ebe(&["doc", "--format", "json", "--out", "j"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // with the comment it is in, and where that is
    assert!(stderr(&out).contains("warning[broken-doc-link]: the link `[Nowhere]` in the documentation of `f` (src/main.ebe:2) names nothing"), "{}", stderr(&out));
    let out = p.ebe(&[
        "doc",
        "--format",
        "markdown",
        "--format",
        "json",
        "--out",
        "j",
        "--deny-warnings",
    ]);
    assert_eq!(out.status.code(), Some(1));
    // told once, though both formats met it
    assert_eq!(
        stderr(&out).matches("warning[broken-doc-link]: the link").count(),
        1,
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("1 warning(s) about doc comments"), "{}", stderr(&out));

    let out = p.ebe(&["doc", "--serve", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("HTML pages only"), "{}", stderr(&out));
}

#[test]
fn doc_comments_show_regions_of_example_files() {
    let p = Project::new("snippets");
    p.write("examples/blink.ebe", "//! Blinks.\nuse demo::open;\n\nfn main() {\n    // region: open\n    let w = open();\n    // endregion\n    println(\"{}\", w);\n}\n");
    p.write("src/main.ebe", "/// Opens a window.\n///\n/// ```ebe file=\"examples/blink.ebe\" region=\"open\"\n/// ```\npub fn open() -> i32 { 1 }\n\nfn main() {}\n");
    let out = p.ebe(&[
        "doc",
        "--format",
        "markdown",
        "--format",
        "html",
        "--out",
        "d",
        "--deny-warnings",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let md = p.read("d/markdown/index.md");
    assert!(
        md.contains(
            "```ebe\nlet w = open();\n```\n\nFrom [`examples/blink.ebe`](example.blink.md)."
        ),
        "{md}"
    );
    let html = p.read("d/html/index.html");
    assert!(
        html.contains("<p class=\"snippet-from\">from <a href=\"examples/blink.html\"><code>examples/blink.ebe</code></a></p>"),
        "{html}"
    );
    assert!(!html.contains("region"), "{html}");
    // the block is not a doc test: the example file is tested as itself
    let out = p.ebe(&["test", "--doc"]);
    assert!(stdout(&out).contains("running 0 tests"), "{}{}", stdout(&out), stderr(&out));

    // a region that is not there is a warning, and with `--deny-warnings` a failure
    p.write("src/main.ebe", "/// ```ebe file=\"examples/blink.ebe\" region=\"shut\"\n/// ```\npub fn open() -> i32 { 1 }\n\nfn main() {}\n");
    let out = p.ebe(&["doc", "--format", "json", "--out", "j", "--deny-warnings"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("warning[missing-doc-example]: the example file `examples/blink.ebe` has no region `shut`"), "{}", stderr(&out));
}

#[test]
fn every_example_has_a_page_in_the_docs() {
    let p = Project::new("example-pages");
    p.write("src/main.ebe", "/// Opens a window.\npub fn open() -> i32 { 1 }\n\nfn main() {}\n");
    p.write(
        "examples/blink.ebe",
        "//! Blinks: see [open].\nuse demo::open;\n\nfn main() {\n    // region: open\n    let w = open();\n    // endregion\n    println(\"{}\", w);\n}\n\n// Output:\n// 1\n",
    );
    p.write("examples/garden/main.ebe", "//! Grows a garden.\nuse beds::Bed;\n\nfn main() {\n    let b = Bed { rows: 2 };\n    println(\"{}\", b.rows);\n}\n");
    p.write("examples/garden/beds/beds.ebe", "pub struct Bed {\n    pub rows: i32,\n}\n");
    let out = p.ebe(&[
        "doc",
        "--format",
        "html",
        "--format",
        "markdown",
        "--format",
        "json",
        "--out",
        "d",
        "--deny-warnings",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    // the package's page lists them, with the command that runs each
    let index = p.read("d/html/index.html");
    assert!(index.contains("<h2 id=\"examples\">Examples</h2>"), "{index}");
    assert!(index.contains("<a href=\"examples/blink.html\">blink</a></td><td>Blinks: see open.<code class=\"command\">"), "{index}");
    assert!(index.contains("<code class=\"command\">ebe run --example garden</code>"), "{index}");
    assert!(
        index.contains(
            "<h2>Examples</h2>\n<ul>\n<li><a href=\"examples/blink.html\">blink</a></li>"
        ),
        "{index}"
    );
    // a page each: the description, the code with what it imports linked, what it prints
    let blink = p.read("d/html/examples/blink.html");
    assert!(
        blink.contains("<p>Blinks: see <a href=\"../index.html#fn.open\">open</a>.</p>"),
        "{blink}"
    );
    assert!(
        blink.contains("<pre class=\"command\"><code>ebe run --example blink</code></pre>"),
        "{blink}"
    );
    assert!(
        blink.contains(
            "<span class=\"kw\">use</span> demo::<a href=\"../index.html#fn.open\">open</a>;"
        ),
        "{blink}"
    );
    assert!(blink.contains("<pre class=\"printed\"><code>1\n</code></pre>"), "{blink}");
    assert!(
        blink.contains("<li><a class=\"current\" href=\"../examples/blink.html\">blink</a></li>"),
        "{blink}"
    );
    assert!(blink.contains("href=\"../style.css\""), "{blink}");
    assert!(
        !blink.contains("region") && !blink.contains("//!") && !blink.contains("// Output"),
        "{blink}"
    );
    // a directory's files, the one with `main` first
    let garden = p.read("d/html/examples/garden.html");
    let main = garden.find("<code>examples/garden/main.ebe</code></h2>").expect(&garden);
    let beds = garden.find("<code>examples/garden/beds/beds.ebe</code></h2>").expect(&garden);
    assert!(main < beds, "{garden}");
    // search finds them
    let search = p.read("d/html/search-index.js");
    assert!(search.contains("\"k\":\"example\",\"n\":\"garden\",\"q\":\"examples::garden\",\"u\":\"examples/garden.html\""), "{search}");

    let md = p.read("d/markdown/example.blink.md");
    assert!(md.starts_with("# Example `blink`\n\nAn example of the project `demo`. Run it with `ebe run --example blink`."), "{md}");
    assert!(md.contains("## Output\n\n```text\n1\n```"), "{md}");
    assert!(
        p.read("d/markdown/index.md")
            .contains("## Examples\n\n- [`blink`](example.blink.md): Blinks: see open.")
    );
    let manifest = p.read("d/json/manifest.json");
    assert!(manifest.contains("\"id\": \"example.blink\""), "{manifest}");
    assert!(
        p.read("d/json/symbols.json")
            .contains("[\"blink\",\"examples::blink\",\"example\",\"example.blink\",0]")
    );

    let out = p.ebe(&["doc", "show", "examples::garden"]);
    assert!(
        stdout(&out).starts_with("# Example `garden`\n\nAn example of the project `demo`."),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
}

#[test]
fn doc_shows_one_thing_by_its_name() {
    let p = Project::new("show");
    p.write("src/main.ebe", MAIN);
    p.write("src/shapes/shapes.ebe", SHAPES);

    let out = p.ebe(&["doc", "show", "shapes::Polygon::grow"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "# method `shapes::Polygon::grow`\n\nOf struct `shapes::Polygon`.\n\n```ebe\npub fn grow(&self) -> Polygon\n```\n\nOne more edge.\n\nDeclared in `src/shapes/shapes.ebe` line 12.\n"
    );
    // the core library is looked in too
    let out = p.ebe(&["doc", "show", "core::Vec"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("# Struct `core::Vec`"), "{}", stdout(&out));
    let out = p.ebe(&["doc", "show", "Polygon"]);
    assert!(stdout(&out).contains("A shape with straight edges."), "{}", stdout(&out));
    // under the project's own name too, as its dependants write it
    let out = p.ebe(&["doc", "show", "demo::shapes::Polygon::grow"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("# method `shapes::Polygon::grow`"), "{}", stdout(&out));

    let out = p.ebe(&["doc", "show", "nothing_here"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "error: nothing documented is called `nothing_here`\n");
}

#[test]
fn descriptions_made_on_several_systems_merge() {
    let p = Project::new("merge");
    p.write("src/main.ebe", MAIN);
    p.write("src/shapes/shapes.ebe", SHAPES);
    let out = p.ebe(&["doc", "--format", "raw", "--out", "here"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let raw = p.read("here/docs.json");
    assert!(raw.starts_with("{\"docs\":") || raw.contains("\"target\":"), "{raw}");

    // the same description as another system's, which lacks `unit`
    let mut other: serde_json::Value = serde_json::from_str(&raw).unwrap();
    other["target"] = serde_json::json!("other-os");
    let items = other["docs"]["packages"][1]["items"].as_array_mut().unwrap();
    items.retain(|i| i["name"] != "unit");
    p.write("there/docs.json", &other.to_string());

    let out = p.ebe(&[
        "doc",
        "--merge",
        "here/docs.json",
        "there/docs.json",
        "--format",
        "json",
        "--format",
        "markdown",
        "--out",
        "merged",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let shapes = p.read("merged/json/pkg/shapes.json");
    let this = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    assert!(shapes.contains(&format!("\"platforms\":[\"{this}\"]")), "{shapes}");
    assert!(
        p.read("merged/json/manifest.json").contains(&format!("\"target\": \"{this}, other-os\""))
    );
    assert!(p.read("merged/markdown/shapes.md").contains(&format!("Only on {this}.")));

    let out = p.ebe(&["doc", "--merge", "here/docs.json"]);
    assert_eq!(out.status.code(), Some(2), "--merge needs --out: {}", stderr(&out));
    let out = p.ebe(&["doc", "--merge", "src/main.ebe", "--out", "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("is not a description `ebe doc --format raw` wrote"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn doc_libraries_describes_core_and_the_dependencies_without_the_project() {
    let p = Project::new("libraries");
    p.write(
        "ebe.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\ngeo = { path = \"deps/geo\" }\n",
    );
    p.write(
        "deps/geo/ebe.toml",
        "[package]\nname = \"geo\"\nversion = \"1.0.0\"\ndescription = \"Points.\"\n",
    );
    p.write(
        "deps/geo/src/geo.ebe",
        "//! Points on a plane.\n\n/// A point.\npub struct Point {\n    pub x: i32,\n}\n",
    );
    p.write(
        "src/main.ebe",
        "use geo;\n\nfn main() {\n    let p = geo::Point { x: 1 };\n    println(\"{}\", p.x);\n}\n",
    );

    let out = p.ebe(&["doc", "--libraries", "--format", "json", "--deny-warnings"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).replace('\\', "/"), "Generated .ebe/doc-libraries-json\n");
    let manifest = p.read(".ebe/doc-libraries-json/manifest.json");
    assert!(manifest.contains("\"description\": \"Points.\""), "{manifest}");
    assert!(manifest.contains("\"id\": \"core/http\""), "{manifest}");
    assert!(!p.root.join(".ebe/doc-libraries-json/pkg/-root.json").exists());
    assert!(p.read(".ebe/doc-libraries-json/pkg/geo.json").contains("Points on a plane."));

    let out = p.ebe(&["doc", "--libraries", "--core"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn serve_answers_with_pages_that_follow_the_sources() {
    let p = Project::new("serve");
    p.write("src/main.ebe", MAIN);
    p.write("src/shapes/shapes.ebe", SHAPES);
    std::fs::write(p.root.parent().unwrap().join("secret.txt"), "not for the browser").unwrap();
    let server = Server::start(&p);

    let (status, head, body) = server.get("/");
    assert_eq!(status, 200, "{head}");
    assert!(head.contains("Content-Type: text/html; charset=utf-8"), "{head}");
    assert!(body.contains("<p>Twice the given number.</p>"), "{body}");

    let (status, head, body) = server.get("/style.css");
    assert_eq!(status, 200);
    assert!(head.contains("Content-Type: text/css"), "{head}");
    assert!(body.contains("--bg"), "{body}");
    assert_eq!(server.get("/search.js").0, 200);
    assert_eq!(server.get("/search-index.js").0, 200);
    assert_eq!(server.get("/shapes/struct.Polygon.html?from=test").0, 200);

    // a package's page is the index of its directory
    assert!(server.get("/shapes/").2.contains("<p>Shapes with corners.</p>"));
    let (status, head, _) = server.get("/shapes");
    assert_eq!(status, 301);
    assert!(head.contains("Location: /shapes/"), "{head}");

    // loading a page brings it up to date with the sources
    p.write("src/main.ebe", &MAIN.replace("Twice the given number.", "Two times the number."));
    p.write("src/extra/extra.ebe", "/// Added while the server runs.\npub fn late() {}\n");
    let (_, _, body) = server.get("/index.html");
    assert!(body.contains("<p>Two times the number.</p>"), "{body}");
    assert!(!body.contains("Twice the given number."), "{body}");
    assert!(server.get("/extra/").2.contains("<p>Added while the server runs.</p>"));

    // nothing outside the pages is served
    for path in [
        "/../ebe.toml",
        "/../../ebe.toml",
        "/..%2F..%2Febe.toml",
        "/%2e%2e/%2e%2e/ebe.toml",
        "/shapes/../../../ebe.toml",
        "/../../../secret.txt",
        "/../cache.redb",
        "/missing.html",
        "/style.css/",
    ] {
        let (status, _, body) = server.get(path);
        assert_eq!(status, 404, "{path}: {body}");
        assert!(
            !body.contains("[package]") && !body.contains("not for the browser"),
            "{path}: {body}"
        );
    }
    assert_eq!(server.request("POST", "/").0, 405);
    let (status, _, body) = server.request("HEAD", "/");
    assert_eq!((status, body.as_str()), (200, ""));
}

/// The website's API reference is written from `site/api-workspace`, which depends on every
/// package in `vendor/`: none may be missing, no link in a doc comment of core or of a vendor
/// package may name nothing, and no two pages may differ only in case, which a file system
/// that ignores case could not keep apart.
#[test]
fn the_websites_api_reference_covers_every_package() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workspace = repo.join("site/api-workspace");
    let manifest = std::fs::read_to_string(workspace.join("ebe.toml")).unwrap();
    for entry in std::fs::read_dir(repo.join("vendor")).unwrap() {
        let entry = entry.unwrap();
        if !entry.path().join("ebe.toml").exists() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let line = format!("{name} = {{ vendor = true }}");
        assert!(
            manifest.contains(&line),
            "site/api-workspace/ebe.toml does not depend on vendor/{name}: add `{line}`"
        );
    }

    let out_dir = std::env::temp_dir().join(format!("ebe-doc-{}-api", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);
    let out = Command::new(EBE)
        .args([
            "doc",
            "--libraries",
            "--format",
            "json",
            "--format",
            "markdown",
            "--deny-warnings",
            "--out",
        ])
        .arg(&out_dir)
        .current_dir(&workspace)
        .env("EBE_DAEMON_IDLE_SECS", "60")
        .output()
        .unwrap();
    let _ = Command::new(EBE).args(["daemon", "stop"]).current_dir(&workspace).output();
    assert!(out.status.success(), "{}", stderr(&out));

    let mut seen = std::collections::BTreeMap::new();
    let mut stack = vec![out_dir.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            let relative =
                path.strip_prefix(&out_dir).unwrap().to_string_lossy().replace('\\', "/");
            if let Some(other) = seen.insert(relative.to_lowercase(), relative.clone()) {
                panic!("`{other}` and `{relative}` differ only in case");
            }
        }
    }
    let manifest = std::fs::read_to_string(out_dir.join("json/manifest.json")).unwrap();
    for package in ["core", "core/http/ws", "raylib", "sdl3/sys", "ebegine", "tls"] {
        assert!(manifest.contains(&format!("\"id\": \"{package}\"")), "{package} is not described");
    }

    // every public item written by hand has a doc comment, its fields, variants and methods
    // too; generated bindings say what their C header says, or nothing
    let mut undocumented = Vec::new();
    let mut packages = vec![out_dir.join("json/pkg")];
    while let Some(dir) = packages.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                packages.push(path);
                continue;
            }
            let package: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for item in
                package["items"].as_array().unwrap().iter().filter(|i| i["generated"] != true)
            {
                let members = ["fields", "variants", "methods"]
                    .into_iter()
                    .flat_map(|k| item[k].as_array().cloned().unwrap_or_default());
                for thing in std::iter::once(item.clone()).chain(members) {
                    if thing.get("doc").is_none() {
                        undocumented.push(thing["id"].as_str().unwrap_or_default().to_string());
                    }
                }
            }
        }
    }
    undocumented.sort();
    assert!(undocumented.is_empty(), "these public items have no doc comment: {undocumented:#?}");
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn grouped_sources_keep_the_package_overview_and_the_example_entry() {
    let p = Project::new("grouped-docs");
    p.write("src/game/game.ebe", "//! Package overview.\npub fn outer() {}\n");
    p.write("src/game/alpha/mod.ebe", "// Group marker.\n");
    p.write("src/game/alpha/game.ebe", "//! Group file overview.\npub fn inner() {}\n");
    p.write("examples/sample/alpha/main.ebe", "//! Other package entry.\nfn main() {}\n");
    p.write("examples/sample/beta/mod.ebe", "// Group marker.\n");
    p.write("examples/sample/beta/main.ebe", "//! Actual example entry.\nfn main() {}\n");

    let out = p.ebe(&["doc", "show", "game"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Package overview."), "{}", stdout(&out));
    let out = p.ebe(&["doc", "show", "examples::sample"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Actual example entry."), "{text}");
    assert!(
        text.find("examples/sample/beta/main.ebe").unwrap()
            < text.find("examples/sample/alpha/main.ebe").unwrap(),
        "{text}"
    );
}
