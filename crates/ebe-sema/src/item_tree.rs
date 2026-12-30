//! Per-file summary of declarations, detached from the syntax tree.
//!
//! The item tree holds everything other files can observe about a file (names, signatures,
//! field lists) in unresolved form. Function bodies are not part of it.

use ebe_syntax::ast::{self, AstNode};
use ebe_syntax::{SyntaxNode, TextRange};
use serde::{Deserialize, Serialize};

use crate::cfg::{self, Features};
use crate::consteval::{self, ConstExpr};
use crate::ty::{ClosureKind, Diagnostic, Lit, Span};

pub fn span(range: TextRange) -> Span {
    (range.start().into(), range.end().into())
}

fn node_span(node: &SyntaxNode) -> Span {
    span(node.text_range())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TypeRef {
    Path {
        segments: Vec<String>,
        args: Vec<TypeRef>,
        span: Span,
    },
    Ref(Box<TypeRef>, bool),
    Ptr(Box<TypeRef>),
    /// The length is a constant expression; `None` when it is not one.
    Array(Box<TypeRef>, Option<ConstExpr>, Span),
    /// `[mut T]`
    SliceMut(Box<TypeRef>),
    Slice(Box<TypeRef>),
    FnPtr(Vec<TypeRef>, Box<TypeRef>),
    /// `(A, B)`
    Tuple(Vec<TypeRef>, Span),
    /// `|A, B| -> R`, `send |A| -> R`, `sync |A| -> R`
    Closure(ClosureKind, Vec<TypeRef>, Box<TypeRef>),
    /// `dyn Shape`
    Dyn(Box<TraitBoundRef>),
    /// `impl A + B`: only in the result of a function.
    Impl(Vec<TraitBoundRef>, Span),
    Unit,
    Never,
    /// `_`: worked out from how the value is used, where a body allows it.
    Infer(Span),
    Error,
}

/// A trait as a bound names it: `Shape`, `Add<f64>`, `Iterator<Item = i32>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitBoundRef {
    pub path: Vec<String>,
    pub args: Vec<TypeRef>,
    /// `Item = i32`: what the trait's associated types have to be.
    pub assoc: Vec<(String, TypeRef)>,
    /// Written with a question mark: `?Sized`.
    pub maybe: bool,
    pub span: Span,
}

/// `T: A + B`, from a generic parameter list or a `where` clause.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WherePred {
    pub subject: TypeRef,
    pub bounds: Vec<TraitBoundRef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemTree {
    pub defs: Vec<Def>,
    pub impls: Vec<ImplBlock>,
    pub uses: Vec<UseDecl>,
    pub diagnostics: Vec<Diagnostic>,
    /// The index of each definition's `DefId`, by its position in `defs`: see `assign_keys`.
    pub keys: Vec<u32>,
    /// The file has `unchecked` code, which can write through a `&`.
    pub unchecked: bool,
}

impl ItemTree {
    /// The index of the `DefId` of the definition at `position` in `defs`.
    pub fn def_index(&self, position: usize) -> u32 {
        self.keys[position]
    }

    /// The definition whose `DefId` has the index `index`.
    pub fn def(&self, index: u32) -> Option<&Def> {
        let position = self.keys.iter().position(|key| *key == index)?;
        self.defs.get(position)
    }
}

/// The largest index of a definition: a closure's `DefId` holds its owner's index in 21 bits.
pub const MAX_DEF_INDEX: u32 = 0x1f_ffff;

/// Give each definition the index of its `DefId`, made from what the definition is (its kind,
/// the impl or trait it is in, its name, and how many like it come before it) rather than
/// where it is in the file. Adding or removing one definition leaves the others' indices as
/// they were, and with them their symbols and everything compiled from code that uses them.
/// Two that hash alike are told apart by the one written later taking the next free index.
fn assign_keys(tree: &mut ItemTree) {
    let impls: Vec<String> = tree
        .impls
        .iter()
        .map(|imp| without_spans(&format!("{:?} for {:?}", imp.trait_ref, imp.target)))
        .collect();
    let mut seen: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut taken: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut keys = Vec::with_capacity(tree.defs.len());
    for def in &tree.defs {
        let kind = match def.kind {
            DefKind::Fn(_) => "fn",
            DefKind::Struct(_) => "struct",
            DefKind::Enum(_) => "enum",
            DefKind::Const(_) => "const",
            DefKind::Static(_) => "static",
            DefKind::Trait(_) => "trait",
            DefKind::TypeAlias(_) => "type",
            DefKind::SchemaNewtype(_) => "schema",
            DefKind::Api(_) => "api",
            DefKind::OpenApiImport(_) => "openapi",
        };
        let container = match (def.parent_impl, def.parent_trait) {
            (Some(index), _) => {
                format!("impl {}", impls.get(index as usize).map_or("", String::as_str))
            }
            (None, Some(index)) => {
                format!("trait {}", tree.defs.get(index as usize).map_or("", |d| d.name.as_str()))
            }
            (None, None) => String::new(),
        };
        let what = format!("{kind} {container} {}", def.name);
        let count = seen.entry(what.clone()).or_insert(0);
        let mut key = fnv32(&format!("{what} #{count}")) & MAX_DEF_INDEX;
        *count += 1;
        while !taken.insert(key) {
            key = (key + 1) & MAX_DEF_INDEX;
        }
        keys.push(key);
    }
    tree.keys = keys;
}

fn fnv32(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5u32, |hash, byte| (hash ^ byte as u32).wrapping_mul(0x0100_0193))
}

/// `Debug` text of syntax with its spans taken out: every `(<digits>, <digits>)`.
fn without_spans(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            let digits =
                |from: usize| bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
            let first = digits(i + 1);
            let comma = i + 1 + first;
            if first > 0 && bytes[comma..].starts_with(b", ") {
                let second = digits(comma + 2);
                let close = comma + 2 + second;
                if second > 0 && bytes.get(close) == Some(&b')') {
                    i = close + 1;
                    continue;
                }
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Def {
    pub name: String,
    pub is_pub: bool,
    pub kind: DefKind,
    /// Own generic parameters (not including those of an enclosing impl).
    pub generics: Vec<String>,
    /// What the item asks of its own generic parameters.
    pub bounds: Vec<WherePred>,
    /// Index into `ItemTree::impls` for methods.
    pub parent_impl: Option<u32>,
    /// Index into `ItemTree::defs` of the trait that declares this method.
    pub parent_trait: Option<u32>,
    pub name_span: Span,
    pub span: Span,
    pub doc: Option<String>,
    /// `#[deprecated]` or `#[deprecated("what to use instead")]`, with the note (empty
    /// when none is given): every use outside deprecated items is warned about.
    #[serde(default)]
    pub deprecated: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DefKind {
    Fn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Const(ConstDecl),
    Static(StaticDecl),
    Trait(TraitDecl),
    /// `type Name<T> = Type;`: another name for a type, replaced by it where it is used.
    TypeAlias(TypeRef),
    /// `schema Name = Base where { ... };`: nominal constrained schema newtype.
    SchemaNewtype(SchemaNewtypeDecl),
    /// `api Name { ... }`: first-class OpenAPI 3.1 HTTP API contract.
    Api(ApiDecl),
    /// `openapi alias from "path.yaml";`: compile-time OpenAPI specification import.
    OpenApiImport(OpenApiImportDecl),
}

/// One constraint inside `where { min: 1, max: 100, pattern: "^[a-z]+$" }`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchemaConstraintRef {
    pub name: String,
    pub value: Option<ConstExpr>,
    pub raw_text: String,
    pub span: Span,
}

/// Wire tagging strategy on a `schema enum`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SchemaTagging {
    #[default]
    External,
    Internal {
        tag: String,
    },
    Adjacent {
        tag: String,
        content: String,
    },
    Untagged,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchemaNewtypeDecl {
    pub base: TypeRef,
    pub constraints: Vec<SchemaConstraintRef>,
    pub copy: bool,
    pub attrs: Vec<MetaAttr>,
    #[serde(default)]
    pub must_use: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiInfoFieldDecl {
    pub name: String,
    pub value: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiSecurityDecl {
    pub name: String,
    pub kind: String,
    pub options: Vec<(String, Option<String>)>,
    pub doc: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiParamDecl {
    /// `"path"`, `"query"`, `"header"`, `"cookie"`, or `"body"`.
    pub kind: String,
    pub name: String,
    pub wire_name: Option<String>,
    pub ty: TypeRef,
    pub constraints: Vec<SchemaConstraintRef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiResponseDecl {
    pub status: String,
    pub status_span: Span,
    pub ty: TypeRef,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiRouteDecl {
    pub method: String,
    pub method_span: Span,
    pub path: String,
    pub path_span: Span,
    pub op_id: String,
    pub op_span: Span,
    pub params: Vec<ApiParamDecl>,
    pub responses: Vec<ApiResponseDecl>,
    pub auth: Vec<String>,
    pub doc: Option<String>,
    pub deprecated: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApiDecl {
    pub info: Vec<ApiInfoFieldDecl>,
    pub securities: Vec<ApiSecurityDecl>,
    pub routes: Vec<ApiRouteDecl>,
    /// `#[conforms_to(pkg::Api)]` or `#[conforms_to("Api")]`
    #[serde(default)]
    pub conforms_to: Option<String>,
    #[serde(default)]
    pub attrs: Vec<MetaAttr>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OpenApiImportDecl {
    pub path: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TraitDecl {
    /// `trait Ord: Eq`
    pub supertraits: Vec<TraitBoundRef>,
    /// `type Item;`
    pub assoc_types: Vec<(String, Span)>,
    /// `type Target: ?Sized;`: the associated types that may be a `dyn` type.
    pub assoc_unsized: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SelfKind {
    Value,
    Ref,
    RefMut,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamDecl {
    pub name: String,
    pub ty: TypeRef,
    pub mutable: bool,
    pub span: Span,
}

/// What a `#[..]` of a function of the core library says about memory, for the warning about
/// references that a change leaves stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Memory {
    /// `#[frees_argument]`: may free or move the memory the first argument points at.
    FreesArgument,
    /// `#[empties_self]`: ends every element of `self`, and keeps its memory.
    EmptiesSelf,
    /// `#[reserves_room]`: `self`, or the result, has room to grow without moving.
    ReservesRoom,
}

impl Memory {
    const ALL: &[(&str, Memory)] = &[
        ("frees_argument", Memory::FreesArgument),
        ("empties_self", Memory::EmptiesSelf),
        ("reserves_room", Memory::ReservesRoom),
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FnDecl {
    pub self_param: Option<SelfKind>,
    pub params: Vec<ParamDecl>,
    pub ret: TypeRef,
    pub unchecked: bool,
    #[serde(default)]
    pub is_const: bool,
    pub has_body: bool,
    /// `Some(abi)` for functions declared in an `extern` block.
    pub extern_abi: Option<String>,
    /// Library from `#[link(name = "...")]` on the extern block.
    pub link_lib: Option<String>,
    /// Symbol to link against when it differs from the function name: `#[link_name("sqrt")]`.
    pub link_name: Option<String>,
    /// An extern function whose operation the compiler understands: `#[builtin("sqrt")]`.
    #[serde(default)]
    pub builtin: Option<String>,
    /// Marked `#[test]`: run by `ebe test`.
    pub test: Option<TestAttr>,
    /// Marked `#[track_caller]`: panics inside, and `caller_location()`, report where the
    /// function was called from.
    pub track_caller: bool,
    /// Marked `#[points_into_self]`, in the core library: the result points into what `self`
    /// points into, or into memory that `self` owns. Raw pointers hide this from the compiler.
    #[serde(default)]
    pub points_into_self: bool,
    /// What a function of the core library does to memory that its body does not show.
    #[serde(default)]
    pub memory: Option<Memory>,
    /// Ends in `...`: a C function that takes more arguments than it names.
    pub variadic: bool,
    /// `#[export]` or `#[export("name")]`: the function is the program's or the library's
    /// under this name, as C names functions, for C and the systems loaders to find.
    #[serde(default)]
    pub export: Option<String>,
    /// `#[must_use]` or `#[must_use("why")]`: a call whose result is left unused is warned
    /// about, with the reason when one is given (empty otherwise).
    #[serde(default)]
    pub must_use: Option<String>,
    /// `#[inline]` or `#[inline(never)]`.
    #[serde(default)]
    pub inline: Option<Inline>,
    /// `#[cold]`: the function is seldom called; optimisers treat paths into it as unlikely.
    #[serde(default)]
    pub cold: bool,
    /// `#[optimize(speed)]`, `(size)` or `(none)`: how the function is built, whatever the
    /// profile says for its package.
    #[serde(default)]
    pub optimize: Option<Optimize>,
}

/// What `#[inline]` asks of the optimiser. Only LLVM release builds act on it: Cranelift
/// does not inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Inline {
    /// `#[inline]`: a hint that calls are worth replacing with the body.
    Hint,
    /// `#[inline(never)]`: calls stay calls.
    Never,
}

/// What `#[optimize]` asks of the code generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Optimize {
    /// `#[optimize(none)]`: as written, and never inlined.
    None,
    /// `#[optimize(speed)]`.
    Speed,
    /// `#[optimize(size)]`: for speed, without making the code larger.
    Size,
}

/// What `#[test]` says about a test: `#[test(ignore = "needs a display")]`,
/// `#[test(panics = "out of bounds")]`, `#[test(allow_leaks = "the cache is never freed")]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TestAttr {
    /// Run only when asked for, with the reason given (which may be empty).
    pub ignore: Option<String>,
    /// Passes only by panicking with a message that contains this text.
    pub panics: Option<String>,
    /// Memory it leaves allocated is not looked for, for the reason given.
    pub allow_leaks: Option<String>,
}

/// An attribute the compiler does not interpret: `#[name]`, `#[name("text")]` or
/// `#[name(key = "text", flag, n = 3)]` on a field or variant of a `#[reflect]` type. It is
/// kept as data for programs to read through reflection.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MetaAttr {
    pub name: String,
    /// `(key, value)`: the key is empty for a bare literal, the value for a bare name.
    pub args: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeRef,
    pub is_pub: bool,
    pub span: Span,
    pub doc: Option<String>,
    pub attrs: Vec<MetaAttr>,
    #[serde(default)]
    pub constraints: Vec<SchemaConstraintRef>,
    #[serde(default)]
    pub deprecated: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub write_only: bool,
    #[serde(default)]
    pub flatten: bool,
    #[serde(default)]
    pub skip: bool,
    #[serde(default)]
    pub rename: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructDecl {
    pub fields: Vec<FieldDecl>,
    /// Declared as `struct Id(u32);`: the fields are named `0`, `1` and so on, and the
    /// struct's name is a function that constructs it.
    #[serde(default)]
    pub tuple: bool,
    pub copy: bool,
    /// Marked `#[reflect]`: programs can ask for a description of the type.
    pub reflect: bool,
    /// Attributes of the type's own that the compiler gives no meaning, kept as data for
    /// reflection; only a `#[reflect]` type has any.
    pub attrs: Vec<MetaAttr>,
    /// `#[simd]`: four lanes of one 32-bit number type that the processor works on at once.
    #[serde(default)]
    pub simd: bool,
    /// `#[keep_order]`: the fields are in this order on purpose.
    #[serde(default)]
    pub keep_order: bool,
    /// `#[must_use]`, with its reason: a value of the type left unused is warned about.
    #[serde(default)]
    pub must_use: Option<String>,
    /// Declared with `schema struct`: implies `#[reflect]` and compile-time OpenAPI checking.
    #[serde(default)]
    pub is_schema: bool,
    /// `#[strict]`: emits `additionalProperties: false` and rejects unknown keys in JSON.
    #[serde(default)]
    pub strict: bool,
    /// `#[rename_all("camelCase")]` or `#[json(rename_all = "camelCase")]`.
    #[serde(default)]
    pub rename_all: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VariantKind {
    Unit,
    Tuple,
    Record,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantDecl {
    pub name: String,
    pub kind: VariantKind,
    pub fields: Vec<FieldDecl>,
    /// The number given with `Name = value`: `Some(None)` when it is not a constant
    /// expression.
    pub discriminant: Option<Option<ConstExpr>>,
    pub span: Span,
    pub doc: Option<String>,
    pub attrs: Vec<MetaAttr>,
    #[serde(default)]
    pub deprecated: Option<String>,
    #[serde(default)]
    pub rename: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnumDecl {
    pub variants: Vec<VariantDecl>,
    pub copy: bool,
    pub reflect: bool,
    pub attrs: Vec<MetaAttr>,
    /// `#[must_use]`, with its reason, as for a struct.
    #[serde(default)]
    pub must_use: Option<String>,
    /// Declared with `schema enum`: implies `#[reflect]` and compile-time OpenAPI checking.
    #[serde(default)]
    pub is_schema: bool,
    /// Tagging clause (`by "kind"`, `by "type" content "data"`, or `untagged`).
    #[serde(default)]
    pub tagging: SchemaTagging,
    /// `#[rename_all("...")]` or `#[json(rename_all = "...")]`.
    #[serde(default)]
    pub rename_all: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstDecl {
    pub ty: TypeRef,
    /// The initialiser; `None` when it is not a constant expression.
    pub value: Option<ConstExpr>,
    /// Whether a value is written at all: a constant of a trait need not have one.
    pub has_value: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImplBlock {
    pub generics: Vec<String>,
    pub bounds: Vec<WherePred>,
    /// The trait of `impl Trait for Type`.
    pub trait_ref: Option<TraitBoundRef>,
    pub target: TypeRef,
    /// `type Item = i32;`
    pub assoc_types: Vec<(String, TypeRef, Span)>,
    /// `unchecked impl`: a promise about the type that the compiler takes on trust.
    pub unchecked: bool,
    /// `impl !Trait for Type`: the type does not implement the trait.
    pub negative: bool,
    /// From `impl` to the end of the type, for messages about the impl as a whole.
    pub header_span: Span,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UseDecl {
    pub path: Vec<String>,
    pub alias: Option<String>,
    pub span: Span,
    /// The whole `use` item, which the path may share with others in a list.
    pub item: Span,
}

impl UseDecl {
    /// The name this import introduces into the file scope.
    pub fn local_name(&self) -> &str {
        self.alias.as_deref().or(self.path.last().map(String::as_str)).unwrap_or("")
    }
}

/// The path of the type an impl without type parameters is for, when it is written as a
/// plain name, which its constants take `Self` to be.
fn impl_const_self(i: &ast::Impl) -> Option<Vec<String>> {
    if i.generic_params().is_some() {
        return None;
    }
    match lower_type(i.target()) {
        TypeRef::Path { segments, args, .. } if args.is_empty() => Some(segments),
        _ => None,
    }
}

/// `Self` in a path of a constant expression, as in `Self::ZERO` or `Self { x: 0 }`, made
/// the path of the type the impl is for.
fn replace_self_path(path: &mut Vec<String>, self_path: &[String]) {
    if path.first().is_some_and(|s| s == "Self") {
        path.splice(0..1, self_path.iter().cloned());
    }
}

/// Whether a `static` initializer expression is purely compile-time constant (literals,
/// operators, arrays, repeats, `include_str`/`include_bytes`) with no references to other
/// statics or runtime functions.
fn is_pure_static_const(expr: &ConstExpr) -> bool {
    match expr {
        ConstExpr::Lit(_) => true,
        ConstExpr::Call { path, args } => {
            matches!(path.as_slice(), [name] if name == "include_str" || name == "include_bytes")
                && args.len() == 1
                && matches!(&args[0], ConstExpr::Lit(crate::ty::Lit::Str(_)))
        }
        ConstExpr::Neg(e) | ConstExpr::Not(e) | ConstExpr::Cast(e, _) => is_pure_static_const(e),
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b) => is_pure_static_const(a) && is_pure_static_const(b),
        ConstExpr::If { cond, then_br, else_br } => {
            is_pure_static_const(cond)
                && is_pure_static_const(then_br)
                && is_pure_static_const(else_br)
        }
        ConstExpr::Array(items) | ConstExpr::Tuple(items) => items.iter().all(is_pure_static_const),
        _ => false,
    }
}

fn replace_self_in_const(expr: &mut ConstExpr, self_path: &[String]) {
    match expr {
        ConstExpr::Lit(_) => {}
        ConstExpr::Path(path) => replace_self_path(path, self_path),
        ConstExpr::Neg(e) | ConstExpr::Not(e) => replace_self_in_const(e, self_path),
        ConstExpr::Binary(_, a, b)
        | ConstExpr::Logic { lhs: a, rhs: b, .. }
        | ConstExpr::Repeat(a, b) => {
            replace_self_in_const(a, self_path);
            replace_self_in_const(b, self_path);
        }
        ConstExpr::Cast(e, ty) => {
            replace_self_in_const(e, self_path);
            replace_self_in_type(ty, self_path);
        }
        ConstExpr::Struct { path, fields, base } => {
            replace_self_path(path, self_path);
            for (_, f) in fields {
                replace_self_in_const(f, self_path);
            }
            if let Some(b) = base {
                replace_self_in_const(b, self_path);
            }
        }
        ConstExpr::Call { path, args } => {
            replace_self_path(path, self_path);
            for a in args {
                replace_self_in_const(a, self_path);
            }
        }
        ConstExpr::Tuple(elems) | ConstExpr::Array(elems) => {
            for e in elems {
                replace_self_in_const(e, self_path);
            }
        }
        ConstExpr::If { cond, then_br, else_br } => {
            replace_self_in_const(cond, self_path);
            replace_self_in_const(then_br, self_path);
            replace_self_in_const(else_br, self_path);
        }
        ConstExpr::Field(e, _) => replace_self_in_const(e, self_path),
        ConstExpr::Index(a, b) => {
            replace_self_in_const(a, self_path);
            replace_self_in_const(b, self_path);
        }
        ConstExpr::SizeOf(ty) | ConstExpr::AlignOf(ty) => replace_self_in_type(ty, self_path),
    }
}

fn replace_self_in_type(ty: &mut TypeRef, self_path: &[String]) {
    match ty {
        TypeRef::Path { segments, args, .. } => {
            replace_self_path(segments, self_path);
            for a in args {
                replace_self_in_type(a, self_path);
            }
        }
        TypeRef::Ref(t, _) | TypeRef::Ptr(t) | TypeRef::SliceMut(t) | TypeRef::Slice(t) => {
            replace_self_in_type(t, self_path)
        }
        TypeRef::Array(t, len, _) => {
            replace_self_in_type(t, self_path);
            if let Some(len) = len {
                replace_self_in_const(len, self_path);
            }
        }
        TypeRef::FnPtr(params, ret) | TypeRef::Closure(_, params, ret) => {
            for p in params {
                replace_self_in_type(p, self_path);
            }
            replace_self_in_type(ret, self_path);
        }
        TypeRef::Tuple(elems, _) => {
            for e in elems {
                replace_self_in_type(e, self_path);
            }
        }
        TypeRef::Dyn(_)
        | TypeRef::Impl(..)
        | TypeRef::Unit
        | TypeRef::Never
        | TypeRef::Infer(_)
        | TypeRef::Error => {}
    }
}

// --- lowering from the AST ------------------------------------------------------------------

pub fn lower_type(ty: Option<ast::Type>) -> TypeRef {
    let Some(ty) = ty else { return TypeRef::Error };
    match ty {
        ast::Type::Path(p) => {
            let Some(path) = p.path() else { return TypeRef::Error };
            let mut segments = Vec::new();
            let mut args = Vec::new();
            for seg in path.segments() {
                match seg.text() {
                    Some(t) => segments.push(t),
                    None => return TypeRef::Error,
                }
                if let Some(ga) = seg.generic_args() {
                    args = ga.types().map(|t| lower_type(Some(t))).collect();
                }
            }
            if segments.is_empty() {
                return TypeRef::Error;
            }
            TypeRef::Path { segments, args, span: node_span(p.syntax()) }
        }
        ast::Type::Ref(r) => TypeRef::Ref(Box::new(lower_type(r.ty())), r.is_mut()),
        ast::Type::Ptr(p) => TypeRef::Ptr(Box::new(lower_type(p.ty()))),
        ast::Type::Array(a) => {
            let len = consteval::lower(a.len());
            TypeRef::Array(Box::new(lower_type(a.ty())), len, node_span(a.syntax()))
        }
        ast::Type::Slice(s) if s.is_mut() => TypeRef::SliceMut(Box::new(lower_type(s.ty()))),
        ast::Type::Slice(s) => TypeRef::Slice(Box::new(lower_type(s.ty()))),
        ast::Type::FnPtr(f) => {
            let params = f.params().map(|t| lower_type(Some(t))).collect();
            let ret = match f.ret() {
                Some(t) => lower_type(Some(t)),
                None => TypeRef::Unit,
            };
            TypeRef::FnPtr(params, Box::new(ret))
        }
        ast::Type::Tuple(t) => {
            TypeRef::Tuple(t.types().map(|t| lower_type(Some(t))).collect(), node_span(t.syntax()))
        }
        ast::Type::Closure(c) => {
            let params = c.params().map(|t| lower_type(Some(t))).collect();
            let ret = match c.ret() {
                Some(t) => lower_type(Some(t)),
                None => TypeRef::Unit,
            };
            let kind = ClosureKind::from_words(&c.kind_words()).unwrap_or(ClosureKind::Plain);
            TypeRef::Closure(kind, params, Box::new(ret))
        }
        ast::Type::Dyn(d) => match d.bound().and_then(|b| lower_bound(&b)) {
            Some(bound) => TypeRef::Dyn(Box::new(bound)),
            None => TypeRef::Error,
        },
        ast::Type::Impl(i) => TypeRef::Impl(
            i.bounds().filter_map(|b| lower_bound(&b)).collect(),
            node_span(i.syntax()),
        ),
        ast::Type::Unit(_) => TypeRef::Unit,
        ast::Type::Never(_) => TypeRef::Never,
        ast::Type::Infer(t) => TypeRef::Infer(node_span(t.syntax())),
    }
}

pub fn lower_bound(bound: &ast::TypeBound) -> Option<TraitBoundRef> {
    lower_path_bound(&bound.path()?, bound.is_maybe(), node_span(bound.syntax()))
}

fn lower_path_bound(path: &ast::Path, maybe: bool, span: Span) -> Option<TraitBoundRef> {
    let mut segments = Vec::new();
    let mut args = Vec::new();
    let mut assoc = Vec::new();
    for seg in path.segments() {
        segments.push(seg.text()?);
        if let Some(ga) = seg.generic_args() {
            args = ga.types().map(|t| lower_type(Some(t))).collect();
            assoc = ga
                .assoc_args()
                .filter_map(|a| Some((a.name_ref()?.text(), lower_type(a.ty()))))
                .collect();
        }
    }
    Some(TraitBoundRef { path: segments, args, assoc, maybe, span })
}

/// An attribute of Rust that Ebe has no need of, with what to write instead.
fn rust_attribute(attr: &ast::Attr, name: &str) -> Diagnostic {
    let range = attr.syntax().text_range();
    let span: Span = (range.start().into(), range.end().into());
    let (message, replacement) = if name == "no_mangle" {
        ("Ebe has no `#[no_mangle]`: write `#[export]` to name a function for C", "#[export]")
    } else {
        let message = "Ebe has no `derive`: every type has `.clone()`, `==` and `{}` already, and \
                       `#[copy]` makes a copy type";
        let copy = attr.syntax().text().to_string().contains("Copy");
        (message, if copy { "#[copy]" } else { "" })
    };
    let data =
        crate::ty::DiagData { edits: vec![(span, replacement.to_string())], ..Default::default() };
    Diagnostic::error(span, message).with_code(crate::ty::Code::Foreign).with_data(data)
}

/// The bounds of a generic parameter list and a `where` clause, as one list.
fn bounds_of(
    params: Option<ast::GenericParams>,
    clause: Option<ast::WhereClause>,
) -> Vec<WherePred> {
    let mut out = Vec::new();
    for p in params.into_iter().flat_map(|g| g.params().collect::<Vec<_>>()) {
        let Some(name) = p.name() else { continue };
        let bounds: Vec<TraitBoundRef> = p.bounds().filter_map(|b| lower_bound(&b)).collect();
        if bounds.is_empty() {
            continue;
        }
        let span = node_span(name.syntax());
        out.push(WherePred {
            subject: TypeRef::Path { segments: vec![name.text()], args: Vec::new(), span },
            bounds,
            span: node_span(p.syntax()),
        });
    }
    for pred in clause.into_iter().flat_map(|c| c.preds().collect::<Vec<_>>()) {
        let bounds: Vec<TraitBoundRef> = pred.bounds().filter_map(|b| lower_bound(&b)).collect();
        out.push(WherePred {
            subject: lower_type(pred.ty()),
            bounds,
            span: node_span(pred.syntax()),
        });
    }
    out
}

fn generics_of(params: Option<ast::GenericParams>) -> Vec<String> {
    params
        .into_iter()
        .flat_map(|g| g.params().collect::<Vec<_>>())
        .filter_map(|p| p.name().map(|n| n.text()))
        .collect()
}

struct Ctx<'f> {
    tree: ItemTree,
    features: &'f Features,
}

/// The operating system programs are built for, as `#[cfg(os = "..")]` names it.
pub fn target_os() -> &'static str {
    crate::target::current().cfg_os()
}

/// The family of the operating system programs are built for: `"windows"` for Windows,
/// `"unix"` for every other system.
pub fn target_family() -> &'static str {
    crate::target::current().cfg_family()
}

/// The processor architecture programs are built for; `"wasm32"` in the browser.
pub fn target_arch() -> &'static str {
    crate::target::current().cfg_arch()
}

/// `static NAME: Type = value;`. The value is an expression like any other, checked with
/// the bodies of the file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StaticDecl {
    pub ty: TypeRef,
    /// `#[thread_local]`: every thread has a value of its own.
    pub thread_local: bool,
    /// Where the type is written, for messages about it.
    pub ty_span: Span,
    /// True when the initializer is a pure constant / `include_str` / `include_bytes` expression
    /// that can be promoted directly to read-only static data without lazy init.
    #[serde(default)]
    pub pure_const_init: bool,
}

/// What `#[deprecated]` or `#[deprecated("note")]` on an item says: the note, empty when
/// none is given.
fn deprecated_attr(node: &SyntaxNode) -> Option<String> {
    ast::attrs(node)
        .find(|a| a.name().as_deref() == Some("deprecated"))
        .map(|a| a.first_string().unwrap_or_default())
}

/// What `#[must_use]` or `#[must_use("why")]` on an item says: the reason, empty when none
/// is given.
fn must_use_attr(node: &SyntaxNode) -> Option<String> {
    ast::attrs(node)
        .find(|a| a.name().as_deref() == Some("must_use"))
        .map(|a| a.first_string().unwrap_or_default())
}

/// `#[allow(..)]`, which goes wherever an attribute can be written. The item tree keeps
/// nothing of it: the engine reads it when it sets the levels of a file's warnings.
const ALLOW: &str = "allow";

/// Every other attribute the compiler understands, with the items it belongs on.
const ATTRIBUTES: &[(&str, &str)] = &[
    ("cfg", "items, fields, variants, statements, match arms and fields of struct literals"),
    ("cold", "functions outside `extern` blocks"),
    ("copy", "structs and enums"),
    ("deprecated", "functions, structs, enums, traits, type aliases, constants and statics"),
    ("export", "functions outside `impl` blocks, traits and `extern` blocks"),
    ("link", "`extern` blocks"),
    ("inline", "functions outside `extern` blocks"),
    ("keep_order", "structs"),
    ("link_name", "functions in `extern` blocks"),
    ("builtin", "functions in `extern` blocks"),
    ("must_use", "functions, structs and enums"),
    ("optimize", "functions outside `extern` blocks"),
    ("points_into_self", "methods of the core library"),
    ("empties_self", "methods of the core library"),
    ("frees_argument", "functions of the core library"),
    ("reserves_room", "methods of the core library"),
    ("reflect", "structs and enums"),
    ("simd", "structs of the core library"),
    ("test", "functions outside `impl` and `extern` blocks"),
    ("thread_local", "statics"),
    (
        "track_caller",
        "functions outside traits and `extern` blocks, and methods of `impl Type` blocks",
    ),
];

impl Ctx<'_> {
    /// The attributes of a field or variant. The compiler gives them no meaning; inside a
    /// `#[reflect]` type they become data a program can read.
    fn meta_attrs(&mut self, node: &SyntaxNode, reflect: bool) -> Vec<MetaAttr> {
        let mut out = Vec::new();
        for attr in ast::attrs(node) {
            let Some(name) = attr.name() else { continue };
            let span = node_span(attr.syntax());
            if name == "cfg" {
                if let Err(message) = cfg::parse(&attr, self.features) {
                    self.tree.diagnostics.push(Diagnostic::error(span, message));
                }
                continue;
            }
            if name == "deprecated" || name == ALLOW {
                continue;
            }
            if let Some((_, place)) = ATTRIBUTES.iter().find(|(known, _)| *known == name) {
                if name == "reflect"
                    && reflect
                    && let Some(args) = attr.args()
                    && args.len() == 1
                    && args[0].key == "skip"
                    && args[0].value.is_empty()
                {
                    out.push(MetaAttr {
                        name,
                        args: vec![(args[0].key.clone(), args[0].value.clone())],
                    });
                    continue;
                }
                self.tree.diagnostics.push(Diagnostic::error(
                    span,
                    format!("`#[{name}]` is only allowed on {place}"),
                ));
                continue;
            }
            if !reflect {
                self.tree.diagnostics.push(Diagnostic::error(
                    span,
                    format!(
                        "`#[{name}]` has no effect here: attributes on fields and variants are \
                         read through reflection, so the type must be marked `#[reflect]`"
                    ),
                ));
                continue;
            }
            match attr.args() {
                Some(args) => out.push(MetaAttr {
                    name,
                    args: args.into_iter().map(|a| (a.key, a.value)).collect(),
                }),
                None => self.tree.diagnostics.push(Diagnostic::error(
                    span,
                    format!(
                        "the arguments of `#[{name}(..)]` must be literals, names or \
                         `name = literal` pairs, as in `#[{name}(\"text\", flag, limit = 3)]`"
                    ),
                )),
            }
        }
        out
    }

    /// The attributes of a `#[reflect]` struct or enum that are not the compiler's own: data
    /// for reflection, as those of its fields are.
    fn type_meta_attrs(&mut self, node: &SyntaxNode) -> Vec<MetaAttr> {
        let mut out = Vec::new();
        for attr in ast::attrs(node) {
            let Some(name) = attr.name() else { continue };
            if name == "cfg" || name == ALLOW || ATTRIBUTES.iter().any(|(known, _)| *known == name)
            {
                continue;
            }
            match attr.args() {
                Some(args) => out.push(MetaAttr {
                    name,
                    args: args.into_iter().map(|a| (a.key, a.value)).collect(),
                }),
                None => self.tree.diagnostics.push(Diagnostic::error(
                    node_span(attr.syntax()),
                    format!(
                        "the arguments of `#[{name}(..)]` must be literals, names or \
                         `name = literal` pairs, as in `#[{name}(\"text\", flag, limit = 3)]`"
                    ),
                )),
            }
        }
        out
    }

    fn lower_fields(
        &mut self,
        list: impl Iterator<Item = ast::Field>,
        reflect: bool,
    ) -> Vec<FieldDecl> {
        let mut out = Vec::new();
        for f in list {
            let attrs = self.meta_attrs(f.syntax(), reflect);
            if !cfg::enabled(f.syntax(), self.features) {
                continue;
            }
            let Some(name) = f.name() else { continue };
            let constraints = lower_schema_where(f.schema_where());
            out.push(FieldDecl {
                name: name.text(),
                ty: lower_type(f.ty()),
                is_pub: ast::is_pub(f.syntax()),
                span: node_span(name.syntax()),
                doc: ast::doc_comment(f.syntax()),
                deprecated: deprecated_attr(f.syntax()),
                read_only: has_meta_flag(&attrs, "read_only"),
                write_only: has_meta_flag(&attrs, "write_only"),
                flatten: has_meta_flag(&attrs, "flatten") || has_json_flag(&attrs, "flatten"),
                skip: has_meta_flag(&attrs, "skip") || has_json_flag(&attrs, "skip"),
                rename: meta_str_arg(&attrs, "rename").or_else(|| json_str_arg(&attrs, "rename")),
                alias: meta_str_arg(&attrs, "alias").or_else(|| json_str_arg(&attrs, "alias")),
                attrs,
                constraints,
            });
        }
        out
    }

    /// The fields of a tuple struct, named by their position.
    fn lower_tuple_fields(&mut self, list: &ast::TupleFieldList, reflect: bool) -> Vec<FieldDecl> {
        let mut out: Vec<FieldDecl> = Vec::new();
        for f in list.fields() {
            let attrs = self.meta_attrs(f.syntax(), reflect);
            if !cfg::enabled(f.syntax(), self.features) {
                continue;
            }
            let ty = f.ty();
            out.push(FieldDecl {
                name: out.len().to_string(),
                span: node_span(ty.as_ref().map_or(f.syntax(), |t| t.syntax())),
                ty: lower_type(ty),
                is_pub: ast::is_pub(f.syntax()),
                doc: ast::doc_comment(f.syntax()),
                deprecated: deprecated_attr(f.syntax()),
                read_only: has_meta_flag(&attrs, "read_only"),
                write_only: has_meta_flag(&attrs, "write_only"),
                flatten: false,
                skip: has_meta_flag(&attrs, "skip") || has_json_flag(&attrs, "skip"),
                rename: None,
                alias: None,
                attrs,
                constraints: Vec::new(),
            });
        }
        out
    }

    /// Report attributes that would otherwise be ignored: a misspelt `#[copy]` must not
    /// silently leave a type non-copy.
    fn check_attrs(&mut self, node: &SyntaxNode, allowed: &[&str]) {
        self.check_attrs_keeping(node, allowed, false);
    }

    /// `check_attrs`, where `keep_unknown` lets names the compiler does not know through:
    /// those of a `#[reflect]` type are data, which `type_meta_attrs` collects.
    fn check_attrs_keeping(&mut self, node: &SyntaxNode, allowed: &[&str], keep_unknown: bool) {
        for attr in ast::attrs(node) {
            let Some(name) = attr.name() else { continue };
            if name == "cfg" {
                if let Err(message) = cfg::parse(&attr, self.features) {
                    self.tree
                        .diagnostics
                        .push(Diagnostic::error(node_span(attr.syntax()), message));
                }
                continue;
            }
            if name == ALLOW {
                continue;
            }
            let message = match ATTRIBUTES.iter().find(|(known, _)| *known == name) {
                None if keep_unknown => continue,
                None if name == "derive" || name == "no_mangle" => {
                    self.tree.diagnostics.push(rust_attribute(&attr, &name));
                    continue;
                }
                None => format!("unknown attribute `{name}`"),
                Some(_) if allowed.contains(&name.as_str()) => continue,
                Some((_, place)) => format!("`#[{name}]` is only allowed on {place}"),
            };
            self.tree.diagnostics.push(Diagnostic::error(node_span(attr.syntax()), message));
        }
    }

    /// `#[optimize(speed)]`, `(size)` or `(none)`, reporting other arguments, and `#[inline]`
    /// beside `none`.
    fn optimize_attr(&mut self, node: &SyntaxNode, inline: Option<Inline>) -> Option<Optimize> {
        let attr = ast::attrs(node).find(|a| a.name().as_deref() == Some("optimize"))?;
        let optimize = match attr.args().as_deref() {
            Some([arg]) if arg.value.is_empty() && arg.key == "none" => Optimize::None,
            Some([arg]) if arg.value.is_empty() && arg.key == "speed" => Optimize::Speed,
            Some([arg]) if arg.value.is_empty() && arg.key == "size" => Optimize::Size,
            _ => {
                self.tree.diagnostics.push(Diagnostic::error(
                    node_span(attr.syntax()),
                    "`#[optimize]` takes `speed`, `size` or `none`",
                ));
                return None;
            }
        };
        if optimize == Optimize::None && inline == Some(Inline::Hint) {
            self.tree.diagnostics.push(Diagnostic::error(
                node_span(attr.syntax()),
                "a function with `#[optimize(none)]` is never inlined: leave out `#[inline]`",
            ));
        }
        Some(optimize)
    }

    /// `#[inline]` or `#[inline(never)]`, reporting other arguments.
    fn inline_attr(&mut self, node: &SyntaxNode) -> Option<Inline> {
        let attr = ast::attrs(node).find(|a| a.name().as_deref() == Some("inline"))?;
        match attr.args().as_deref() {
            Some([]) => Some(Inline::Hint),
            Some([arg]) if arg.key == "never" && arg.value.is_empty() => Some(Inline::Never),
            _ => {
                self.tree.diagnostics.push(Diagnostic::error(
                    node_span(attr.syntax()),
                    "`#[inline]` takes nothing, or `never`",
                ));
                None
            }
        }
    }

    /// `#[test]` and its arguments, reporting those it does not take.
    fn test_attr(&mut self, node: &SyntaxNode) -> Option<TestAttr> {
        let attr = ast::attrs(node).find(|a| a.name().as_deref() == Some("test"))?;
        let span = node_span(attr.syntax());
        let mut test = TestAttr::default();
        let expected = "`#[test]` takes `ignore`, `ignore = \"reason\"`, `panics = \"text of the message\"` \
                        and `allow_leaks = \"reason\"`";
        let Some(args) = attr.args() else {
            self.tree.diagnostics.push(Diagnostic::error(span, expected));
            return Some(test);
        };
        for arg in args {
            match arg.key.as_str() {
                "ignore" => test.ignore = Some(arg.value),
                "panics" if !arg.value.is_empty() => test.panics = Some(arg.value),
                "panics" => self.tree.diagnostics.push(Diagnostic::error(
                    span,
                    "`panics` needs text the panic message must contain, as in \
                     `#[test(panics = \"out of bounds\")]`",
                )),
                "allow_leaks" if !arg.value.is_empty() => test.allow_leaks = Some(arg.value),
                "allow_leaks" => self.tree.diagnostics.push(Diagnostic::error(
                    span,
                    "`allow_leaks` needs the reason the test may leak memory, as in \
                     `#[test(allow_leaks = \"the cache lives as long as the program\")]`",
                )),
                _ => self.tree.diagnostics.push(Diagnostic::error(span, expected)),
            }
        }
        Some(test)
    }

    fn push_fn(
        &mut self,
        f: &ast::Fn,
        parent_impl: Option<u32>,
        parent_trait: Option<u32>,
        extern_abi: Option<String>,
        link_lib: Option<String>,
    ) {
        let is_method = parent_impl.is_some() || parent_trait.is_some();
        let inherent = parent_impl.is_some_and(|i| self.tree.impls[i as usize].trait_ref.is_none());
        let allowed: &[&str] = match (&extern_abi, is_method) {
            (Some(_), _) => &["builtin", "deprecated", "link_name", "must_use"],
            (None, false) => &[
                "cold",
                "deprecated",
                "export",
                "frees_argument",
                "inline",
                "must_use",
                "optimize",
                "test",
                "track_caller",
            ],
            (None, true) if inherent => &[
                "cold",
                "deprecated",
                "empties_self",
                "inline",
                "must_use",
                "optimize",
                "points_into_self",
                "reserves_room",
                "track_caller",
            ],
            (None, true) => {
                &["cold", "deprecated", "inline", "must_use", "optimize", "points_into_self"]
            }
        };
        self.check_attrs(f.syntax(), allowed);
        if !cfg::enabled(f.syntax(), self.features) {
            return;
        }
        let Some(name) = f.name() else { return };
        let mut self_param = None;
        let mut params = Vec::new();
        let mut variadic = false;
        if let Some(list) = f.param_list() {
            if let Some(dots) = list.variadic() {
                variadic = true;
                let span = node_span(dots.syntax());
                let last = list
                    .syntax()
                    .children()
                    .filter(|c| c.kind() != ebe_syntax::SyntaxKind::ERROR)
                    .last();
                if extern_abi.is_none() {
                    self.tree.diagnostics.push(Diagnostic::error(
                        span,
                        "only a function of an `extern` block can take `...`",
                    ));
                } else if last.as_ref() != Some(dots.syntax()) {
                    self.tree.diagnostics.push(Diagnostic::error(span, "`...` must come last"));
                } else if list.params().next().is_none() {
                    self.tree.diagnostics.push(Diagnostic::error(
                        span,
                        "a C function that takes `...` names at least one parameter before it",
                    ));
                }
            }
            if let Some(sp) = list.self_param() {
                self_param = Some(match (sp.is_ref(), sp.is_mut()) {
                    (true, true) => SelfKind::RefMut,
                    (true, false) => SelfKind::Ref,
                    (false, _) => SelfKind::Value,
                });
                if !is_method {
                    self.tree.diagnostics.push(Diagnostic::error(
                        node_span(sp.syntax()),
                        "`self` parameter is only allowed in methods inside an `impl` block or a trait",
                    ));
                }
            }
            for p in list.params() {
                let Some(pname) = p.name() else { continue };
                params.push(ParamDecl {
                    name: pname.text(),
                    ty: lower_type(p.ty()),
                    mutable: p.is_mut(),
                    span: node_span(pname.syntax()),
                });
            }
        }
        let ret = match f.ret_type() {
            Some(t) => lower_type(Some(t)),
            None => TypeRef::Unit,
        };
        let test = if allowed.contains(&"test") { self.test_attr(f.syntax()) } else { None };
        let inline = if allowed.contains(&"inline") { self.inline_attr(f.syntax()) } else { None };
        let cold = allowed.contains(&"cold") && ast::has_attr(f.syntax(), "cold");
        let optimize = if allowed.contains(&"optimize") {
            self.optimize_attr(f.syntax(), inline)
        } else {
            None
        };
        self.tree.defs.push(Def {
            name: name.text(),
            is_pub: ast::is_pub(f.syntax()),
            kind: DefKind::Fn(FnDecl {
                self_param,
                params,
                ret,
                unchecked: f.is_unchecked(),
                is_const: f.is_const(),
                has_body: f.body().is_some(),
                extern_abi,
                link_lib,
                link_name: ast::attrs(f.syntax())
                    .find(|a| a.name().as_deref() == Some("link_name"))
                    .and_then(|a| a.first_string()),
                builtin: ast::attrs(f.syntax())
                    .find(|a| a.name().as_deref() == Some("builtin"))
                    .and_then(|a| a.first_string()),
                test,
                track_caller: allowed.contains(&"track_caller")
                    && ast::has_attr(f.syntax(), "track_caller"),
                points_into_self: allowed.contains(&"points_into_self")
                    && ast::has_attr(f.syntax(), "points_into_self"),
                memory: Memory::ALL
                    .iter()
                    .find(|(name, _)| allowed.contains(name) && ast::has_attr(f.syntax(), name))
                    .map(|&(_, memory)| memory),
                variadic,
                export: if allowed.contains(&"export") {
                    ast::attrs(f.syntax())
                        .find(|a| a.name().as_deref() == Some("export"))
                        .map(|a| a.first_string().unwrap_or_else(|| name.text()))
                } else {
                    None
                },
                must_use: must_use_attr(f.syntax()),
                inline,
                cold,
                optimize,
            }),
            generics: generics_of(f.generic_params()),
            bounds: bounds_of(f.generic_params(), f.where_clause()),
            parent_impl,
            parent_trait,
            name_span: node_span(name.syntax()),
            span: node_span(f.syntax()),
            doc: ast::doc_comment(f.syntax()),
            deprecated: deprecated_attr(f.syntax()),
        });
    }
}

/// One entry per `Def` that has an AST worth revisiting during checking.
pub enum DefAst {
    Fn(ast::Fn),
    Const(ast::Const),
    Static(ast::Static),
    Other,
}

/// Walks the file in exactly the order used by `lower`, pairing def indices with AST nodes.
pub fn def_asts(file: &ast::SourceFile, features: &Features) -> Vec<DefAst> {
    let cfg_enabled = |node: &SyntaxNode| cfg::enabled(node, features);
    let mut out = Vec::new();
    for item in file.items() {
        if !cfg_enabled(item.syntax()) {
            continue;
        }
        match item {
            ast::Item::Fn(f) => {
                if f.name().is_some() {
                    out.push(DefAst::Fn(f));
                }
            }
            ast::Item::Struct(s) => {
                if s.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::Enum(e) => {
                if e.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::Const(c) => {
                if c.name().is_some() {
                    out.push(DefAst::Const(c));
                }
            }
            ast::Item::Static(s) => {
                if s.name().is_some() {
                    out.push(DefAst::Static(s));
                }
            }
            ast::Item::Impl(i) => {
                // as `lower` orders them: the impl's constants, then its functions
                if i.trait_ref().is_some() || matches!(i.target(), Some(ast::Type::Path(_))) {
                    for c in i.consts() {
                        if c.name().is_some() && cfg_enabled(c.syntax()) {
                            out.push(DefAst::Const(c));
                        }
                    }
                }
                for f in i.fns() {
                    if f.name().is_some() && cfg_enabled(f.syntax()) {
                        out.push(DefAst::Fn(f));
                    }
                }
            }
            ast::Item::Trait(t) => {
                if t.name().is_none() {
                    continue;
                }
                out.push(DefAst::Other);
                for c in t.consts() {
                    if c.name().is_some() && cfg_enabled(c.syntax()) {
                        out.push(DefAst::Const(c));
                    }
                }
                for f in t.fns() {
                    if f.name().is_some() && cfg_enabled(f.syntax()) {
                        out.push(DefAst::Fn(f));
                    }
                }
            }
            ast::Item::ExternBlock(b) => {
                for f in b.fns() {
                    if f.name().is_some() && cfg_enabled(f.syntax()) {
                        out.push(DefAst::Fn(f));
                    }
                }
            }
            ast::Item::TypeAlias(a) => {
                if a.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::SchemaNewtype(s) => {
                if s.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::ApiDecl(a) => {
                if a.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::OpenApiImport(o) => {
                if o.name().is_some() {
                    out.push(DefAst::Other);
                }
            }
            ast::Item::Use(_) => {}
        }
    }
    out
}

/// The definitions of a file, with the features of its package turned on or off as the
/// build says.
pub fn lower(file: &ast::SourceFile, features: &Features) -> ItemTree {
    let mut cx = Ctx {
        tree: ItemTree {
            defs: Vec::new(),
            impls: Vec::new(),
            uses: Vec::new(),
            diagnostics: Vec::new(),
            keys: Vec::new(),
            unchecked: false,
        },
        features,
    };
    cx.tree.unchecked =
        ebe_syntax::contains_token(file.syntax(), ebe_syntax::SyntaxKind::UNCHECKED_KW);
    let cfg_enabled = |node: &SyntaxNode| cfg::enabled(node, features);
    for item in file.items() {
        if !cfg_enabled(item.syntax()) {
            // still say so when the attribute itself is malformed
            cx.check_attrs(
                item.syntax(),
                &[
                    "cold",
                    "copy",
                    "deprecated",
                    "inline",
                    "keep_order",
                    "link",
                    "link_name",
                    "must_use",
                    "optimize",
                    "reflect",
                    "test",
                    "thread_local",
                ],
            );
            continue;
        }
        match item {
            ast::Item::Fn(f) => cx.push_fn(&f, None, None, None, None),
            ast::Item::Struct(s) => {
                let is_schema = s.is_schema();
                let reflect = is_schema || ast::has_attr(s.syntax(), "reflect");
                cx.check_attrs_keeping(
                    s.syntax(),
                    &["copy", "deprecated", "keep_order", "must_use", "reflect", "simd"],
                    reflect,
                );
                let Some(name) = s.name() else { continue };
                let attrs = if reflect { cx.type_meta_attrs(s.syntax()) } else { Vec::new() };
                let tuple = s.tuple_fields();
                if is_schema && tuple.is_some() {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(name.syntax()),
                        "the fields of a `schema struct` have names",
                    ));
                }
                let fields = match &tuple {
                    Some(list) => cx.lower_tuple_fields(list, reflect),
                    None => cx.lower_fields(s.fields(), reflect),
                };
                if !is_schema {
                    for f in &fields {
                        if !f.constraints.is_empty() {
                            cx.tree.diagnostics.push(Diagnostic::error(
                                f.constraints[0].span,
                                "field `where { .. }` constraints require `schema struct`",
                            ));
                        }
                    }
                }
                let strict =
                    has_meta_flag(&attrs, "strict") || has_json_flag(&attrs, "deny_unknown_fields");
                let rename_all = meta_str_arg(&attrs, "rename_all")
                    .or_else(|| json_str_arg(&attrs, "rename_all"));
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(s.syntax()),
                    kind: DefKind::Struct(StructDecl {
                        fields,
                        tuple: tuple.is_some(),
                        copy: ast::has_attr(s.syntax(), "copy"),
                        reflect,
                        attrs,
                        simd: ast::has_attr(s.syntax(), "simd"),
                        keep_order: ast::has_attr(s.syntax(), "keep_order"),
                        must_use: must_use_attr(s.syntax()),
                        is_schema,
                        strict,
                        rename_all,
                    }),
                    generics: generics_of(s.generic_params()),
                    bounds: bounds_of(s.generic_params(), None),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(s.syntax()),
                    doc: ast::doc_comment(s.syntax()),
                    deprecated: deprecated_attr(s.syntax()),
                });
            }
            ast::Item::Enum(e) => {
                let is_schema = e.is_schema();
                let reflect = is_schema || ast::has_attr(e.syntax(), "reflect");
                cx.check_attrs_keeping(
                    e.syntax(),
                    &["copy", "deprecated", "must_use", "reflect"],
                    reflect,
                );
                let Some(name) = e.name() else { continue };
                let type_attrs = if reflect { cx.type_meta_attrs(e.syntax()) } else { Vec::new() };
                let tagging = match e.tag_clause().and_then(|c| c.kind()) {
                    Some(ast::TagClauseKind::Untagged) => SchemaTagging::Untagged,
                    Some(ast::TagClauseKind::Internal { tag }) => SchemaTagging::Internal { tag },
                    Some(ast::TagClauseKind::Adjacent { tag, content }) => {
                        SchemaTagging::Adjacent { tag, content }
                    }
                    None => SchemaTagging::External,
                };
                if !is_schema && !matches!(tagging, SchemaTagging::External) {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(name.syntax()),
                        "enum tagging clauses (`by`, `untagged`) require `schema enum`",
                    ));
                }
                let rename_all = meta_str_arg(&type_attrs, "rename_all")
                    .or_else(|| json_str_arg(&type_attrs, "rename_all"));
                let mut variants = Vec::new();
                for v in e.variants() {
                    let attrs = cx.meta_attrs(v.syntax(), reflect);
                    if !cfg_enabled(v.syntax()) {
                        continue;
                    }
                    let Some(vname) = v.name() else { continue };
                    let (kind, fields) = if let Some(tuple) = v.tuple_fields() {
                        let fields = tuple
                            .fields()
                            .filter_map(|f| Some((f.ty()?, f)))
                            .enumerate()
                            .map(|(i, (t, f))| FieldDecl {
                                name: i.to_string(),
                                span: node_span(t.syntax()),
                                ty: lower_type(Some(t)),
                                is_pub: true,
                                doc: ast::doc_comment(f.syntax()),
                                attrs: cx.meta_attrs(f.syntax(), reflect),
                                constraints: Vec::new(),
                                deprecated: None,
                                read_only: false,
                                write_only: false,
                                flatten: false,
                                skip: false,
                                rename: None,
                                alias: None,
                            })
                            .collect();
                        (VariantKind::Tuple, fields)
                    } else if let Some(rec) = v.record_fields() {
                        let mut fields = cx.lower_fields(rec.fields(), reflect);
                        fields.iter_mut().for_each(|f| f.is_pub = true);
                        (VariantKind::Record, fields)
                    } else {
                        (VariantKind::Unit, Vec::new())
                    };
                    let rename =
                        meta_str_arg(&attrs, "rename").or_else(|| json_str_arg(&attrs, "rename"));
                    variants.push(VariantDecl {
                        name: vname.text(),
                        kind,
                        fields,
                        discriminant: v.discriminant().map(|d| consteval::lower(Some(d))),
                        span: node_span(vname.syntax()),
                        doc: ast::doc_comment(v.syntax()),
                        deprecated: deprecated_attr(v.syntax()),
                        rename,
                        attrs,
                    });
                }
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(e.syntax()),
                    kind: DefKind::Enum(EnumDecl {
                        variants,
                        copy: ast::has_attr(e.syntax(), "copy"),
                        reflect,
                        attrs: type_attrs,
                        must_use: must_use_attr(e.syntax()),
                        is_schema,
                        tagging,
                        rename_all,
                    }),
                    generics: generics_of(e.generic_params()),
                    bounds: bounds_of(e.generic_params(), None),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(e.syntax()),
                    doc: ast::doc_comment(e.syntax()),
                    deprecated: deprecated_attr(e.syntax()),
                });
            }
            ast::Item::SchemaNewtype(s) => {
                cx.check_attrs_keeping(
                    s.syntax(),
                    &["copy", "deprecated", "must_use", "reflect"],
                    true,
                );
                let Some(name) = s.name() else { continue };
                let attrs = cx.type_meta_attrs(s.syntax());
                let constraints = lower_schema_where(s.schema_where());
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(s.syntax()),
                    kind: DefKind::SchemaNewtype(SchemaNewtypeDecl {
                        base: lower_type(s.ty()),
                        constraints,
                        copy: ast::has_attr(s.syntax(), "copy"),
                        attrs,
                        must_use: must_use_attr(s.syntax()),
                    }),
                    generics: generics_of(s.generic_params()),
                    bounds: bounds_of(s.generic_params(), None),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(s.syntax()),
                    doc: ast::doc_comment(s.syntax()),
                    deprecated: deprecated_attr(s.syntax()),
                });
            }
            ast::Item::ApiDecl(a) => {
                cx.check_attrs_keeping(a.syntax(), &["deprecated"], true);
                let Some(name) = a.name() else { continue };
                let attrs = cx.type_meta_attrs(a.syntax());
                let conforms_to = meta_str_arg(&attrs, "conforms_to").or_else(|| {
                    attrs
                        .iter()
                        .find(|at| at.name == "conforms_to")
                        .and_then(|at| at.args.first())
                        .map(|(k, v)| if v.is_empty() { k.clone() } else { v.clone() })
                });
                let info = a
                    .info()
                    .map(|inf| {
                        inf.fields()
                            .filter_map(|f| {
                                let fname = f.name()?;
                                let val = f.value().unwrap_or_default();
                                Some(ApiInfoFieldDecl {
                                    name: fname.text(),
                                    value: val,
                                    span: node_span(f.syntax()),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let securities = a
                    .securities()
                    .filter_map(|sec| {
                        let sname = sec.name()?;
                        let (kind, options) =
                            sec.spec().unwrap_or_else(|| (String::new(), Vec::new()));
                        Some(ApiSecurityDecl {
                            name: sname.text(),
                            kind,
                            options,
                            doc: ast::doc_comment(sec.syntax()),
                            span: node_span(sec.syntax()),
                        })
                    })
                    .collect();
                let routes = a
                    .routes()
                    .filter_map(|r| {
                        let (method, mrange) = r.method()?;
                        let (path, prange) = r.path()?;
                        let rname = r.name()?;
                        let rattrs = cx.meta_attrs(r.syntax(), true);
                        let mut auth = Vec::new();
                        for at in &rattrs {
                            if at.name == "auth" {
                                for (k, v) in &at.args {
                                    let s = if !v.is_empty() { v.clone() } else { k.clone() };
                                    if !s.is_empty() {
                                        auth.push(s);
                                    }
                                }
                            }
                        }
                        let params = r
                            .params()
                            .filter_map(|p| {
                                let kind = p.kind()?;
                                let pname = if kind == "body" && p.name().is_none() {
                                    "body".to_string()
                                } else {
                                    p.name()?.text()
                                };
                                Some(ApiParamDecl {
                                    kind,
                                    name: pname,
                                    wire_name: p.wire_name(),
                                    ty: lower_type(p.ty()),
                                    constraints: lower_schema_where(p.schema_where()),
                                    span: node_span(p.syntax()),
                                })
                            })
                            .collect();
                        let responses = r
                            .responses()
                            .filter_map(|resp| {
                                let (status, srange) = resp.status()?;
                                Some(ApiResponseDecl {
                                    status,
                                    status_span: span(srange),
                                    ty: lower_type(resp.ty()),
                                    span: node_span(resp.syntax()),
                                })
                            })
                            .collect();
                        Some(ApiRouteDecl {
                            method,
                            method_span: span(mrange),
                            path,
                            path_span: span(prange),
                            op_id: rname.text(),
                            op_span: node_span(rname.syntax()),
                            params,
                            responses,
                            auth,
                            doc: ast::doc_comment(r.syntax()),
                            deprecated: deprecated_attr(r.syntax()),
                            span: node_span(r.syntax()),
                        })
                    })
                    .collect();
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(a.syntax()),
                    kind: DefKind::Api(ApiDecl { info, securities, routes, conforms_to, attrs }),
                    generics: Vec::new(),
                    bounds: Vec::new(),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(a.syntax()),
                    doc: ast::doc_comment(a.syntax()),
                    deprecated: deprecated_attr(a.syntax()),
                });
            }
            ast::Item::OpenApiImport(o) => {
                cx.check_attrs(o.syntax(), &[]);
                let Some(name) = o.name() else { continue };
                let path = o.path().unwrap_or_default();
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(o.syntax()),
                    kind: DefKind::OpenApiImport(OpenApiImportDecl {
                        path,
                        span: node_span(o.syntax()),
                    }),
                    generics: Vec::new(),
                    bounds: Vec::new(),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(o.syntax()),
                    doc: ast::doc_comment(o.syntax()),
                    deprecated: None,
                });
            }
            ast::Item::Const(c) => {
                cx.check_attrs(c.syntax(), &["deprecated"]);
                let Some(name) = c.name() else { continue };
                let value = consteval::lower(c.value());
                if c.value().is_none() {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(name.syntax()),
                        "a constant must have a value",
                    ));
                }
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(c.syntax()),
                    kind: DefKind::Const(ConstDecl {
                        ty: lower_type(c.ty()),
                        value,
                        has_value: c.value().is_some(),
                    }),
                    generics: Vec::new(),
                    bounds: Vec::new(),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(c.syntax()),
                    doc: ast::doc_comment(c.syntax()),
                    deprecated: deprecated_attr(c.syntax()),
                });
            }
            ast::Item::TypeAlias(a) => {
                cx.check_attrs(a.syntax(), &["deprecated"]);
                let Some(name) = a.name() else { continue };
                let bounds = bounds_of(a.generic_params(), None);
                if !bounds.is_empty() {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(name.syntax()),
                        "a type alias cannot have bounds, since it is only another name for a type; \
                         put them on the functions and types that use it",
                    ));
                }
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(a.syntax()),
                    kind: DefKind::TypeAlias(lower_type(a.ty())),
                    generics: generics_of(a.generic_params()),
                    bounds: Vec::new(),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(a.syntax()),
                    doc: ast::doc_comment(a.syntax()),
                    deprecated: deprecated_attr(a.syntax()),
                });
            }
            ast::Item::Static(s) => {
                cx.check_attrs(s.syntax(), &["deprecated", "thread_local"]);
                let Some(name) = s.name() else { continue };
                if s.value().is_none() {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(name.syntax()),
                        format!(
                            "a static says what it starts as: `static {}: Type = value;`",
                            name.text()
                        ),
                    ));
                }
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(s.syntax()),
                    kind: DefKind::Static(StaticDecl {
                        ty: lower_type(s.ty()),
                        thread_local: ast::has_attr(s.syntax(), "thread_local"),
                        ty_span: s.ty().map_or(node_span(name.syntax()), |t| node_span(t.syntax())),
                        pure_const_init: consteval::lower(s.value())
                            .as_ref()
                            .is_some_and(is_pure_static_const),
                    }),
                    generics: Vec::new(),
                    bounds: Vec::new(),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(s.syntax()),
                    doc: ast::doc_comment(s.syntax()),
                    deprecated: deprecated_attr(s.syntax()),
                });
            }
            ast::Item::Impl(i) => {
                cx.check_attrs(i.syntax(), &[]);
                let idx = cx.tree.impls.len() as u32;
                let whole = node_span(i.syntax());
                let header_end = i.target().map_or(whole.0 + 4, |t| node_span(t.syntax()).1);
                let trait_ref = i.trait_ref().map(|tr| {
                    let span = node_span(tr.syntax());
                    let bound = tr.path().and_then(|path| lower_path_bound(&path, false, span));
                    // something other than a path before `for`: no trait is spelt that way
                    bound.unwrap_or(TraitBoundRef {
                        path: Vec::new(),
                        args: Vec::new(),
                        assoc: Vec::new(),
                        maybe: false,
                        span,
                    })
                });
                let is_trait_impl = trait_ref.is_some();
                let mut assoc_types = Vec::new();
                for t in i.assoc_types() {
                    let Some(name) = t.name() else { continue };
                    if !is_trait_impl {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            node_span(t.syntax()),
                            "an associated type belongs in the impl of a trait: `impl Trait for Type { .. }`",
                        ));
                    } else if t.ty().is_none() {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            node_span(t.syntax()),
                            format!("an impl says what the type is: `type {} = ..;`", name.text()),
                        ));
                    }
                    if let Some(bound) = t.bounds().next() {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            node_span(bound.syntax()),
                            "an impl says what the type is; what may be said of it is the trait's to say",
                        ));
                    }
                    assoc_types.push((name.text(), lower_type(t.ty()), node_span(name.syntax())));
                }
                if !is_trait_impl && (i.is_unchecked() || i.is_negative()) {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        (whole.0, header_end),
                        "`unchecked impl` and `impl !` are for the traits `Send`, `Sync` and `Plain`: \
                         `unchecked impl Send for Type {}`",
                    ));
                }
                cx.tree.impls.push(ImplBlock {
                    generics: generics_of(i.generic_params()),
                    bounds: bounds_of(i.generic_params(), i.where_clause()),
                    trait_ref,
                    target: lower_type(i.target()),
                    assoc_types,
                    unchecked: i.is_unchecked(),
                    negative: i.is_negative(),
                    header_span: (whole.0, header_end),
                    span: whole,
                });
                let mut const_names = Vec::new();
                for c in i.consts() {
                    if !cfg_enabled(c.syntax()) {
                        continue;
                    }
                    cx.check_attrs(c.syntax(), &["deprecated"]);
                    let Some(name) = c.name() else { continue };
                    let name_span = node_span(name.syntax());
                    if is_trait_impl {
                        if ast::is_pub(c.syntax()) {
                            cx.tree.diagnostics.push(Diagnostic::error(
                                name_span,
                                "a constant of a trait is as visible as the trait; remove `pub`",
                            ));
                        }
                        if const_names.contains(&name.text()) {
                            cx.tree.diagnostics.push(Diagnostic::error(
                                name_span,
                                format!("constant `{}` is defined more than once", name.text()),
                            ));
                        }
                        const_names.push(name.text());
                    }
                    let generics = generics_of(i.generic_params());
                    // `[i32]` and the like are types a trait can be implemented for, too
                    if !is_trait_impl && !matches!(i.target(), Some(ast::Type::Path(_))) {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            name_span,
                            "a constant is one value, so it belongs in an impl of one type, without \
                             type parameters",
                        ));
                        continue;
                    }
                    if c.value().is_none() {
                        cx.tree
                            .diagnostics
                            .push(Diagnostic::error(name_span, "a constant must have a value"));
                    }
                    let mut ty = lower_type(c.ty());
                    // the value of a constant of a generic impl is worked out from its body,
                    // for the type arguments of each use
                    let mut value =
                        if generics.is_empty() { consteval::lower(c.value()) } else { None };
                    // `Self` is the type the impl is for, spelt as the impl spells it
                    if generics.is_empty()
                        && let Some(self_path) = impl_const_self(&i)
                    {
                        if let Some(v) = value.as_mut() {
                            replace_self_in_const(v, &self_path);
                        }
                        replace_self_in_type(&mut ty, &self_path);
                    }
                    cx.tree.defs.push(Def {
                        name: name.text(),
                        is_pub: is_trait_impl || ast::is_pub(c.syntax()),
                        kind: DefKind::Const(ConstDecl {
                            ty,
                            value,
                            has_value: c.value().is_some(),
                        }),
                        generics,
                        bounds: bounds_of(i.generic_params(), i.where_clause()),
                        parent_impl: Some(idx),
                        parent_trait: None,
                        name_span,
                        span: node_span(c.syntax()),
                        doc: ast::doc_comment(c.syntax()),
                        deprecated: deprecated_attr(c.syntax()),
                    });
                }
                for f in i.fns() {
                    if is_trait_impl && ast::is_pub(f.syntax()) {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            f.name().map_or(node_span(f.syntax()), |n| node_span(n.syntax())),
                            "a method of a trait is as visible as the trait; remove `pub`",
                        ));
                    }
                    cx.push_fn(&f, Some(idx), None, None, None);
                }
            }
            ast::Item::Trait(t) => {
                cx.check_attrs(t.syntax(), &["deprecated"]);
                let Some(name) = t.name() else { continue };
                let idx = cx.tree.defs.len() as u32;
                let mut assoc_types = Vec::new();
                let mut assoc_unsized = Vec::new();
                for a in t.assoc_types() {
                    let Some(aname) = a.name() else { continue };
                    if a.ty().is_some() {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            node_span(a.syntax()),
                            format!(
                                "a trait only names its associated types: `type {};`; each impl \
                                 says what the type is",
                                aname.text()
                            ),
                        ));
                    }
                    for bound in a.bounds() {
                        match lower_bound(&bound) {
                            Some(b) if b.maybe && b.path == ["Sized"] => {
                                assoc_unsized.push(aname.text())
                            }
                            _ => cx.tree.diagnostics.push(Diagnostic::error(
                                node_span(bound.syntax()),
                                "the only thing a trait can say of an associated type is that it \
                                 may be a `dyn` type: `?Sized`",
                            )),
                        }
                    }
                    assoc_types.push((aname.text(), node_span(aname.syntax())));
                }
                cx.tree.defs.push(Def {
                    name: name.text(),
                    is_pub: ast::is_pub(t.syntax()),
                    kind: DefKind::Trait(TraitDecl {
                        supertraits: t.supertraits().filter_map(|b| lower_bound(&b)).collect(),
                        assoc_types,
                        assoc_unsized,
                    }),
                    generics: generics_of(t.generic_params()),
                    bounds: bounds_of(t.generic_params(), t.where_clause()),
                    parent_impl: None,
                    parent_trait: None,
                    name_span: node_span(name.syntax()),
                    span: node_span(t.syntax()),
                    doc: ast::doc_comment(t.syntax()),
                    deprecated: deprecated_attr(t.syntax()),
                });
                let is_pub = ast::is_pub(t.syntax());
                let mut names: Vec<String> = Vec::new();
                for c in t.consts() {
                    if !cfg_enabled(c.syntax()) {
                        continue;
                    }
                    cx.check_attrs(c.syntax(), &["deprecated"]);
                    let Some(cname) = c.name() else { continue };
                    let name_span = node_span(cname.syntax());
                    if ast::is_pub(c.syntax()) {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            name_span,
                            "a constant of a trait is as visible as the trait; remove `pub`",
                        ));
                    }
                    if names.contains(&cname.text())
                        || t.fns().any(|f| f.name().is_some_and(|n| n.text() == cname.text()))
                    {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            name_span,
                            format!("`{}` is declared more than once", cname.text()),
                        ));
                    }
                    names.push(cname.text());
                    let has_value = c.value().is_some();
                    cx.tree.defs.push(Def {
                        name: cname.text(),
                        is_pub,
                        kind: DefKind::Const(ConstDecl {
                            ty: lower_type(c.ty()),
                            value: consteval::lower(c.value()),
                            has_value,
                        }),
                        generics: Vec::new(),
                        bounds: Vec::new(),
                        parent_impl: None,
                        parent_trait: Some(idx),
                        name_span,
                        span: node_span(c.syntax()),
                        doc: ast::doc_comment(c.syntax()),
                        deprecated: deprecated_attr(c.syntax()),
                    });
                }
                for f in t.fns() {
                    if ast::is_pub(f.syntax()) {
                        cx.tree.diagnostics.push(Diagnostic::error(
                            f.name().map_or(node_span(f.syntax()), |n| node_span(n.syntax())),
                            "a method of a trait is as visible as the trait; remove `pub`",
                        ));
                    }
                    cx.push_fn(&f, None, Some(idx), None, None);
                }
            }
            ast::Item::ExternBlock(b) => {
                cx.check_attrs(b.syntax(), &["link"]);
                let abi = b.abi().unwrap_or_else(|| "C".to_string());
                if abi != "C" {
                    cx.tree.diagnostics.push(Diagnostic::error(
                        node_span(b.syntax()),
                        format!("unsupported ABI \"{abi}\"; only \"C\" is supported"),
                    ));
                }
                let link_lib = ast::attrs(b.syntax())
                    .find(|a| a.name().as_deref() == Some("link"))
                    .and_then(|a| a.value_of("name"));
                for f in b.fns() {
                    cx.push_fn(&f, None, None, Some(abi.clone()), link_lib.clone());
                }
            }
            ast::Item::Use(u) => {
                cx.check_attrs(u.syntax(), &[]);
                if let Some(tree) = u.tree() {
                    lower_use_tree(&tree, &[], node_span(u.syntax()), &mut cx.tree.uses);
                }
            }
        }
    }
    // An import is used when its name appears anywhere outside the `use` items. Walk the
    // lossless `GreenNode` directly (skipping `USE` subtrees) with early exit once every
    // imported name has been seen, avoiding red-tree allocation and `String` cloning for
    // every identifier in function bodies.
    if !cx.tree.uses.is_empty() {
        let mut missing: std::collections::HashSet<&str> = cx
            .tree
            .uses
            .iter()
            .filter_map(|import| {
                import.alias.as_deref().or_else(|| import.path.last().map(String::as_str))
            })
            .collect();
        if !missing.is_empty() {
            fn scan_green(
                node: &ebe_syntax::GreenNodeData,
                missing: &mut std::collections::HashSet<&str>,
            ) {
                use ebe_syntax::{NodeOrToken, SyntaxKind};
                for child in node.children() {
                    if missing.is_empty() {
                        return;
                    }
                    match child {
                        NodeOrToken::Node(sub) => {
                            if sub.kind() != SyntaxKind::USE.into() {
                                scan_green(sub, missing);
                            }
                        }
                        NodeOrToken::Token(tok) => {
                            if tok.kind() == SyntaxKind::IDENT.into() {
                                missing.remove(tok.text());
                            }
                        }
                    }
                }
            }
            scan_green(file.syntax().green(), &mut missing);
        }
        if !missing.is_empty() {
            for import in &cx.tree.uses {
                let name = import.alias.as_ref().or(import.path.last());
                if let Some(name) = name
                    && missing.contains(name.as_str())
                {
                    let data = crate::ty::DiagData {
                        name: Some(name.clone()),
                        span: Some(import.span),
                        ..Default::default()
                    };
                    cx.tree.diagnostics.push(
                        Diagnostic::warning(
                            crate::ty::Code::UnusedImport,
                            import.span,
                            format!("unused import `{name}`"),
                        )
                        .with_data(data),
                    );
                }
            }
        }
    }
    assign_keys(&mut cx.tree);
    cx.tree
}

fn lower_use_tree(tree: &ast::UseTree, prefix: &[String], item: Span, out: &mut Vec<UseDecl>) {
    let mut path = prefix.to_vec();
    if let Some(p) = tree.path() {
        for seg in p.segments() {
            if let Some(t) = seg.text() {
                path.push(t);
            }
        }
    }
    if let Some(list) = tree.list() {
        for sub in list.trees() {
            lower_use_tree(&sub, &path, item, out);
        }
    } else if !path.is_empty() {
        out.push(UseDecl {
            path,
            alias: tree.alias().map(|n| n.text()),
            span: node_span(tree.syntax()),
            item,
        });
    }
}

/// Convert a parsed literal into a value. Integer literals keep their magnitude.
pub fn lit_value(kind: ast::LiteralKind) -> Lit {
    match kind {
        ast::LiteralKind::Int { value, .. } => Lit::Int(value as i128),
        ast::LiteralKind::Float { value, .. } => Lit::Float(value.to_bits()),
        ast::LiteralKind::String(s) => Lit::Str(s),
        ast::LiteralKind::CString(s) => Lit::CStr(s),
        ast::LiteralKind::Char(c) => Lit::Char(c),
        ast::LiteralKind::Byte(b) => Lit::Int(b as i128),
        ast::LiteralKind::Bool(b) => Lit::Bool(b),
    }
}

fn lower_schema_where(w: Option<ast::SchemaWhere>) -> Vec<SchemaConstraintRef> {
    let Some(w) = w else { return Vec::new() };
    w.constraints()
        .filter_map(|c| {
            let name = c.name()?;
            let val_expr = c.value();
            let raw_text = val_expr
                .as_ref()
                .map(|e| e.syntax().text().to_string().trim().to_string())
                .unwrap_or_default();
            Some(SchemaConstraintRef {
                name: name.text(),
                value: consteval::lower(val_expr),
                raw_text,
                span: node_span(c.syntax()),
            })
        })
        .collect()
}

fn has_meta_flag(attrs: &[MetaAttr], name: &str) -> bool {
    attrs.iter().any(|a| a.name == name)
}

fn has_json_flag(attrs: &[MetaAttr], key: &str) -> bool {
    attrs.iter().any(|a| a.name == "json" && a.args.iter().any(|(k, _)| k == key))
}

fn meta_str_arg(attrs: &[MetaAttr], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .and_then(|a| a.args.first())
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

fn json_str_arg(attrs: &[MetaAttr], key: &str) -> Option<String> {
    attrs
        .iter()
        .find(|a| a.name == "json")
        .and_then(|a| a.args.iter().find(|(k, _)| k == key))
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}
