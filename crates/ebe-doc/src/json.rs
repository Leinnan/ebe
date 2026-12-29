//! The description a website lays its pages out from: `manifest.json` with the libraries
//! and a summary of every package, `pkg/<package>.json` with everything about one package,
//! and `symbols.json`, every documented name for a search box.
//!
//! Doc comments come both as they are written (Markdown) and as HTML. Links in the HTML and
//! in declarations are ids, not addresses: `ebe:core/struct.Vec#method.push`. The pages decide
//! where things are; the ids say what. An id is the page (`core/http` for a package,
//! `core/struct.Vec` for a type) and, after `#`, the place on it (`fn.min`, `method.push`,
//! `field.len`, `variant.Some`).

use std::collections::{BTreeMap, BTreeSet};

use ebe_doc_model::{DocImpl, DocItem, DocMember, DocPackage, DocPiece, DocSource, Docs};
use serde_json::{Map, Value, json};

use crate::links::{
    Address, From, Linker, Style, Target, example_command, example_places, example_target,
    package_name, places, qualified,
};
use crate::{Page, markdown, markdown_html, summary_html, summary_text};

/// The version of the format. It goes up whenever a reader of the old one would misread the
/// new one.
pub const SCHEMA: u32 = 1;

/// What the description says about how it was made.
#[derive(Debug, Clone, Default)]
pub struct JsonOptions {
    /// The compiler that wrote it: `ebe 0.1.0 (5a30733b1a65 2026-12-01)`.
    pub generator: String,
    /// The system the packages were described for, `linux-x86_64`: what its build leaves
    /// out is not described.
    pub target: String,
}

/// The files of the description, and the links in doc comments that name nothing.
pub fn render_json(docs: &Docs, options: &JsonOptions) -> (Vec<Page>, Vec<String>) {
    let linker = Linker::new(docs, Style::Id);
    let generated = crate::generated_files(docs);
    let mut pages = Vec::new();
    let mut summaries = Vec::new();
    let mut symbols = Vec::new();
    for package in &docs.packages {
        let writer = Writer { docs, linker: &linker, package, generated: &generated };
        pages
            .push(Page { path: package_file(&package.path), contents: compact(&writer.package()) });
        summaries.push(writer.summary());
        writer.symbols(&mut symbols);
    }
    let libraries: Vec<Value> = docs
        .libraries
        .iter()
        .map(|library| {
            let mut out = Map::new();
            out.insert("name".into(), json!(library.name));
            put(&mut out, "version", library.version.as_ref().map(|v| json!(v)));
            put(&mut out, "description", library.description.as_ref().map(|d| json!(d)));
            put(&mut out, "dir", library.dir.as_ref().map(|d| json!(d)));
            put(
                &mut out,
                "readme_html",
                library.readme.as_ref().map(|r| json!(markdown_html(r, None, true))),
            );
            out.insert("deps".into(), json!(library.deps));
            if !library.examples.is_empty() {
                let examples = library
                    .examples
                    .iter()
                    .map(|example| example_json(docs, &linker, library, example));
                out.insert("examples".into(), Value::Array(examples.collect()));
            }
            Value::Object(out)
        })
        .collect();
    for library in &docs.libraries {
        for place in example_places(library) {
            symbols.push(json!([place.name, place.qualified, place.kind, place.address.id(), 0]));
        }
    }
    let manifest = json!({
        "schema": SCHEMA,
        "generator": options.generator,
        "target": options.target,
        "name": docs.name,
        "version": docs.version,
        "libraries": libraries,
        "packages": summaries,
    });
    let manifest = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    pages.insert(0, Page { path: "manifest.json".to_string(), contents: manifest });
    pages
        .push(Page { path: "symbols.json".to_string(), contents: compact(&Value::Array(symbols)) });
    (pages, linker.take_warnings(docs))
}

/// An example of a library: its id (`ebe:raylib/example.flappy` without `ebe:`), what it
/// shows as Markdown and HTML, the command that runs it, its files and what it prints.
fn example_json(
    docs: &Docs,
    linker: &Linker,
    library: &ebe_doc_model::DocLibrary,
    example: &ebe_doc_model::DocExample,
) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(example_target(&library.name, example).id()));
    out.insert("name".into(), json!(example.name));
    if let Some(text) = &example.doc {
        let from = From { package: &library.name, file: "" };
        out.insert("doc".into(), json!(text));
        out.insert("doc_html".into(), json!(markdown(text, Some((linker, from)))));
        out.insert("summary".into(), json!(summary_text(text)));
    }
    out.insert("command".into(), json!(example_command(library, &example.name)));
    let from = From { package: &library.name, file: "" };
    let files = example.files.iter().map(|f| {
        json!({ "path": f.path, "source": f.source, "html": crate::example_code_html(docs, linker, &library.name, from, &f.source) })
    });
    out.insert("files".into(), Value::Array(files.collect()));
    put(&mut out, "output", example.output.as_ref().map(|o| json!(o)));
    Value::Object(out)
}

/// The file of a package: `pkg/core/http.json`. The root package of a project is
/// `pkg/-root.json`; no package name starts with `-`.
pub(crate) fn package_file(path: &str) -> String {
    if path.is_empty() { "pkg/-root.json".to_string() } else { format!("pkg/{path}.json") }
}

fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default() + "\n"
}

/// Add `key` when there is something to say.
fn put(out: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        out.insert(key.to_string(), value);
    }
}

fn flag(out: &mut Map<String, Value>, key: &str, on: bool) {
    if on {
        out.insert(key.to_string(), Value::Bool(true));
    }
}

fn source(source: &Option<DocSource>) -> Option<Value> {
    source.as_ref().map(|s| json!({ "file": s.file, "line": s.line }))
}

struct Writer<'a> {
    docs: &'a Docs,
    linker: &'a Linker,
    package: &'a DocPackage,
    generated: &'a BTreeSet<&'a str>,
}

impl Writer<'_> {
    fn from(&self) -> From<'_> {
        From { package: &self.package.path, file: "" }
    }

    /// `[[text, id or null], ...]`
    fn signature(&self, pieces: &[DocPiece]) -> Value {
        Value::Array(
            pieces
                .iter()
                .map(|p| json!([p.text, p.link.as_ref().map(|l| Target::of_link(l).id())]))
                .collect(),
        )
    }

    /// `doc`, `doc_html` and `summary` of a doc comment.
    fn doc(&self, out: &mut Map<String, Value>, doc: Option<&str>) {
        if let Some(text) = doc {
            out.insert("doc".into(), json!(text));
            out.insert("doc_html".into(), json!(markdown(text, Some((self.linker, self.from())))));
            out.insert("summary".into(), json!(summary_text(text)));
        }
    }

    fn is_generated(&self, source: &Option<DocSource>) -> bool {
        source.as_ref().is_some_and(|s| self.generated.contains(s.file.as_str()))
    }

    fn package(&self) -> Value {
        let package = self.package;
        let mut out = Map::new();
        out.insert("id".into(), json!(package.path));
        out.insert("name".into(), json!(package_name(self.docs, &package.path)));
        out.insert("library".into(), json!(package.library));
        self.doc(&mut out, package.doc.as_deref());
        let ids = self.ids();
        let files: Vec<Value> = package
            .files
            .iter()
            .map(|file| {
                let mut f = Map::new();
                f.insert("path".into(), json!(file.path));
                if let Some(text) = &file.doc {
                    f.insert(
                        "doc_html".into(),
                        json!(markdown(text, Some((self.linker, self.from())))),
                    );
                }
                flag(&mut f, "generated", file.generated);
                let items: Vec<&String> = package
                    .items
                    .iter()
                    .zip(&ids)
                    .filter(|(item, _)| item.source.as_ref().is_some_and(|s| s.file == file.path))
                    .map(|(_, id)| id)
                    .collect();
                f.insert("items".into(), json!(items));
                Value::Object(f)
            })
            .collect();
        out.insert("files".into(), Value::Array(files));
        let items: Vec<Value> = package
            .items
            .iter()
            .zip(&ids)
            .map(|(item, id)| {
                self.linker.set_quiet(self.is_generated(&item.source));
                let value = self.item(item, id);
                self.linker.set_quiet(false);
                value
            })
            .collect();
        out.insert("items".into(), Value::Array(items));
        Value::Object(out)
    }

    /// The id of each item of the package, in order.
    fn ids(&self) -> Vec<String> {
        self.package.items.iter().map(|item| item_address(&self.package.path, item).id()).collect()
    }

    fn item(&self, item: &DocItem, id: &str) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        out.insert("name".into(), json!(item.name));
        out.insert("kind".into(), json!(item.kind.word()));
        out.insert("path".into(), json!(qualified(&self.package.path, &item.name)));
        out.insert("signature".into(), self.signature(&item.signature));
        self.doc(&mut out, item.doc.as_deref());
        put(&mut out, "source", source(&item.source));
        if !item.cfg.is_empty() {
            out.insert("cfg".into(), json!(item.cfg));
        }
        if !item.platforms.is_empty() {
            out.insert("platforms".into(), json!(item.platforms));
        }
        if let Some(note) = &item.deprecated {
            out.insert("deprecated".into(), json!(note));
        }
        flag(&mut out, "extern", item.is_extern);
        flag(&mut out, "provided", item.provided);
        flag(&mut out, "generated", self.is_generated(&item.source));
        let page = id.split('#').next().unwrap_or(id);
        let members = |prefix: &str, list: &[DocMember]| -> Option<Value> {
            (!list.is_empty()).then(|| {
                Value::Array(
                    list.iter()
                        .map(|m| self.member(&format!("{page}#{prefix}.{}", m.name), m))
                        .collect(),
                )
            })
        };
        put(&mut out, "fields", members("field", &item.fields));
        put(&mut out, "variants", members("variant", &item.variants));
        if !item.methods.is_empty() {
            let methods = item
                .methods
                .iter()
                .map(|m| self.item_member(m, &format!("{page}#method.{}", m.name), &item.name));
            out.insert("methods".into(), Value::Array(methods.collect()));
        }
        let impls = |list: &[DocImpl]| -> Option<Value> {
            (!list.is_empty()).then(|| Value::Array(list.iter().map(|i| self.impl_of(i)).collect()))
        };
        put(&mut out, "impls", impls(&item.impls));
        put(&mut out, "implementors", impls(&item.implementors));
        Value::Object(out)
    }

    /// A method: an item of its own, named after its type.
    fn item_member(&self, method: &DocItem, id: &str, owner: &str) -> Value {
        let mut value = self.item(method, id);
        if let Value::Object(out) = &mut value {
            out.insert(
                "path".into(),
                json!(format!("{}::{}", qualified(&self.package.path, owner), method.name)),
            );
        }
        value
    }

    fn member(&self, id: &str, member: &DocMember) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        out.insert("name".into(), json!(member.name));
        out.insert("signature".into(), self.signature(&member.signature));
        self.doc(&mut out, member.doc.as_deref());
        if !member.fields.is_empty() {
            let fields =
                member.fields.iter().map(|f| self.member(&format!("{id}.field.{}", f.name), f));
            out.insert("fields".into(), Value::Array(fields.collect()));
        }
        Value::Object(out)
    }

    fn impl_of(&self, imp: &DocImpl) -> Value {
        let mut out = Map::new();
        out.insert("signature".into(), self.signature(&imp.signature));
        put(&mut out, "trait", imp.trait_link.as_ref().map(|l| json!(Target::of_link(l).id())));
        put(&mut out, "type", imp.ty_link.as_ref().map(|l| json!(Target::of_link(l).id())));
        flag(&mut out, "negative", imp.negative);
        put(&mut out, "source", source(&imp.source));
        Value::Object(out)
    }

    /// What the manifest says about the package.
    fn summary(&self) -> Value {
        let package = self.package;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for item in &package.items {
            *counts.entry(item.kind.word()).or_default() += 1;
        }
        let (mut documented, mut total) = (0, 0);
        let mut count = |doc: &Option<String>| {
            total += 1;
            documented += usize::from(doc.is_some());
        };
        for item in &package.items {
            count(&item.doc);
            item.methods.iter().for_each(|m| count(&m.doc));
            item.fields.iter().chain(&item.variants).for_each(|m| count(&m.doc));
        }
        let mut out = Map::new();
        out.insert("id".into(), json!(package.path));
        out.insert("name".into(), json!(package_name(self.docs, &package.path)));
        out.insert("library".into(), json!(package.library));
        if let Some(doc) = &package.doc {
            out.insert("summary".into(), json!(summary_text(doc)));
            out.insert("summary_html".into(), json!(summary_html(Some(doc))));
        }
        out.insert("counts".into(), json!(counts));
        out.insert("coverage".into(), json!([documented, total]));
        // a file of nothing but the package's `//!` comment says nothing about who wrote the rest
        let with_items: Vec<&ebe_doc_model::DocFile> = package
            .files
            .iter()
            .filter(|f| {
                package.items.iter().any(|i| i.source.as_ref().is_some_and(|s| s.file == f.path))
            })
            .collect();
        flag(
            &mut out,
            "generated",
            !with_items.is_empty() && with_items.iter().all(|f| f.generated),
        );
        let specific = |i: &DocItem| !i.cfg.is_empty() || !i.platforms.is_empty();
        flag(
            &mut out,
            "platform_specific",
            package.items.iter().any(|i| specific(i) || i.methods.iter().any(specific)),
        );
        Value::Object(out)
    }

    /// `[name, qualified name, kind, id, flags]` for each documented name; flag 1 marks the
    /// functions and types of a C library's bindings.
    fn symbols(&self, out: &mut Vec<Value>) {
        let low_level: BTreeSet<String> = self
            .package
            .items
            .iter()
            .filter(|i| i.is_extern || self.is_generated(&i.source))
            .map(|i| qualified(&self.package.path, &i.name))
            .collect();
        for place in places(self.docs, self.package) {
            let owner = place.qualified.rsplit_once("::").map(|(o, _)| o).unwrap_or_default();
            let flags = u8::from(low_level.contains(&place.qualified) || low_level.contains(owner));
            out.push(json!([place.name, place.qualified, place.kind, place.address.id(), flags]));
        }
    }
}

/// Where an item is: its own page, or a place on its package's.
pub(crate) fn item_address(package: &str, item: &DocItem) -> Address {
    if item.kind.has_page() {
        Address::page(Target::Item {
            package: package.to_string(),
            kind: item.kind,
            name: item.name.clone(),
        })
    } else {
        Address {
            target: Target::Package(package.to_string()),
            anchor: Some(format!("{}.{}", item.kind.word(), item.name)),
        }
    }
}
