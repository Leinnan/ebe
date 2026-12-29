//! Where everything documented is, and how a page writes the way to it.
//!
//! A page is of a package or of a type, trait or built-in type; functions, constants,
//! statics and the members of types are places on those pages. The same place is written
//! three ways: as a relative address of the HTML site, as an id of the JSON description
//! (`ebe:core/struct.Vec#method.push`, which whoever lays out pages from it turns into an
//! address), and as a relative path of the Markdown files.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use ebe_doc_model::{DocExample, DocKind, DocLibrary, DocLink, DocPackage, Docs};

use crate::{dir_url, url};

/// What a page is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Package(String),
    Item {
        package: String,
        kind: DocKind,
        name: String,
    },
    /// A program of a library's `examples/`; its page sits below the library's top package,
    /// whose path is the library's name (`""` for the project).
    Example {
        library: String,
        name: String,
    },
}

impl Target {
    pub(crate) fn of_link(link: &DocLink) -> Target {
        Target::Item { package: link.package.clone(), kind: link.kind, name: link.name.clone() }
    }

    pub(crate) fn package(&self) -> &str {
        match self {
            Target::Package(package) | Target::Item { package, .. } => package,
            Target::Example { library, .. } => library,
        }
    }

    /// `core/http` for a package, `core/struct.Vec` for a type, `struct.Circle` for a type of
    /// a project's root package.
    pub(crate) fn id(&self) -> String {
        match self {
            Target::Package(package) => package.clone(),
            Target::Item { package, kind, name } if package.is_empty() => {
                format!("{}.{name}", kind.word())
            }
            Target::Item { package, kind, name } => format!("{package}/{}.{name}", kind.word()),
            Target::Example { library, name } if library.is_empty() => format!("example.{name}"),
            Target::Example { library, name } => format!("{library}/example.{name}"),
        }
    }

    /// The HTML file, from the top of the site.
    pub(crate) fn html_file(&self) -> String {
        match self {
            Target::Package(package) => format!("{}index.html", dir_url(package)),
            Target::Item { package, kind, name } => {
                format!("{}{}", dir_url(package), url(&type_file(*kind, name)))
            }
            Target::Example { library, name } => {
                format!("{}examples/{}.html", dir_url(library), url(name))
            }
        }
    }

    /// The Markdown file, from the top of the files: `core/http.md`, `core/struct.Vec.md`,
    /// `index.md` for the root package.
    pub(crate) fn md_file(&self) -> String {
        match self {
            Target::Package(package) if package.is_empty() => "index.md".to_string(),
            Target::Package(package) => format!("{package}.md"),
            Target::Item { package, kind, name } if package.is_empty() => {
                format!("{}.{name}.md", kind.word())
            }
            Target::Item { package, kind, name } => format!("{package}/{}.{name}.md", kind.word()),
            Target::Example { .. } => format!("{}.md", self.id()),
        }
    }
}

/// The file of a type's page: `struct.Circle.html`.
pub(crate) fn type_file(kind: DocKind, name: &str) -> String {
    format!("{}.{name}.html", kind.word())
}

/// A page, and a place on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address {
    pub(crate) target: Target,
    /// `method.push`, `fn.min`.
    pub(crate) anchor: Option<String>,
}

impl Address {
    pub(crate) fn page(target: Target) -> Address {
        Address { target, anchor: None }
    }

    pub(crate) fn id(&self) -> String {
        match &self.anchor {
            Some(anchor) => format!("{}#{anchor}", self.target.id()),
            None => self.target.id(),
        }
    }
}

/// How links are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// Relative addresses of the HTML site.
    Html,
    /// `ebe:` and the id: the JSON description.
    Id,
    /// Relative paths of the Markdown files.
    Markdown,
    /// No links: names in brackets stay as they are written. For a page shown in a terminal.
    Plain,
}

/// Everything a doc comment can link to by name, and the links that named nothing.
pub(crate) struct Linker {
    style: Style,
    /// Each documented thing by its qualified name: `shapes::Circle`, `shapes::Circle::area`.
    targets: Vec<(String, Address)>,
    /// The links that named nothing: the package whose documentation has one, and the name.
    unresolved: RefCell<Vec<(String, String)>>,
    /// The name of the project the documentation is of, which `doc show` takes as a prefix.
    root: String,
    /// Brackets are text, not links, while this is on: in the comments of generated
    /// bindings, which come from a C header and use brackets for other things.
    quiet: Cell<bool>,
    /// The library of each package, by its path.
    libraries: BTreeMap<String, String>,
    /// The example each file of a library's `examples/` belongs to: (library, file) to it.
    example_files: BTreeMap<(String, String), Address>,
}

/// What a package is called: the project's name for the root package, `a::b` below it.
pub(crate) fn package_name(docs: &Docs, package: &str) -> String {
    if package.is_empty() { docs.name.clone() } else { package.replace('/', "::") }
}

/// An item's name as code outside its package writes it.
pub(crate) fn qualified(package: &str, name: &str) -> String {
    if package.is_empty() {
        name.to_string()
    } else {
        format!("{}::{name}", package.replace('/', "::"))
    }
}

/// One documented thing: its name, its qualified name, its kind, where it is and what its
/// doc comment says.
pub(crate) struct Place<'a> {
    pub(crate) name: String,
    pub(crate) qualified: String,
    pub(crate) kind: &'static str,
    pub(crate) address: Address,
    pub(crate) doc: Option<&'a str>,
}

/// The comments of package `package` that have the link `[name]`, in the order the pages
/// show them: `` `Stack::push` (src/stack.ebe:12) ``, or the package with the file whose
/// comment it is.
fn link_sites(docs: &Docs, package: &str, name: &str) -> Vec<String> {
    let has = |doc: &Option<String>| {
        doc.as_deref().is_some_and(|doc| {
            doc.contains(&format!("[{name}]")) || doc.contains(&format!("[`{name}`]"))
        })
    };
    let mut sites = Vec::new();
    for found in docs.packages.iter().filter(|p| p.path == package) {
        let whole = if package.is_empty() {
            "the root package".to_string()
        } else {
            format!("package `{}`", package.replace('/', "::"))
        };
        let before = sites.len();
        for file in found.files.iter().filter(|file| has(&file.doc)) {
            sites.push(format!("{whole} ({})", file.path));
        }
        if sites.len() == before && has(&found.doc) {
            sites.push(whole);
        }
        for item in &found.items {
            let place = |source: &Option<ebe_doc_model::DocSource>| match source
                .as_ref()
                .or(item.source.as_ref())
            {
                Some(source) => format!(" ({}:{})", source.file, source.line),
                None => String::new(),
            };
            if has(&item.doc) {
                sites.push(format!("`{}`{}", item.name, place(&None)));
            }
            fn members(
                of: &str,
                list: &[ebe_doc_model::DocMember],
                has: &dyn Fn(&Option<String>) -> bool,
                place: &str,
                sites: &mut Vec<String>,
            ) {
                for member in list {
                    let name = format!("{of}::{}", member.name);
                    if has(&member.doc) {
                        sites.push(format!("`{name}`{place}"));
                    }
                    members(&name, &member.fields, has, place, sites);
                }
            }
            members(&item.name, &item.fields, &has, &place(&None), &mut sites);
            members(&item.name, &item.variants, &has, &place(&None), &mut sites);
            for method in item.methods.iter().filter(|method| has(&method.doc)) {
                sites.push(format!("`{}::{}`{}", item.name, method.name, place(&method.source)));
            }
        }
    }
    sites
}

/// Every documented thing of a package, in the order the pages list them: the package, then
/// each item with its members.
pub(crate) fn places<'a>(docs: &Docs, package: &'a DocPackage) -> Vec<Place<'a>> {
    let here = &package.path;
    let page = Target::Package(here.clone());
    let mut out = vec![Place {
        name: package_name(docs, here),
        qualified: package_name(docs, here),
        kind: "package",
        address: Address::page(page.clone()),
        doc: package.doc.as_deref(),
    }];
    for item in &package.items {
        let name = qualified(here, &item.name);
        if !item.kind.has_page() {
            let anchor = Some(format!("{}.{}", item.kind.word(), item.name));
            let address = Address { target: page.clone(), anchor };
            out.push(Place {
                name: item.name.clone(),
                qualified: name,
                kind: item.kind.word(),
                address,
                doc: item.doc.as_deref(),
            });
            continue;
        }
        let target =
            Target::Item { package: here.clone(), kind: item.kind, name: item.name.clone() };
        let address = Address::page(target.clone());
        out.push(Place {
            name: item.name.clone(),
            qualified: name.clone(),
            kind: item.kind.word(),
            address,
            doc: item.doc.as_deref(),
        });
        let mut member = |kind: &'static str, member: &str, doc: Option<&'a str>| {
            let address =
                Address { target: target.clone(), anchor: Some(format!("{kind}.{member}")) };
            out.push(Place {
                name: member.to_string(),
                qualified: format!("{name}::{member}"),
                kind,
                address,
                doc,
            });
        };
        for field in &item.fields {
            member("field", &field.name, field.doc.as_deref());
        }
        for variant in &item.variants {
            member("variant", &variant.name, variant.doc.as_deref());
        }
        for method in &item.methods {
            member("method", &method.name, method.doc.as_deref());
        }
    }
    out
}

/// The examples of a library, as places: `raylib::examples::flappy`, `examples::hello` for
/// the project's own.
pub(crate) fn example_places(library: &DocLibrary) -> Vec<Place<'_>> {
    library
        .examples
        .iter()
        .map(|example| Place {
            name: example.name.clone(),
            qualified: example_name(&library.name, &example.name),
            kind: "example",
            address: Address::page(example_target(&library.name, example)),
            doc: example.doc.as_deref(),
        })
        .collect()
}

/// What an example of a library is called where it is looked up by name.
pub(crate) fn example_name(library: &str, name: &str) -> String {
    if library.is_empty() {
        format!("examples::{name}")
    } else {
        format!("{library}::examples::{name}")
    }
}

pub(crate) fn example_target(library: &str, example: &DocExample) -> Target {
    Target::Example { library: library.to_string(), name: example.name.clone() }
}

/// What a library's page of examples runs them with: `ebe run --example <name>`, in its
/// directory when it is a dependency.
pub(crate) fn example_command(library: &DocLibrary, name: &str) -> String {
    match library.dir.as_deref() {
        Some(dir) if !dir.is_empty() && dir != "." => {
            format!("cd {dir} && ebe run --example {name}")
        }
        _ => format!("ebe run --example {name}"),
    }
}

/// Whether `text` is written as a path: `Circle`, `shapes::Circle::area`.
pub(crate) fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text.split("::").all(|part| {
            let mut chars = part.chars();
            chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// The way up from a page of `package` to the top of the HTML site.
pub(crate) fn up(package: &str) -> String {
    "../".repeat(package.split('/').filter(|part| !part.is_empty()).count())
}

/// The way from directory `from` to file `to`, both from the top, with `/` between parts.
pub(crate) fn relative(from: &str, to: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|p| !p.is_empty()).collect();
    let dirs = &to[..to.len().saturating_sub(1)];
    let common = from.iter().zip(dirs).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(&to[common..]);
    parts.join("/")
}

/// The directory a file is in, from the top: `core` for `core/http.md`.
pub(crate) fn dir_of(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Where a link is written from: a page of `package`, which is the file `file`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct From<'a> {
    pub(crate) package: &'a str,
    /// The file of the page from the top, for relative Markdown paths.
    pub(crate) file: &'a str,
}

impl Linker {
    pub(crate) fn new(docs: &Docs, style: Style) -> Linker {
        let mut targets = Vec::new();
        for package in &docs.packages {
            targets.extend(
                places(docs, package).into_iter().map(|place| (place.qualified, place.address)),
            );
        }
        let mut example_files = BTreeMap::new();
        for library in &docs.libraries {
            targets.extend(
                example_places(library).into_iter().map(|place| (place.qualified, place.address)),
            );
            for example in &library.examples {
                for file in &example.files {
                    let key = (library.name.clone(), file.path.clone());
                    example_files
                        .insert(key, Address::page(example_target(&library.name, example)));
                }
            }
        }
        let libraries = docs.packages.iter().map(|p| (p.path.clone(), p.library.clone())).collect();
        Linker {
            style,
            targets,
            unresolved: RefCell::new(Vec::new()),
            root: docs.name.clone(),
            quiet: Cell::new(false),
            libraries,
            example_files,
        }
    }

    pub(crate) fn style(&self) -> Style {
        self.style
    }

    /// Treat brackets as text from now on, or as links again.
    pub(crate) fn set_quiet(&self, quiet: bool) {
        self.quiet.set(quiet);
    }

    /// A warning for each link that named nothing, with the comment it is in and where
    /// that is, as far as `docs` says.
    pub(crate) fn take_warnings(&self, docs: &Docs) -> Vec<String> {
        let unresolved = std::mem::take(&mut *self.unresolved.borrow_mut());
        // the same broken link in two comments of a package: one warning for each, in order
        let mut told: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut warnings = Vec::new();
        for (package, name) in unresolved {
            let nth = told.entry((package.clone(), name.clone())).or_insert(0);
            let sites = link_sites(docs, &package, &name);
            let at = match sites.get((*nth).min(sites.len().saturating_sub(1))) {
                Some(site) => site.clone(),
                None if package.is_empty() => "the root package".to_string(),
                None => format!("package `{}`", package.replace('/', "::")),
            };
            *nth += 1;
            warnings.push(format!(
                "the link `[{name}]` in the documentation of {at} names nothing that is documented"
            ));
        }
        warnings
    }

    /// What a name in a doc comment of `here` names: an item of the package, a qualified
    /// name, or a name only one documented thing ends with.
    pub(crate) fn find(&self, here: &str, name: &str) -> Option<&Address> {
        let local = if here.is_empty() {
            name.to_string()
        } else {
            format!("{}::{name}", here.replace('/', "::"))
        };
        let tail = format!("::{name}");
        self.targets
            .iter()
            .find(|(q, _)| *q == local)
            .or_else(|| self.targets.iter().find(|(q, _)| q == name))
            .or_else(|| {
                let mut ends = self.targets.iter().filter(|(q, _)| q.ends_with(&tail));
                match (ends.next(), ends.next()) {
                    (Some(only), None) => Some(only),
                    _ => None,
                }
            })
            .map(|(_, address)| address)
    }

    /// The qualified names a query could mean: the one it is, or all those it ends.
    pub(crate) fn candidates(&self, query: &str) -> Vec<(&str, &Address)> {
        let query = query.trim().trim_matches('`');
        if let Some((q, address)) = self.targets.iter().find(|(q, _)| q == query) {
            return vec![(q.as_str(), address)];
        }
        let tail = format!("::{query}");
        let found: Vec<(&str, &Address)> = self
            .targets
            .iter()
            .filter(|(q, _)| q.ends_with(&tail))
            .map(|(q, a)| (q.as_str(), a))
            .collect();
        // the project's own things under its name, as its dependants and its examples
        // write them: `app::Stack::push` for `Stack::push`
        if found.is_empty()
            && !self.root.is_empty()
            && let Some(rest) =
                query.strip_prefix(self.root.as_str()).and_then(|rest| rest.strip_prefix("::"))
        {
            return self.candidates(rest);
        }
        found
    }

    /// The thing called exactly `qualified`.
    pub(crate) fn exact(&self, qualified: &str) -> Option<&Address> {
        self.targets.iter().find(|(q, _)| q == qualified).map(|(_, address)| address)
    }

    /// The example of the library of package `package` that the file `file` (`examples/x.ebe`,
    /// from the library's directory) belongs to.
    pub(crate) fn example_of_file(&self, package: &str, file: &str) -> Option<&Address> {
        // a package without a description of its own is the top package of a library
        let library = self.libraries.get(package).map(String::as_str).unwrap_or(package);
        self.example_files.get(&(library.to_string(), file.trim_start_matches("./").to_string()))
    }

    /// How a page `from` writes the way to `address`.
    pub(crate) fn address(&self, from: From<'_>, address: &Address) -> String {
        let anchor = address.anchor.as_ref().map(|a| format!("#{}", url(a))).unwrap_or_default();
        match self.style {
            // a page below its package's directory, as an example's, says which file it is
            Style::Html if !from.file.is_empty() => {
                format!("{}{}{anchor}", up(dir_of(from.file)), address.target.html_file())
            }
            Style::Html => format!("{}{}{anchor}", up(from.package), address.target.html_file()),
            Style::Id => format!("ebe:{}", address.id()),
            Style::Markdown | Style::Plain => {
                relative(dir_of(from.file), &address.target.md_file())
            }
        }
    }

    /// The address of what `[reference]` names, from the page `from`. A path that names
    /// nothing is remembered as a warning; other text in brackets is left as it is.
    pub(crate) fn resolve(&self, from: From<'_>, reference: &str) -> Option<String> {
        let name = reference.trim().trim_matches('`');
        if !is_path(name) || self.quiet.get() {
            return None;
        }
        match self.find(from.package, name) {
            Some(_) if self.style == Style::Plain => None,
            Some(address) => Some(self.address(from, address)),
            None => {
                self.unresolved.borrow_mut().push((from.package.to_string(), name.to_string()));
                None
            }
        }
    }
}
