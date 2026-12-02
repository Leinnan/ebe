//! The pages of `ebe doc`: a description of a project's packages turned into a site of plain
//! files, into a description in JSON that a website lays out (`json`), or into Markdown files
//! a program reads (`md`).
//!
//! Every link of the site is relative, so it reads the same from a directory and from a
//! server. Doc comments are Markdown; whatever HTML they contain is shown as the text it is,
//! because a page may come from a package somebody else wrote.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use ebe_doc_model::{DocImpl, DocItem, DocKind, DocLink, DocMember, DocPackage, DocPiece, Docs};
use ebe_syntax::SyntaxKind;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

mod json;
mod links;
mod md;
mod merge;

pub use json::{JsonOptions, render_json};
pub use md::{render_markdown, show};
pub use merge::{Part, merge};

use links::{Address, From, Linker, Style, Target, package_name, type_file, up};

const STYLE: &str = include_str!("style.css");
const SEARCH: &str = include_str!("search.js");

/// One file of the site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Where the file goes below the site's directory, with `/` between the parts.
    pub path: String,
    pub contents: String,
}

/// Lay out the site: a page for every package, one for every struct, enum, trait and
/// built-in type, and the files they share.
pub fn render(docs: &Docs) -> Vec<Page> {
    render_with_warnings(docs).0
}

/// The site, and what could not be done for it: links in doc comments that name nothing
/// documented.
pub fn render_with_warnings(docs: &Docs) -> (Vec<Page>, Vec<String>) {
    // A project whose files all sit in sub-packages still needs a front page.
    let front = DocPackage::default();
    let mut packages: Vec<&DocPackage> = docs.packages.iter().collect();
    if !packages.iter().any(|p| p.path.is_empty()) {
        packages.insert(0, &front);
    }
    let linker = Linker::new(docs, Style::Html);
    let site = Site { docs, packages, linker: &linker, generated: generated_files(docs) };
    let mut pages = Vec::new();
    let mut index = Vec::new();
    for package in &site.packages {
        site.index_package(package, &mut index);
    }
    for package in &site.packages {
        pages.push(site.package_page(package));
        for item in package.items.iter().filter(|i| i.kind.has_page()) {
            pages.push(site.type_page(package, item));
        }
    }
    let index = serde_json::to_string(&index).unwrap_or_else(|_| "[]".to_string());
    pages.push(Page { path: "search-index.js".to_string(), contents: format!("window.SEARCH_INDEX = {index};\n") });
    pages.push(Page { path: "search.js".to_string(), contents: SEARCH.to_string() });
    pages.push(Page { path: "style.css".to_string(), contents: STYLE.to_string() });
    (pages, linker.take_warnings())
}

/// Make the directory `out` hold exactly `pages`. A file that already has its contents is
/// left alone, and a file that is not one of the pages is removed: the directory belongs to
/// the site.
pub fn write(pages: &[Page], out: &Path) -> Result<(), String> {
    let mut keep = BTreeSet::new();
    for page in pages {
        let relative = Path::new(&page.path);
        if page.path.is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!("`{}` is not a place for a page", page.path));
        }
        let path = out.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        if std::fs::read(&path).ok().as_deref() != Some(page.contents.as_bytes()) {
            std::fs::write(&path, &page.contents).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        keep.insert(path);
    }
    std::fs::create_dir_all(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    prune(out, &keep).map(|_| ())
}

/// Remove what is not in `keep`; tells whether the directory is left empty.
fn prune(dir: &Path, keep: &BTreeSet<PathBuf>) -> Result<bool, String> {
    let failed = |path: &Path, e: std::io::Error| format!("cannot tidy {}: {e}", path.display());
    let mut empty = true;
    for entry in std::fs::read_dir(dir).map_err(|e| failed(dir, e))? {
        let entry = entry.map_err(|e| failed(dir, e))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| failed(&path, e))?;
        // a link is removed as a link, never followed
        if kind.is_dir() {
            if prune(&path, keep)? {
                std::fs::remove_dir(&path).map_err(|e| failed(&path, e))?;
            } else {
                empty = false;
            }
        } else if keep.contains(&path) {
            empty = false;
        } else {
            #[cfg(windows)]
            if std::os::windows::fs::FileTypeExt::is_symlink_dir(&kind) {
                std::fs::remove_dir(&path).map_err(|e| failed(&path, e))?;
                continue;
            }
            std::fs::remove_file(&path).map_err(|e| failed(&path, e))?;
        }
    }
    Ok(empty)
}

// --- names and addresses --------------------------------------------------------------------

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A name as part of an address.
fn url(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The directory of a package as an address from the top of the site: `a/b/`, or nothing for
/// the root package.
fn dir_url(package: &str) -> String {
    package.split('/').filter(|part| !part.is_empty()).map(|part| format!("{}/", url(part))).collect()
}

fn dir_path(package: &str) -> String {
    if package.is_empty() { String::new() } else { format!("{package}/") }
}

/// What the kind of an item with a page is called in a heading.
fn kind_title(kind: DocKind) -> &'static str {
    match kind {
        DocKind::Struct => "Struct",
        DocKind::Enum => "Enum",
        DocKind::Trait => "Trait",
        DocKind::Prim => "Primitive type",
        DocKind::Fn => "Function",
        DocKind::Const => "Constant",
        DocKind::Static => "Static",
    }
}

/// The groups of a package's page: the kinds with a page of their own first, each with the
/// id and heading of its section.
const GROUPS: [(DocKind, &str, &str); 7] = [
    (DocKind::Struct, "structs", "Structs"),
    (DocKind::Enum, "enums", "Enums"),
    (DocKind::Trait, "traits", "Traits"),
    (DocKind::Prim, "primitives", "Primitive types"),
    (DocKind::Fn, "functions", "Functions"),
    (DocKind::Const, "constants", "Constants"),
    (DocKind::Static, "statics", "Statics"),
];

/// One entry of the search index; see `search.js`.
fn entry(name: &str, qualified: &str, kind: &str, address: String, doc: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "n": name,
        "q": qualified,
        "k": kind,
        "u": address,
        "d": doc.map(summary_text).unwrap_or_default(),
    })
}

// --- pages ----------------------------------------------------------------------------------

struct Site<'a> {
    docs: &'a Docs,
    /// The packages with a page, the root package first.
    packages: Vec<&'a DocPackage>,
    linker: &'a Linker,
    /// The files of generated bindings, whose comments have no links.
    generated: BTreeSet<&'a str>,
}

impl Site<'_> {
    fn name(&self, package: &str) -> String {
        package_name(self.docs, package)
    }

    fn type_url(&self, from: &str, link: &DocLink) -> String {
        format!("{}{}", up(from), Target::of_link(link).html_file())
    }

    /// A declaration: its words coloured, the types and traits that have a page linked.
    fn signature(&self, from: &str, pieces: &[DocPiece]) -> String {
        let mut out = String::new();
        for piece in pieces {
            match &piece.link {
                Some(link) => {
                    out.push_str(&format!("<a href=\"{}\">{}</a>", self.type_url(from, link), esc(&piece.text)));
                }
                None => out.push_str(&highlight(&piece.text)),
            }
        }
        out
    }

    fn doc(&self, package: &str, doc: Option<&str>) -> String {
        let from = From { package, file: "" };
        doc_block(doc, Some((self.linker, from)))
    }

    /// The frame every page shares: the project, the search box, the packages and what is on
    /// this page.
    fn shell(&self, package: &str, title: &str, sections: &[(&str, &str)], body: &str) -> String {
        let root = up(package);
        let mut out = String::new();
        out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
        out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
        out.push_str(&format!("<title>{} - {}</title>\n", esc(title), esc(&self.docs.name)));
        out.push_str(&format!("<link rel=\"stylesheet\" href=\"{root}style.css\">\n</head>\n"));
        out.push_str(&format!("<body data-root=\"{root}\">\n<nav class=\"sidebar\">\n"));
        out.push_str(&format!("<a class=\"project\" href=\"{root}index.html\">{}</a>", esc(&self.docs.name)));
        if let Some(version) = &self.docs.version {
            out.push_str(&format!(" <span class=\"version\">{}</span>", esc(version)));
        }
        out.push_str("\n<input id=\"search\" type=\"search\" placeholder=\"Search (press /)\" autocomplete=\"off\" aria-label=\"Search\">\n");
        if !sections.is_empty() {
            out.push_str("<h2>On this page</h2>\n<ul>\n");
            for (id, heading) in sections {
                out.push_str(&format!("<li><a href=\"#{id}\">{heading}</a></li>\n"));
            }
            out.push_str("</ul>\n");
        }
        out.push_str("<h2>Packages</h2>\n<ul>\n");
        for other in &self.packages {
            let current = if other.path == package { " class=\"current\"" } else { "" };
            out.push_str(&format!(
                "<li><a{current} href=\"{root}{}index.html\">{}</a></li>\n",
                dir_url(&other.path),
                esc(&self.name(&other.path))
            ));
        }
        out.push_str("</ul>\n</nav>\n<main>\n<div id=\"results\" hidden></div>\n<div id=\"content\">\n");
        out.push_str(body);
        out.push_str("</div>\n</main>\n");
        out.push_str(&format!("<script src=\"{root}search-index.js\"></script>\n<script src=\"{root}search.js\"></script>\n"));
        out.push_str("</body>\n</html>\n");
        out
    }

    fn package_page(&self, package: &DocPackage) -> Page {
        let here = &package.path;
        let mut body = String::new();
        let mut sections: Vec<(&str, &str)> = Vec::new();
        body.push_str(&format!("<h1><span class=\"kind\">Package</span> {}", esc(&self.name(here))));
        if let (true, Some(version)) = (here.is_empty(), &self.docs.version) {
            body.push_str(&format!(" <span class=\"version\">{}</span>", esc(version)));
        }
        body.push_str("</h1>\n");
        body.push_str(&self.doc(here, package.doc.as_deref()));

        let others: Vec<&&DocPackage> = self.packages.iter().filter(|p| !p.path.is_empty()).collect();
        let lists_packages = here.is_empty() && !others.is_empty();
        if lists_packages {
            sections.push(("packages", "Packages"));
            body.push_str("<h2 id=\"packages\">Packages</h2>\n<table class=\"list\">\n");
            for other in others {
                body.push_str(&format!(
                    "<tr><td><a href=\"{}index.html\">{}</a></td><td>{}</td></tr>\n",
                    dir_url(&other.path),
                    esc(&self.name(&other.path)),
                    summary_html(other.doc.as_deref())
                ));
            }
            body.push_str("</table>\n");
        }

        let of = |kind: DocKind| package.items.iter().filter(move |i| i.kind == kind);
        for (kind, id, heading) in GROUPS {
            if of(kind).next().is_none() {
                continue;
            }
            sections.push((id, heading));
            body.push_str(&format!("<h2 id=\"{id}\">{heading}</h2>\n"));
            if kind.has_page() {
                body.push_str("<table class=\"list\">\n");
                for item in of(kind) {
                    body.push_str(&format!(
                        "<tr><td><a href=\"{}\"><code>{}</code></a></td><td>{}</td></tr>\n",
                        url(&type_file(kind, &item.name)),
                        esc(&item.name),
                        summary_html(item.doc.as_deref())
                    ));
                }
                body.push_str("</table>\n");
            } else {
                for item in of(kind) {
                    let id = format!("{}.{}", kind.word(), item.name);
                    self.linker.set_quiet(is_generated(&self.generated, item));
                    body.push_str(&self.section(here, &id, &item.signature, item.doc.as_deref(), ""));
                    self.linker.set_quiet(false);
                }
            }
        }
        if package.items.is_empty() && !lists_packages {
            body.push_str("<p class=\"empty\">This package has no public items.</p>\n");
        }
        Page {
            path: format!("{}index.html", dir_path(here)),
            contents: self.shell(here, &self.name(here), &sections, &body),
        }
    }

    fn type_page(&self, package: &DocPackage, item: &DocItem) -> Page {
        self.linker.set_quiet(is_generated(&self.generated, item));
        let page = self.type_page_body(package, item);
        self.linker.set_quiet(false);
        page
    }

    fn type_page_body(&self, package: &DocPackage, item: &DocItem) -> Page {
        let here = &package.path;
        let mut body = String::new();
        let mut sections: Vec<(&str, &str)> = Vec::new();
        body.push_str(&format!(
            "<p class=\"crumbs\"><a href=\"index.html\">Package {}</a></p>\n",
            esc(&self.name(here))
        ));
        body.push_str(&format!("<h1><span class=\"kind\">{}</span> {}</h1>\n", kind_title(item.kind), esc(&item.name)));
        body.push_str(&format!("<pre><code>{}</code></pre>\n", self.signature(here, &item.signature)));
        body.push_str(&self.doc(here, item.doc.as_deref()));

        for (members, prefix, id, heading) in
            [(&item.fields, "field", "fields", "Fields"), (&item.variants, "variant", "variants", "Variants")]
        {
            if members.is_empty() {
                continue;
            }
            sections.push((id, heading));
            body.push_str(&format!("<h2 id=\"{id}\">{heading}</h2>\n"));
            for member in members {
                body.push_str(&self.member(here, &format!("{prefix}.{}", member.name), member));
            }
        }
        if !item.methods.is_empty() {
            sections.push(("methods", "Methods"));
            body.push_str("<h2 id=\"methods\">Methods</h2>\n");
            for method in &item.methods {
                let id = format!("method.{}", method.name);
                body.push_str(&self.section(here, &id, &method.signature, method.doc.as_deref(), ""));
            }
        }
        for (impls, id, heading) in
            [(&item.impls, "impls", "Trait implementations"), (&item.implementors, "implementors", "Implementors")]
        {
            if impls.is_empty() {
                continue;
            }
            sections.push((id, heading));
            body.push_str(&format!("<h2 id=\"{id}\">{heading}</h2>\n"));
            for imp in impls {
                body.push_str(&self.impl_block(here, imp));
            }
        }
        Page {
            path: format!("{}{}", dir_path(here), type_file(item.kind, &item.name)),
            contents: self.shell(here, &item.name, &sections, &body),
        }
    }

    fn impl_block(&self, from: &str, imp: &DocImpl) -> String {
        format!("<pre class=\"impl\"><code>{}</code></pre>\n", self.signature(from, &imp.signature))
    }

    /// A field or a variant. The fields of a variant follow it when any of them has
    /// something to say.
    fn member(&self, from: &str, id: &str, member: &DocMember) -> String {
        let mut inner = String::new();
        if member.fields.iter().any(|f| f.doc.is_some()) {
            for field in &member.fields {
                inner.push_str(&self.member(from, &format!("{id}.field.{}", field.name), field));
            }
        }
        self.section(from, id, &member.signature, member.doc.as_deref(), &inner)
    }

    /// One documented thing on a page: its declaration, what is written about it, and
    /// whatever belongs under it.
    fn section(&self, from: &str, id: &str, signature: &[DocPiece], doc: Option<&str>, inner: &str) -> String {
        format!(
            "<section class=\"item\" id=\"{}\">\n<pre><code>{}</code></pre>\n{}{inner}</section>\n",
            esc(id),
            self.signature(from, signature),
            self.doc(from, doc)
        )
    }

    fn index_package(&self, package: &DocPackage, out: &mut Vec<serde_json::Value>) {
        for place in links::places(self.docs, package) {
            out.push(entry(&place.name, &place.qualified, place.kind, html_address(&place.address), place.doc));
        }
    }
}

/// The files that say a program wrote them: bindings of a C library.
fn generated_files(docs: &Docs) -> BTreeSet<&str> {
    docs.packages.iter().flat_map(|p| &p.files).filter(|f| f.generated).map(|f| f.path.as_str()).collect()
}

/// Whether an item is declared in one of `generated`.
fn is_generated(generated: &BTreeSet<&str>, item: &DocItem) -> bool {
    item.source.as_ref().is_some_and(|s| generated.contains(s.file.as_str()))
}

/// An address from the top of the HTML site.
fn html_address(address: &Address) -> String {
    match &address.anchor {
        Some(anchor) => format!("{}#{}", address.target.html_file(), url(anchor)),
        None => address.target.html_file(),
    }
}

// --- text -----------------------------------------------------------------------------------

/// Ebe source with its keywords, literals and comments marked for colouring.
fn highlight(code: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    for token in ebe_syntax::lex(code) {
        let end = (at + token.len as usize).min(code.len());
        let Some(text) = code.get(at..end) else { break };
        at = end;
        let class = match token.kind {
            SyntaxKind::COMMENT => "cm",
            SyntaxKind::STRING | SyntaxKind::CSTRING | SyntaxKind::CHAR | SyntaxKind::BYTE => "st",
            SyntaxKind::INT | SyntaxKind::FLOAT => "nu",
            kind if kind.is_keyword() => "kw",
            _ => "",
        };
        if class.is_empty() {
            out.push_str(&esc(text));
        } else {
            out.push_str(&format!("<span class=\"{class}\">{}</span>", esc(text)));
        }
    }
    out.push_str(&esc(code.get(at..).unwrap_or_default()));
    out
}

const MARKDOWN: Options = Options::ENABLE_TABLES.union(Options::ENABLE_STRIKETHROUGH);

/// Whether an address written in a doc comment is one a page may link to: one of the site's
/// own, or a web or mail address. Anything else could make the browser do more than follow
/// a link.
fn safe_address(address: &str) -> bool {
    let scheme_end = address.find([':', '/', '?', '#']).filter(|i| address[*i..].starts_with(':'));
    match scheme_end {
        None => true,
        Some(i) => matches!(address[..i].to_ascii_lowercase().as_str(), "http" | "https" | "mailto"),
    }
}

fn checked(address: CowStr<'_>) -> CowStr<'_> {
    if safe_address(address.trim()) { address } else { CowStr::Borrowed("") }
}

/// Headings of a doc comment sit below the headings of the page they are shown on.
fn lowered(level: HeadingLevel) -> HeadingLevel {
    match level {
        HeadingLevel::H1 => HeadingLevel::H3,
        HeadingLevel::H2 => HeadingLevel::H4,
        HeadingLevel::H3 => HeadingLevel::H5,
        _ => HeadingLevel::H6,
    }
}

/// Whether a code block holds Ebe: it does unless it names another language. `ignore`,
/// `no_run` and `should_panic` say how `ebe test --doc` treats an example.
fn is_ebe(kind: &CodeBlockKind<'_>) -> bool {
    match kind {
        CodeBlockKind::Indented => true,
        CodeBlockKind::Fenced(info) => info
            .split([',', ' '])
            .filter(|w| !w.is_empty())
            .all(|w| matches!(w, "ebe" | "ignore" | "no_run" | "should_panic")),
    }
}

/// An example without the lines that start with `# `, which are built and run but not shown.
fn shown_lines(text: &str) -> String {
    text.lines()
        .filter(|line| {
            let t = line.trim_start();
            t != "#" && !t.starts_with("# ")
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Markdown as HTML. With a linker, `[Name]` links to what it names; code blocks in Ebe are
/// coloured, others escaped. `raw_html` says what to do with HTML in the text: show it as
/// text (a doc comment), or leave it out (a README, whose pictures and markup a page of
/// ours does not show).
fn markdown_html(text: &str, links: Option<(&Linker, From<'_>)>, drop_html: bool) -> String {
    let mut events = Vec::new();
    let mut code: Option<(bool, String)> = None;
    let resolve = |link: pulldown_cmark::BrokenLink<'_>| {
        let (linker, from) = links?;
        linker.resolve(from, &link.reference).map(|url| (CowStr::from(url), CowStr::from("")))
    };
    let parser = Parser::new_with_broken_link_callback(text, MARKDOWN, Some(resolve));
    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => code = Some((is_ebe(&kind), String::new())),
            Event::End(TagEnd::CodeBlock) => {
                if let Some((ebe, text)) = code.take() {
                    let body = if ebe { highlight(&shown_lines(&text)) } else { esc(&text) };
                    events.push(Event::Html(format!("<pre><code>{body}</code></pre>\n").into()));
                }
            }
            Event::Text(text) if code.is_some() => {
                if let Some((_, body)) = &mut code {
                    body.push_str(&text);
                }
            }
            Event::Html(_) | Event::InlineHtml(_) if drop_html => {}
            other => events.push(tamed(other)),
        }
    }
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out
}

/// A doc comment as HTML. `[Name]` links to what it names.
fn markdown(text: &str, links: Option<(&Linker, From<'_>)>) -> String {
    markdown_html(text, links, false)
}

/// An event as a page may show it: HTML written in a comment becomes text, headings move
/// down, and links lead only where `safe_address` allows.
fn tamed(event: Event<'_>) -> Event<'_> {
    match event {
        Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
        Event::Start(Tag::Heading { level, .. }) => {
            Event::Start(Tag::Heading { level: lowered(level), id: None, classes: Vec::new(), attrs: Vec::new() })
        }
        Event::End(TagEnd::Heading(level)) => Event::End(TagEnd::Heading(lowered(level))),
        // a name in brackets has the address the linker gave it; what a comment writes as an
        // address has to be one a page may follow
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            let resolved = matches!(link_type, LinkType::ShortcutUnknown | LinkType::CollapsedUnknown | LinkType::ReferenceUnknown);
            Event::Start(Tag::Link { link_type, dest_url: if resolved { dest_url } else { checked(dest_url) }, title, id })
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
            Event::Start(Tag::Image { link_type, dest_url: checked(dest_url), title, id })
        }
        other => other,
    }
}

/// The events of a doc comment's opening paragraph, without the paragraph itself. Empty when
/// the comment opens with something else.
/// A name in brackets, which elsewhere links to what it names, is just the name here.
fn first_paragraph(text: &str) -> Vec<Event<'_>> {
    let name = |link: pulldown_cmark::BrokenLink<'_>| {
        links::is_path(link.reference.trim().trim_matches('`')).then(|| (CowStr::from(""), CowStr::from("")))
    };
    let mut events = Parser::new_with_broken_link_callback(text, MARKDOWN, Some(name));
    if !matches!(events.next(), Some(Event::Start(Tag::Paragraph))) {
        return Vec::new();
    }
    events
        .take_while(|event| !matches!(event, Event::End(TagEnd::Paragraph)))
        .filter(|event| {
            !matches!(event, Event::Start(Tag::Link { dest_url, .. }) if dest_url.is_empty())
                && !matches!(event, Event::End(TagEnd::Link))
        })
        .map(tamed)
        .collect()
}

/// The opening paragraph of a doc comment, for a line in a list.
fn summary_html(doc: Option<&str>) -> String {
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, first_paragraph(doc.unwrap_or_default()).into_iter());
    out
}

/// The opening paragraph of a doc comment as plain words, for the search index.
fn summary_text(doc: &str) -> String {
    let mut out = String::new();
    for event in first_paragraph(doc) {
        match event {
            Event::Text(text) | Event::Code(text) => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }
    out
}

fn doc_block(doc: Option<&str>, links: Option<(&Linker, From<'_>)>) -> String {
    match doc {
        Some(text) => format!("<div class=\"doc\">\n{}</div>\n", markdown(text, links)),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;
