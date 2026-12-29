//! The documentation as Markdown files, for programs to read: a file for every package
//! (`core/http.md`) and for every type, trait and built-in type (`core/struct.Vec.md`), with
//! relative links between them. `show` gives the Markdown of one thing by its name.
//!
//! Doc comments are copied as they are written, with `[Name]` turned into a link to the file
//! of what it names, the headings moved below the file's own, and examples marked as Ebe
//! without the lines they hide.

use std::collections::BTreeSet;
use std::ops::Range;

use ebe_doc_model::{
    DocExample, DocImpl, DocItem, DocKind, DocLibrary, DocMember, DocPackage, DocPiece, DocSource,
    Docs,
};
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Parser, Tag, TagEnd};

use crate::json::item_address;
use crate::links::{
    Address, From, Linker, Style, Target, example_command, example_target, package_name, qualified,
};
use crate::{GROUPS, MARKDOWN, Page, is_ebe, kind_title, shown_lines, summary_text};

/// The Markdown files, and the links in doc comments that name nothing.
pub fn render_markdown(docs: &Docs) -> (Vec<Page>, Vec<String>) {
    let linker = Linker::new(docs, Style::Markdown);
    let writer = Writer::new(docs, &linker);
    let mut pages = Vec::new();
    if !docs.packages.iter().any(|p| p.path.is_empty()) {
        pages.push(Page { path: "index.md".to_string(), contents: writer.front_page(None) });
    }
    // the examples of a library are listed in its top package's file, which a library whose
    // files all sit in sub-packages lacks
    for library in docs.libraries.iter().filter(|l| !l.examples.is_empty() && !l.name.is_empty()) {
        if !docs.packages.iter().any(|p| p.path == library.name) {
            let top = DocPackage {
                path: library.name.clone(),
                library: library.name.clone(),
                ..DocPackage::default()
            };
            let file = Target::Package(top.path.clone()).md_file();
            pages.push(Page { contents: writer.package_page(&top, &file), path: file });
        }
    }
    for library in &docs.libraries {
        for example in &library.examples {
            let file = example_target(&library.name, example).md_file();
            pages.push(Page { contents: writer.example_page(library, example, &file), path: file });
        }
    }
    for package in &docs.packages {
        let file = Target::Package(package.path.clone()).md_file();
        let contents = if package.path.is_empty() {
            writer.front_page(Some(package))
        } else {
            writer.package_page(package, &file)
        };
        pages.push(Page { path: file, contents });
        for item in package.items.iter().filter(|i| i.kind.has_page()) {
            let target = Target::Item {
                package: package.path.clone(),
                kind: item.kind,
                name: item.name.clone(),
            };
            let file = target.md_file();
            pages.push(Page { contents: writer.type_page(package, item, &file), path: file });
        }
    }
    (pages, linker.take_warnings(docs))
}

/// The Markdown of what `query` names: a package (`core::http`), a type (`core::Vec`, or
/// `Vec` when only one thing is called that), or a function, method, field or variant
/// (`core::Vec::push`).
pub fn show(docs: &Docs, query: &str) -> Result<String, String> {
    let linker = Linker::new(docs, Style::Plain);
    let found = linker.candidates(query);
    let writer = Writer::new(docs, &linker);
    match found.as_slice() {
        [] => Err(format!("nothing documented is called `{}`", query.trim())),
        [(name, address)] => writer
            .show(name, address)
            .ok_or_else(|| format!("`{name}` has no documentation to show")),
        many => {
            let mut message =
                format!("`{}` could be any of these; name one in full:", query.trim());
            for (name, _) in many.iter().take(30) {
                message.push_str(&format!("\n  {name}"));
            }
            if many.len() > 30 {
                message.push_str(&format!("\n  ... and {} more", many.len() - 30));
            }
            Err(message)
        }
    }
}

struct Writer<'a> {
    docs: &'a Docs,
    linker: &'a Linker,
    generated: BTreeSet<&'a str>,
}

impl<'a> Writer<'a> {
    fn new(docs: &'a Docs, linker: &'a Linker) -> Writer<'a> {
        Writer { docs, linker, generated: crate::generated_files(docs) }
    }

    fn is_generated(&self, item: &DocItem) -> bool {
        item.source.as_ref().is_some_and(|s| self.generated.contains(s.file.as_str()))
    }

    /// A link to `address` from the file `file`, as Markdown: `[text](path)`, or the text in
    /// backticks when links are not written.
    fn link(&self, text: &str, from: From<'_>, address: &Address) -> String {
        match self.linker.style() {
            Style::Plain => format!("`{text}`"),
            _ => format!("[`{text}`]({})", self.linker.address(from, address)),
        }
    }

    /// A doc comment, with its links pointing at files, its headings below `level`, and its
    /// examples marked as Ebe.
    fn doc(&self, text: &str, from: From<'_>, level: usize) -> String {
        rewrite(text, self.linker, from, level)
    }

    /// The library line under a package's title.
    fn about_package(&self, package: &DocPackage) -> String {
        let library = self.docs.libraries.iter().find(|l| l.name == package.library);
        let of = match (package.library.as_str(), library) {
            ("core", _) => "the core library".to_string(),
            ("", _) => format!("the project `{}`", self.docs.name),
            (name, Some(lib)) => match &lib.version {
                Some(version) => format!("the library `{name}` {version}"),
                None => format!("the library `{name}`"),
            },
            (name, None) => format!("the library `{name}`"),
        };
        let mut out = format!("Package `{}` of {of}.", package_name(self.docs, &package.path));
        if !package.path.is_empty() && package.path != "core" {
            out.push_str(&format!(" Import it with `use {};`.", package.path.replace('/', "::")));
        }
        out
    }

    /// The first file: the root package, with every other package listed.
    fn front_page(&self, root: Option<&DocPackage>) -> String {
        let mut out = format!("# {}", self.docs.name);
        if let Some(version) = &self.docs.version {
            out.push_str(&format!(" {version}"));
        }
        out.push_str("\n\n");
        let from = From { package: "", file: "index.md" };
        if let Some(doc) = root.and_then(|r| r.doc.as_deref()) {
            out.push_str(&self.doc(doc, from, 2));
            out.push_str("\n\n");
        }
        out.push_str(&self.examples("", from));
        let others: Vec<&DocPackage> =
            self.docs.packages.iter().filter(|p| !p.path.is_empty()).collect();
        if !others.is_empty() {
            out.push_str("## Packages\n\n");
            for package in others {
                let address = Address::page(Target::Package(package.path.clone()));
                out.push_str(&format!(
                    "- {}",
                    self.link(&package_name(self.docs, &package.path), from, &address)
                ));
                if let Some(summary) =
                    package.doc.as_deref().map(summary_text).filter(|s| !s.is_empty())
                {
                    out.push_str(&format!(": {summary}"));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        if let Some(root) = root {
            out.push_str(&self.items(root, "index.md"));
        }
        tidy(out)
    }

    fn package_page(&self, package: &DocPackage, file: &str) -> String {
        let mut out = format!(
            "# {}\n\n{}\n\n",
            package_name(self.docs, &package.path),
            self.about_package(package)
        );
        let from = From { package: &package.path, file };
        if let Some(doc) = &package.doc {
            out.push_str(&self.doc(doc, from, 2));
            out.push_str("\n\n");
        }
        out.push_str(&self.examples(&package.path, from));
        out.push_str(&self.items(package, file));
        tidy(out)
    }

    /// The examples of the library whose top package is `package`, one line each.
    fn examples(&self, package: &str, from: From<'_>) -> String {
        let Some(library) =
            self.docs.libraries.iter().find(|l| l.name == package && !l.examples.is_empty())
        else {
            return String::new();
        };
        let mut out = "## Examples\n\n".to_string();
        for example in &library.examples {
            let address = Address::page(example_target(&library.name, example));
            out.push_str(&format!("- {}", self.link(&example.name, from, &address)));
            if let Some(summary) =
                example.doc.as_deref().map(summary_text).filter(|s| !s.is_empty())
            {
                out.push_str(&format!(": {summary}"));
            }
            out.push_str(&format!(" Run it with `{}`.\n", example_command(library, &example.name)));
        }
        out.push('\n');
        out
    }

    /// The file of an example: what it shows, how to run it, its files and what it prints.
    fn example_page(&self, library: &DocLibrary, example: &DocExample, file: &str) -> String {
        let from = From { package: &library.name, file };
        let of = match library.name.as_str() {
            "" => format!("the project `{}`", self.docs.name),
            name => format!("the library `{name}`"),
        };
        let mut out = format!(
            "# Example `{}`\n\nAn example of {of}. Run it with `{}`.\n\n",
            example.name,
            example_command(library, &example.name)
        );
        if let Some(doc) = &example.doc {
            out.push_str(&self.doc(doc, from, 1));
            out.push_str("\n\n");
        }
        for source in &example.files {
            out.push_str(&format!("## `{}`\n\n```ebe\n{}", source.path, source.source));
            if !source.source.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("```\n\n");
        }
        if let Some(printed) = &example.output {
            out.push_str(&format!("## Output\n\n```text\n{printed}```\n"));
        }
        tidy(out)
    }

    /// The items of a package: a list of those with a page, the others in full; those of
    /// generated bindings one line each at the end.
    fn items(&self, package: &DocPackage, file: &str) -> String {
        let from = From { package: &package.path, file };
        let mut out = String::new();
        for (kind, _, heading) in GROUPS {
            let items: Vec<&DocItem> = package
                .items
                .iter()
                .filter(|i| i.kind == kind && (kind.has_page() || !self.is_generated(i)))
                .collect();
            if items.is_empty() {
                continue;
            }
            out.push_str(&format!("## {heading}\n\n"));
            for item in items {
                if kind.has_page() {
                    let address = item_address(&package.path, item);
                    out.push_str(&format!("- {}", self.link(&item.name, from, &address)));
                    if let Some(summary) =
                        item.doc.as_deref().map(summary_text).filter(|s| !s.is_empty())
                    {
                        out.push_str(&format!(": {summary}"));
                    }
                    out.push('\n');
                } else {
                    self.linker.set_quiet(self.is_generated(item));
                    out.push_str(&self.section(
                        &format!("### `{}`", item.name),
                        &item.signature,
                        item.doc.as_deref(),
                        from,
                    ));
                    self.linker.set_quiet(false);
                    out.push_str(&self.where_it_is(item));
                }
            }
            out.push('\n');
        }
        let bindings: Vec<&DocItem> =
            package.items.iter().filter(|i| !i.kind.has_page() && self.is_generated(i)).collect();
        if !bindings.is_empty() {
            out.push_str("## Generated bindings\n\nThe C library's own functions and constants, under their C names. Prefer the safe API above where it covers what you need.\n\n");
            for item in bindings {
                out.push_str(&format!("- `{}`", text(&item.signature)));
                if let Some(summary) =
                    item.doc.as_deref().map(summary_text).filter(|s| !s.is_empty())
                {
                    out.push_str(&format!(": {summary}"));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        out
    }

    /// A heading, a declaration and what is said about it.
    fn section(
        &self,
        heading: &str,
        signature: &[DocPiece],
        doc: Option<&str>,
        from: From<'_>,
    ) -> String {
        let mut out = format!("{heading}\n\n```ebe\n{}\n```\n\n", text(signature));
        if let Some(doc) = doc {
            out.push_str(&self.doc(doc, from, 3));
            out.push_str("\n\n");
        }
        out
    }

    /// Where an item is declared and on which systems it is there.
    fn where_it_is(&self, item: &DocItem) -> String {
        let notice = match item.deprecated.as_deref() {
            Some("") => "**Deprecated.**\n\n".to_string(),
            Some(note) => format!("**Deprecated:** {note}\n\n"),
            None => String::new(),
        };
        let mut out = String::new();
        if let Some(DocSource { file, line }) = &item.source {
            out.push_str(&format!("Declared in `{file}` line {line}."));
        }
        if !item.cfg.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&format!("Only where `{}`.", item.cfg.join("`, `")));
        }
        if !item.platforms.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&format!("Only on {}.", item.platforms.join(", ")));
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        notice + &out
    }

    fn type_page(&self, package: &DocPackage, item: &DocItem, file: &str) -> String {
        self.linker.set_quiet(self.is_generated(item));
        let page = self.type_page_body(package, item, file);
        self.linker.set_quiet(false);
        page
    }

    fn type_page_body(&self, package: &DocPackage, item: &DocItem, file: &str) -> String {
        let from = From { package: &package.path, file };
        let name = qualified(&package.path, &item.name);
        let mut out = format!("# {} `{name}`\n\n", kind_title(item.kind));
        let up = Address::page(Target::Package(package.path.clone()));
        out.push_str(&format!(
            "In package {}.\n\n",
            self.link(&package_name(self.docs, &package.path), from, &up)
        ));
        out.push_str(&format!("```ebe\n{}\n```\n\n", text(&item.signature)));
        if let Some(doc) = &item.doc {
            out.push_str(&self.doc(doc, from, 2));
            out.push_str("\n\n");
        }
        out.push_str(&self.where_it_is(item));
        for (members, heading) in [(&item.fields, "Fields"), (&item.variants, "Variants")] {
            if members.is_empty() {
                continue;
            }
            out.push_str(&format!("## {heading}\n\n"));
            for member in members {
                out.push_str(&self.member(member, from));
            }
        }
        // a trait's constants are apart from its methods
        let constant = |m: &&DocItem| item.kind == DocKind::Trait && m.kind == DocKind::Const;
        for (constants, title) in [(true, "Constants"), (false, "Methods")] {
            let members: Vec<&DocItem> =
                item.methods.iter().filter(|m| constant(m) == constants).collect();
            if members.is_empty() {
                continue;
            }
            out.push_str(&format!("## {title}\n\n"));
            for method in members {
                let mut heading = format!("### `{}`", method.name);
                if method.provided {
                    heading.push_str(" (provided)");
                }
                out.push_str(&self.section(
                    &heading,
                    &method.signature,
                    method.doc.as_deref(),
                    from,
                ));
            }
        }
        for (impls, heading) in
            [(&item.impls, "Trait implementations"), (&item.implementors, "Implementors")]
        {
            if impls.is_empty() {
                continue;
            }
            out.push_str(&format!("## {heading}\n\n"));
            for imp in impls {
                out.push_str(&self.impl_line(imp, from, item.kind == DocKind::Trait));
            }
            out.push('\n');
        }
        tidy(out)
    }

    fn member(&self, member: &DocMember, from: From<'_>) -> String {
        let mut out = self.section(
            &format!("### `{}`", member.name),
            &member.signature,
            member.doc.as_deref(),
            from,
        );
        for field in member.fields.iter().filter(|f| f.doc.is_some()) {
            out.push_str(&format!(
                "- `{}`: {}\n",
                text(&field.signature),
                summary_text(field.doc.as_deref().unwrap_or_default())
            ));
        }
        if member.fields.iter().any(|f| f.doc.is_some()) {
            out.push('\n');
        }
        out
    }

    /// `impl Display for Vec<T>`, with a link to the other side: the trait on a type's page,
    /// the type on a trait's.
    fn impl_line(&self, imp: &DocImpl, from: From<'_>, on_trait: bool) -> String {
        let mut out = format!(
            "- `{}`",
            text(&imp.signature).split_whitespace().collect::<Vec<_>>().join(" ")
        );
        let other = if on_trait { &imp.ty_link } else { &imp.trait_link };
        if let Some(link) = other {
            let address = Address::page(Target::of_link(link));
            out.push_str(&format!(" ({})", self.link(&link.name, from, &address)));
        }
        out.push('\n');
        out
    }

    /// One thing by its address, for `show`.
    fn show(&self, name: &str, address: &Address) -> Option<String> {
        if let Target::Example { library, name } = &address.target {
            let library = self.docs.libraries.iter().find(|l| l.name == *library)?;
            let example = library.examples.iter().find(|e| e.name == *name)?;
            return Some(self.example_page(library, example, ""));
        }
        let package = self.docs.packages.iter().find(|p| p.path == address.target.package())?;
        let from = From { package: &package.path, file: "" };
        match (&address.target, &address.anchor) {
            (Target::Example { .. }, _) => None,
            (Target::Package(_), None) => Some(self.package_page(package, "")),
            (Target::Package(_), Some(anchor)) => {
                let item = package
                    .items
                    .iter()
                    .find(|i| format!("{}.{}", i.kind.word(), i.name) == *anchor)?;
                let heading = format!("# {} `{name}`", kind_title(item.kind));
                let mut out = format!("{heading}\n\n{}\n\n", self.about_package(package));
                out.push_str(
                    self.section("", &item.signature, item.doc.as_deref(), from).trim_start(),
                );
                out.push_str(&self.where_it_is(item));
                Some(tidy(out))
            }
            (Target::Item { name: owner, kind, .. }, None) => {
                let item = package.items.iter().find(|i| i.name == *owner && i.kind == *kind)?;
                Some(self.type_page(package, item, ""))
            }
            (Target::Item { name: owner, kind, .. }, Some(anchor)) => {
                let item = package.items.iter().find(|i| i.name == *owner && i.kind == *kind)?;
                let (what, member) = anchor.split_once('.')?;
                let mut out = format!(
                    "# {what} `{name}`\n\nOf {} `{}`.\n\n",
                    kind_title(*kind).to_lowercase(),
                    qualified(&package.path, owner)
                );
                match what {
                    "method" => {
                        let method = item.methods.iter().find(|m| m.name == member)?;
                        out.push_str(
                            self.section("", &method.signature, method.doc.as_deref(), from)
                                .trim_start(),
                        );
                        out.push_str(&self.where_it_is(method));
                    }
                    "field" => out.push_str(
                        self.member(item.fields.iter().find(|f| f.name == member)?, from)
                            .split_once('\n')?
                            .1
                            .trim_start(),
                    ),
                    "variant" => out.push_str(
                        self.member(item.variants.iter().find(|v| v.name == member)?, from)
                            .split_once('\n')?
                            .1
                            .trim_start(),
                    ),
                    _ => return None,
                }
                Some(tidy(out))
            }
        }
    }
}

/// The text of a declaration.
fn text(pieces: &[DocPiece]) -> String {
    pieces.iter().map(|p| p.text.as_str()).collect()
}

/// One blank line at most between blocks, and one line break at the end.
fn tidy(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if line.trim().is_empty() && !fenced {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

/// A doc comment as Markdown for a file: `[Name]` gets the address of what it names, ATX
/// headings go below `level`, and examples become Ebe blocks without their hidden lines.
fn rewrite(text: &str, linker: &Linker, from: From<'_>, level: usize) -> String {
    let from_page = from;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let resolve = |link: pulldown_cmark::BrokenLink<'_>| {
        linker.resolve(from, &link.reference).map(|url| (url.into(), "".into()))
    };
    let mut code: Option<(Range<usize>, String, Option<String>)> = None;
    for (event, range) in
        Parser::new_with_broken_link_callback(text, MARKDOWN, Some(resolve)).into_offset_iter()
    {
        match event {
            Event::Start(Tag::Link { link_type, dest_url, .. }) => {
                let source = &text[range.clone()];
                match link_type {
                    // `[Name]` and `[Name][]`: the text stays, the address follows
                    LinkType::ShortcutUnknown | LinkType::CollapsedUnknown => {
                        let label = source.strip_suffix("[]").unwrap_or(source);
                        edits.push((range, format!("{label}({dest_url})")));
                    }
                    // `[text][Name]`
                    LinkType::ReferenceUnknown => {
                        if let Some(i) = source.rfind("][") {
                            edits.push((range, format!("{}]({dest_url})", &source[..i])));
                        }
                    }
                    _ => {}
                }
            }
            Event::Start(Tag::Heading { level: own, .. }) => {
                let hashes = text[range.clone()].chars().take_while(|c| *c == '#').count();
                if hashes > 0 {
                    let deeper = ((own as usize) + level).min(6);
                    edits.push((range.start..range.start + hashes, "#".repeat(deeper)));
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                if is_ebe(&kind) {
                    let from = match &kind {
                        CodeBlockKind::Fenced(info) => {
                            ebe_doc_model::examples::Fence::parse(info).from
                        }
                        CodeBlockKind::Indented => None,
                    };
                    code = Some((range, String::new(), from));
                } else if let CodeBlockKind::Fenced(_) = kind {
                    code = None;
                }
            }
            Event::Text(body) => {
                if let Some((_, content, _)) = &mut code {
                    content.push_str(&body);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((range, content, from)) = code.take() {
                    let ends_line = text[range.clone()].ends_with('\n');
                    let (code, printed) =
                        ebe_doc_model::examples::split_output(&shown_lines(&content));
                    let mut block = format!("```ebe\n{code}```");
                    if let Some(file) = from {
                        match linker
                            .example_of_file(from_page.package, &file)
                            .filter(|_| linker.style() != Style::Plain)
                        {
                            Some(example) => block.push_str(&format!(
                                "\n\nFrom [`{file}`]({}).",
                                linker.address(from_page, example)
                            )),
                            None => block.push_str(&format!("\n\nFrom `{file}`.")),
                        }
                    }
                    if let Some(printed) = printed {
                        block.push_str(&format!("\n\nOutput:\n\n```text\n{printed}```"));
                    }
                    if ends_line {
                        block.push('\n');
                    }
                    edits.push((range, block));
                }
            }
            _ => {}
        }
    }
    // the edits of a heading or a code block never overlap those inside them: a heading's
    // edit is its hashes, and nothing in a code block is a link
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for (range, replacement) in edits {
        if range.start < at {
            continue;
        }
        out.push_str(&text[at..range.start]);
        out.push_str(&replacement);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out.trim_end().to_string()
}
