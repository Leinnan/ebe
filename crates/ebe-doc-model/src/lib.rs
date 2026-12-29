//! Pure serialisable data model for `ebe doc`: packages, items, signatures, doc comments
//! and links, shared between the compiler engine, daemon IPC and the `ebe-doc` renderer
//! without pulling compiler internals into documentation rendering.

pub mod examples;

use serde::{Deserialize, Serialize};

/// Which packages `ebe doc` describes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocScope {
    /// The project's own, those of its `src/`.
    #[default]
    Project,
    /// The project's and those of its dependencies.
    WithDependencies,
    /// The core library's.
    Core,
    /// The core library's and those of the dependencies, without the project's own: the
    /// libraries a project can use.
    Libraries,
    /// The project's, its dependencies' and the core library's.
    All,
}

impl DocScope {
    /// Whether the package a file (by its logical path) belongs to is described.
    pub fn wants(self, file: &str) -> bool {
        // the programs of `examples/` are described as examples, not as packages
        if file.starts_with("examples/") {
            return false;
        }
        match self {
            DocScope::Project => file.starts_with("src/"),
            DocScope::WithDependencies => !file.starts_with("core/"),
            DocScope::Core => file.starts_with("core/"),
            DocScope::Libraries => !file.starts_with("src/"),
            DocScope::All => true,
        }
    }
}

/// The documentation of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Docs {
    /// The project's name, from its manifest.
    pub name: String,
    pub version: Option<String>,
    /// What the packages come from: the project, the core library, each dependency.
    #[serde(default)]
    pub libraries: Vec<DocLibrary>,
    /// The project's packages by path, the root package (`""`) first.
    pub packages: Vec<DocPackage>,
    /// What could not be done while describing them, such as an example file a doc comment
    /// shows that is not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The project, the core library, or a dependency: what a package belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocLibrary {
    /// `core`, the dependency's name, or `""` for the project's own packages.
    pub name: String,
    pub version: Option<String>,
    /// `description` of its manifest's `[package]`.
    pub description: Option<String>,
    /// A dependency's directory from the project's, with `/` between the parts.
    pub dir: Option<String>,
    /// The text of the `README.md` next to its manifest.
    pub readme: Option<String>,
    /// The dependencies its manifest names.
    #[serde(default)]
    pub deps: Vec<String>,
    /// The programs of its `examples/` folder, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<DocExample>,
}

/// A program of a library's `examples/` folder: `examples/<name>.ebe`, or a directory
/// `examples/<name>/` with its `main` in `main.ebe`. `ebe run --example <name>` runs it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocExample {
    pub name: String,
    /// What it shows: the `//!` comment its main file starts with.
    pub doc: Option<String>,
    /// Its files, the one with `main` first, as they are shown: without the `//!` comment
    /// and the `// Output:` comment of the main file, and without region markers.
    pub files: Vec<DocExampleFile>,
    /// What it prints, from the `// Output:` comment its main file ends with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocExampleFile {
    /// From the library's directory: `vendor/raylib/examples/flappy.ebe`, `vendor/ebegine/examples/sled/main.ebe`.
    pub path: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPackage {
    /// `""` for the root package, `geometry/shapes` for one below it.
    pub path: String,
    /// The library it belongs to, by name; see [`DocLibrary`].
    #[serde(default)]
    pub library: String,
    /// What the package is about: the `//!` comment of the file named after it
    /// (`shapes/shapes.ebe`), or those of all its files when it has no such file.
    pub doc: Option<String>,
    /// Its files, in the order of their names.
    #[serde(default)]
    pub files: Vec<DocFile>,
    /// Public items by name. Methods are listed with their type.
    pub items: Vec<DocItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocFile {
    /// Logical path: `src/shapes/circle.ebe`, `core/vec.ebe`, `raylib/draw.ebe`.
    pub path: String,
    /// The `//!` comment it starts with, when that is not the package's.
    pub doc: Option<String>,
    /// It says it was written by a program and is not to be edited: bindings of a C library.
    #[serde(default)]
    pub generated: bool,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    Struct,
    Enum,
    Trait,
    /// A built-in type with the methods `core` gives it: `str`, `i32`, `[T]`.
    Prim,
    #[default]
    Fn,
    Const,
    Static,
    /// `type Name = Type;`
    Type,
}

impl DocKind {
    /// Whether things of this kind have a page of their own.
    pub fn has_page(self) -> bool {
        matches!(self, DocKind::Struct | DocKind::Enum | DocKind::Trait | DocKind::Prim)
    }

    /// The word for the kind, as in addresses: `struct.Circle`.
    pub fn word(self) -> &'static str {
        match self {
            DocKind::Struct => "struct",
            DocKind::Enum => "enum",
            DocKind::Trait => "trait",
            DocKind::Prim => "prim",
            DocKind::Fn => "fn",
            DocKind::Const => "const",
            DocKind::Static => "static",
            DocKind::Type => "type",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocItem {
    pub name: String,
    pub kind: DocKind,
    /// The declaration as source text, without bodies and without what is private.
    pub signature: Vec<DocPiece>,
    pub doc: Option<String>,
    /// Where it is declared.
    #[serde(default)]
    pub source: Option<DocSource>,
    /// What its `#[cfg(..)]` attributes, and those of the impl or block it is in, say:
    /// `os = "windows"`. Items the build leaves out are not described at all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cfg: Vec<String>,
    /// A function of a C library, declared in an `extern` block.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_extern: bool,
    /// A method of a trait that has a body, or a constant of one that has a default, which an
    /// impl need not write.
    #[serde(default, skip_serializing_if = "is_false")]
    pub provided: bool,
    /// `#[deprecated]`, with its note (empty when it gives none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    /// The systems it is there on, when descriptions made on several were merged and some
    /// lack it: `linux-x86_64`. Empty when it is there on all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// Public fields of a struct.
    pub fields: Vec<DocMember>,
    /// Variants of an enum.
    pub variants: Vec<DocMember>,
    /// Public methods of a struct, an enum or a built-in type, in the order they are
    /// written; the constants and methods a trait declares.
    pub methods: Vec<DocItem>,
    /// The traits a type implements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impls: Vec<DocImpl>,
    /// The impls of a trait.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub implementors: Vec<DocImpl>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Where something is declared: a file, by its logical path, and a line counted from one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocSource {
    pub file: String,
    pub line: u32,
}

/// An impl of a trait: `impl<T: Display> Display for Vec<T>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocImpl {
    pub signature: Vec<DocPiece>,
    /// The trait, when it has a page.
    pub trait_link: Option<DocLink>,
    /// The type, when it has a page.
    pub ty_link: Option<DocLink>,
    /// `impl !Sync for Cell<T>`: the type does not implement the trait.
    #[serde(default, skip_serializing_if = "is_false")]
    pub negative: bool,
    pub source: Option<DocSource>,
}

/// A field or a variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocMember {
    pub name: String,
    pub signature: Vec<DocPiece>,
    pub doc: Option<String>,
    /// The named fields of a variant.
    pub fields: Vec<DocMember>,
}

/// A stretch of a declaration's text. One that names a documented type says which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPiece {
    pub text: String,
    pub link: Option<DocLink>,
}

/// A documented struct, enum, trait or built-in type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DocLink {
    pub package: String,
    pub name: String,
    pub kind: DocKind,
}

/// The name of a built-in type's page, from the key of its table of methods: `[]` is the
/// slice `[T]`, `[mut]` the mutable one.
pub fn prim_page(key: &str) -> &str {
    match key {
        "[]" => "slice",
        "[mut]" => "slice_mut",
        other => other,
    }
}
