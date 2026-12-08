//! Editor queries: hover, go-to-definition, semantic tokens, symbols, references, rename,
//! completion and signature help.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ebe_engine::{Session, Severity, Span};
use ebe_sema::item_tree::{DefKind, VariantKind};
use ebe_sema::scope::{AdtKind, Env, PackageScope};
use ebe_sema::ty::{DefId, FileId, Ty};
use ebe_sema::{IdeRef, Symbol};
use ebe_syntax::{AstNode, SyntaxKind, SyntaxNode, WalkEvent, ast};

pub(crate) struct Ide<'a, 'e>(pub &'a mut Session<'e>);

impl<'e> Deref for Ide<'_, 'e> {
    type Target = Session<'e>;
    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl DerefMut for Ide<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    pub span: Span,
    /// Markdown.
    pub contents: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Keyword,
    Comment,
    String,
    Number,
    Function,
    Method,
    Struct,
    Enum,
    EnumMember,
    Property,
    Variable,
    Parameter,
    Namespace,
    TypeParameter,
    Type,
    Operator,
    Interface,
}

impl TokenKind {
    /// Order must match the legend the LSP server advertises.
    pub const LEGEND: &'static [(TokenKind, &'static str)] = &[
        (TokenKind::Keyword, "keyword"),
        (TokenKind::Comment, "comment"),
        (TokenKind::String, "string"),
        (TokenKind::Number, "number"),
        (TokenKind::Function, "function"),
        (TokenKind::Method, "method"),
        (TokenKind::Struct, "struct"),
        (TokenKind::Enum, "enum"),
        (TokenKind::EnumMember, "enumMember"),
        (TokenKind::Property, "property"),
        (TokenKind::Variable, "variable"),
        (TokenKind::Parameter, "parameter"),
        (TokenKind::Namespace, "namespace"),
        (TokenKind::TypeParameter, "typeParameter"),
        (TokenKind::Type, "type"),
        (TokenKind::Operator, "operator"),
        (TokenKind::Interface, "interface"),
    ];

    pub fn index(self) -> u32 {
        Self::LEGEND.iter().position(|(k, _)| *k == self).unwrap_or(0) as u32
    }
}

/// Modifier bit positions; must match `MODIFIERS`.
pub const MOD_DECLARATION: u32 = 1 << 0;
pub const MOD_MUTABLE: u32 = 1 << 1;
pub const MOD_DEFAULT_LIBRARY: u32 = 1 << 2;
pub const MODIFIERS: &[&str] = &["declaration", "mutable", "defaultLibrary"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticToken {
    pub span: Span,
    pub kind: TokenKind,
    pub modifiers: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Method,
    Struct,
    Enum,
    EnumMember,
    Field,
    Constant,
    Trait,
    TypeAlias,
}

/// An item of a file, for an editor's outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The whole item.
    pub span: Span,
    pub name_span: Span,
    pub children: Vec<DocumentSymbol>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Variable,
    Function,
    Method,
    Field,
    Struct,
    Enum,
    EnumMember,
    Constant,
    Package,
    Keyword,
    Trait,
}

/// Something that can be written at the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// A signature or type to show next to the label.
    pub detail: Option<String>,
}

/// Changes to make to files: for each file, the spans to replace and the text to put there.
pub type FileEdits = Vec<(PathBuf, Vec<(Span, String)>)>;

/// The function being called at the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelp {
    pub label: String,
    /// The parameters as they appear in `label`.
    pub params: Vec<String>,
    /// Which parameter the cursor is at.
    pub active: usize,
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "struct", "enum", "impl", "const", "use", "pub", "extern", "unchecked",
    "if", "else", "match", "while", "loop", "for", "in", "return", "break", "continue", "defer",
    "as", "true", "false", "trait", "dyn", "where", "static", "self", "Self",
];

const PRELUDE: &[(&str, CompletionKind)] = &[
    ("Some", CompletionKind::EnumMember),
    ("None", CompletionKind::EnumMember),
    ("Ok", CompletionKind::EnumMember),
    ("Err", CompletionKind::EnumMember),
    ("Option", CompletionKind::Enum),
    ("Result", CompletionKind::Enum),
    ("Vec", CompletionKind::Struct),
    ("String", CompletionKind::Struct),
    ("Map", CompletionKind::Struct),
];

const PRIMITIVES: &[&str] = &[
    "i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize", "f32", "f64", "bool",
    "char", "str",
];

pub(crate) fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A name the language accepts for a variable, function, type or field.
fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(is_ident_byte)
        && name != "_"
        && SyntaxKind::from_keyword(name).is_none()
}

fn ref_at(refs: &[IdeRef], offset: u32) -> Option<&IdeRef> {
    refs.iter().filter(|r| r.span.0 <= offset && offset <= r.span.1).min_by_key(|r| r.span.1 - r.span.0)
}

fn def_location(session: &Session<'_>, env: &Env, id: DefId) -> Option<Location> {
    let span = env.scope_of(id.file)?.def_info.get(&id)?.name_span;
    let target = session.logical_of(id.file)?;
    Some(Location { path: session.absolute(&target), span })
}

fn lexical_scope(root: &SyntaxNode, decl: Span) -> Option<Span> {
    let node = root.token_at_offset(decl.0.into()).right_biased()?.parent()?;
    let owner = node.ancestors().find(|node| matches!(node.kind(),
        SyntaxKind::LET_STMT | SyntaxKind::LET_COND | SyntaxKind::MATCH_ARM | SyntaxKind::FOR_EXPR
        | SyntaxKind::PARAM_LIST | SyntaxKind::CLOSURE_PARAM
    ))?;
    let span = |node: &SyntaxNode| (node.text_range().start().into(), node.text_range().end().into());
    let body = match owner.kind() {
        SyntaxKind::LET_STMT => return Some((span(&owner).1, span(&owner.parent()?).1)),
        SyntaxKind::LET_COND => {
            let parent = owner.parent()?;
            if let Some(expr) = ast::IfExpr::cast(parent.clone()) { expr.then_branch()? }
            else { ast::WhileExpr::cast(parent)?.body()? }.syntax().clone()
        }
        SyntaxKind::MATCH_ARM => return Some((decl.1, span(&owner).1)),
        SyntaxKind::FOR_EXPR => ast::ForExpr::cast(owner)?.body()?.syntax().clone(),
        SyntaxKind::PARAM_LIST => ast::Fn::cast(owner.parent()?)?.body()?.syntax().clone(),
        SyntaxKind::CLOSURE_PARAM => ast::ClosureExpr::cast(owner.parent()?)?.body()?.syntax().clone(),
        _ => return None,
    };
    Some(span(&body))
}

fn fence(code: &str) -> String {
    format!("```ebe\n{code}\n```")
}

/// A doc comment as a hover shows it: its examples as Ebe, without their hidden lines, as on
/// the documentation's pages.
fn shown_doc(doc: &str) -> String {
    ebe_doc_model::examples::for_display(doc)
}

fn describe_def(env: &Env, id: DefId) -> Option<String> {
    let scope = env.scope_of(id.file)?;
    let doc = scope.def_info.get(&id).and_then(|d| d.doc.clone());
    let code = if let Some(sig) = scope.fns.get(&id) {
        env.display_sig(sig)
    } else if let Some(adt) = scope.adts.get(&id) {
        let generics = if adt.generics.is_empty() {
            String::new()
        } else {
            format!("<{}>", adt.generics.join(", "))
        };
        match &adt.kind {
            AdtKind::Struct(fields) => {
                let body: Vec<String> = fields
                    .iter()
                    .map(|f| format!("    {}: {},", f.name, env.display(&f.ty, &adt.generics)))
                    .collect();
                if body.is_empty() {
                    format!("struct {}{generics} {{}}", adt.name)
                } else {
                    format!("struct {}{generics} {{\n{}\n}}", adt.name, body.join("\n"))
                }
            }
            AdtKind::Enum(variants) => {
                let body: Vec<String> = variants
                    .iter()
                    .map(|v| {
                        let tys: Vec<String> =
                            v.fields.iter().map(|f| env.display(&f.ty, &adt.generics)).collect();
                        if tys.is_empty() {
                            format!("    {},", v.name)
                        } else {
                            format!("    {}({}),", v.name, tys.join(", "))
                        }
                    })
                    .collect();
                format!("enum {}{generics} {{\n{}\n}}", adt.name, body.join("\n"))
            }
        }
    } else if let Some(alias) = scope.aliases.get(&id) {
        let generics = if alias.generics.is_empty() {
            String::new()
        } else {
            format!("<{}>", alias.generics.join(", "))
        };
        format!("type {}{generics} = {}", alias.name, env.display(&alias.ty, &alias.generics))
    } else if let Some(tr) = scope.traits.get(&id) {
        let generics = if tr.generics.len() > 1 {
            format!("<{}>", tr.generics[1..].join(", "))
        } else {
            String::new()
        };
        let body: Vec<String> = tr
            .method_order
            .iter()
            .filter_map(|m| env.fn_sig(*m))
            .map(|sig| format!("    {};", env.display_sig(sig)))
            .collect();
        if body.is_empty() {
            format!("trait {}{generics} {{}}", tr.name)
        } else {
            format!("trait {}{generics} {{\n{}\n}}", tr.name, body.join("\n"))
        }
    } else if let Some(s) = scope.statics.get(&id) {
        let attr = if s.thread_local { "#[thread_local]\n" } else { "" };
        format!("{attr}static {}: {}", s.name, env.display(&s.ty, &[]))
    } else {
        let c = scope.consts.get(&id)?;
        format!("const {}: {} = {}", c.name, env.display(&c.ty, &[]), c.value.display_text())
    };
    let pkg = if scope.path.is_empty() { String::new() } else { format!("{}\n\n", scope.path.replace('/', "::")) };
    Some(match doc {
        Some(doc) => format!("{pkg}{}\n\n{}", fence(&code), shown_doc(&doc)),
        None => format!("{pkg}{}", fence(&code)),
    })
}

fn builtin_doc(name: &str) -> &'static str {
    match name {
        "println" | "print" | "eprintln" | "eprint" => "Print formatted text. `{}` placeholders are checked at compile time.",
        "format" => "Build a `String` from a format string.",
        "format_into" => "`format_into(out: &mut String, \"..\", args)`: append formatted text to a string.",
        "panic" => "Print a message to stderr and abort the program.",
        "assert" => "Panic when the condition is false.",
        "assert_eq" => "`assert_eq(left, right)` or `assert_eq(left, right, \"..\", args)`: panic, showing both values as `{:?}` does and the message, unless they are equal.",
        "assert_ne" => "`assert_ne(left, right)` or `assert_ne(left, right, \"..\", args)`: panic, showing both values and the message, if they are equal.",
        "debug_into" => "`debug_into(value: &T, out: &mut String)`: append the value as `{:?}` shows it.",
        "unreachable" => "`unreachable()` or `unreachable(\"..\", args)`: panic with \"entered unreachable code\", for a place the program cannot reach.",
        "todo" => "`todo()` or `todo(\"..\", args)`: panic with \"not yet implemented\", for code still to be written.",
        "caller_location" => "`caller_location() -> str`: `file:line` of the call of the `#[track_caller]` function it is written in; elsewhere, of itself.",
        "include_str" => "`include_str(\"path\") -> str`: the contents of a UTF-8 file, put in the program when it is built. The path is relative to the file the call is in.",
        "include_bytes" => "`include_bytes(\"path\") -> [u8]`: the contents of a file, put in the program when it is built. The path is relative to the file the call is in.",
        "size_of" => "`size_of::<T>() -> usize`: size of `T` in bytes.",
        "align_of" => "`align_of::<T>() -> usize`: alignment of `T` in bytes.",
        "needs_drop" => "`needs_drop::<T>() -> bool`: whether dropping a `T` does anything; false for numbers and plain structs, so a container can skip dropping them one by one.",
        "is_copy" => "`is_copy::<T>() -> bool`: whether a `T` is copied rather than moved, so that copying its bytes clones it.",
        "type_id" => "`type_id::<T>() -> u64`: a number naming the type, the same in every build (the hash of its full path, equal to `TypeInfo.id` for a `#[reflect]` type). For tables keyed by type.",
        "type_name" => "`type_name::<T>() -> str`: the type's full path, as `core::string::String`.",
        "type_info" => "`type_info::<T>() -> &reflect::TypeInfo`: the description of a `#[reflect]` type: its name, size, fields and variants. See `core::reflect`.",
        "null" => "`null::<T>() -> *T`: the null pointer.",
        "slice_from_raw" => "`slice_from_raw(ptr: *T, len: usize) -> [T]` (unchecked).",
        "slice_from_raw_mut" => "`slice_from_raw_mut(ptr: *T, len: usize) -> [mut T]` (unchecked).",
        "str_from_raw" => "`str_from_raw(ptr: *u8, len: usize) -> str` (unchecked).",
        "hash_of" => "`hash_of(value: &T, state: u64) -> u64`: compiler-derived structural hash.",
        "fmt_into" => "`fmt_into(value: &T, out: &mut String)`: append the formatted value.",
        "forget" => "`forget(value)`: consume a value without running its destructor.",
        "drop_in_place" => "`drop_in_place(p: *T)`: drop the value `p` points at, where it is (unchecked).",
        "atomic_load" => "`atomic_load(p: *T) -> T`: read a value other threads may be changing (unchecked). `T` is an integer, a `bool` or a raw pointer. See `core::sync::Atomic`.",
        "atomic_store" => "`atomic_store(p: *T, value: T)`: write a value other threads may be reading (unchecked).",
        "atomic_swap" => "`atomic_swap(p: *T, value: T) -> T`: write a value and get the one that was there, as one step (unchecked).",
        "atomic_cas" => "`atomic_cas(p: *T, expected: T, new: T) -> T`: write `new` if the memory holds `expected`, as one step; the result is what was there, so the write happened when it equals `expected` (unchecked).",
        "atomic_add" => "`atomic_add(p: *T, value: T) -> T`: add to an integer as one step and get the value from before; wraps on overflow (unchecked).",
        "atomic_sub" => "`atomic_sub(p: *T, value: T) -> T`: subtract from an integer as one step and get the value from before; wraps on overflow (unchecked).",
        "atomic_and" => "`atomic_and(p: *T, value: T) -> T`: bitwise and as one step, giving the value from before (unchecked).",
        "atomic_or" => "`atomic_or(p: *T, value: T) -> T`: bitwise or as one step, giving the value from before (unchecked).",
        "atomic_xor" => "`atomic_xor(p: *T, value: T) -> T`: bitwise exclusive or as one step, giving the value from before (unchecked).",
        "int_add_overflows" => "`int_add_overflows(a: T, b: T) -> bool`: whether `a + b` wraps, for an integer type `T`. The integer methods `checked_add`, `overflowing_add` and `saturating_add` are built on it.",
        "int_sub_overflows" => "`int_sub_overflows(a: T, b: T) -> bool`: whether `a - b` wraps, for an integer type `T`.",
        "int_mul_overflows" => "`int_mul_overflows(a: T, b: T) -> bool`: whether `a * b` wraps, for an integer type `T`.",
        "int_mul_high" => "`int_mul_high(a: T, b: T) -> T`: the upper half of the product of two integers at twice their width; see `widening_mul`.",
        "int_leading_zeros" => "`int_leading_zeros(x: T) -> u32`: how many zero bits come before the first one; see `leading_zeros`.",
        "int_trailing_zeros" => "`int_trailing_zeros(x: T) -> u32`: how many zero bits come after the last one; see `trailing_zeros`.",
        "int_count_ones" => "`int_count_ones(x: T) -> u32`: how many bits are one; see `count_ones`.",
        "int_rotate_left" => "`int_rotate_left(x: T, n: u32) -> T`: the bits moved up `n` places, round to the bottom; see `rotate_left`.",
        "int_rotate_right" => "`int_rotate_right(x: T, n: u32) -> T`: the bits moved down `n` places, round to the top; see `rotate_right`.",
        "int_swap_bytes" => "`int_swap_bytes(x: T) -> T`: the bytes of an integer in the other order; see `swap_bytes`.",
        "clone" => "Compiler-derived deep copy of the value.",
        _ => "Built-in operation.",
    }
}

impl Ide<'_, '_> {
    fn refs(&mut self, logical: &str) -> Vec<IdeRef> {
        self.ide_info(logical).map(|i| i.refs.clone()).unwrap_or_default()
    }
}

/// A symbol of the project, for an editor's search across files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub location: Location,
    /// The package it is in: `geo::shapes`, or empty for the project's root package.
    pub container: String,
}

/// What a folding range folds away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FoldKind {
    /// A block, a list of fields, of variants or of arms.
    Region,
    /// The `use` lines at the top of a file.
    Imports,
    /// Comment lines one after another.
    Comment,
}

/// Whether the characters of `query` come in `name` in the same order, ignoring case.
fn matches_query(query: &str, name: &str) -> bool {
    let mut chars = name.chars().flat_map(char::to_lowercase);
    query.chars().flat_map(char::to_lowercase).all(|q| chars.any(|c| c == q))
}

impl Ide<'_, '_> {
    /// The functions, types, traits, constants, fields and variants of the project whose
    /// names match `query`, at most 256.
    pub fn workspace_symbols(&mut self, query: &str) -> Vec<WorkspaceSymbol> {
        let mut out = Vec::new();
        for logical in self.paths().into_iter().filter(|p| p.starts_with("src/")) {
            let abs = self.absolute(&logical);
            let container = logical
                .rsplit_once('/')
                .map(|(dir, _)| dir.strip_prefix("src").unwrap_or(dir).trim_start_matches('/').replace('/', "::"))
                .unwrap_or_default();
            let mut stack = self.document_symbols(&abs);
            while let Some(symbol) = stack.pop() {
                if matches_query(query, &symbol.name) {
                    out.push(WorkspaceSymbol {
                        name: symbol.name.clone(),
                        kind: symbol.kind,
                        location: Location { path: abs.clone(), span: symbol.name_span },
                        container: container.clone(),
                    });
                }
                stack.extend(symbol.children);
            }
        }
        out.sort_by(|a, b| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
        out.truncate(256);
        out
    }

    /// Where the impl `imp` is written: its header.
    fn impl_location(&mut self, imp: &ebe_sema::scope::ImplDef) -> Option<Location> {
        let logical = self.logical_of(imp.id.file)?;
        let items = self.items(&logical)?;
        let block = items.tree.impls.get(imp.id.index as usize)?;
        Some(Location { path: self.absolute(&logical), span: block.header_span })
    }

    /// For a trait, its impls; for a method a trait declares, the methods of its impls; for
    /// a type, the impls of traits for it.
    pub fn implementations(&mut self, path: &Path, offset: u32) -> Vec<Location> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let refs = self.refs(&logical);
        let Some(Symbol::Def(id)) = ref_at(&refs, offset).map(|r| r.symbol.clone()) else { return Vec::new() };
        let env = self.packages().env.clone();
        let impls: Vec<ebe_sema::scope::ImplDef> = env.impl_groups().flatten().filter(|i| !i.negative).cloned().collect();
        let mut out = Vec::new();
        if env.trait_def(id).is_some() {
            for imp in impls.iter().filter(|i| i.trait_ref.trait_id == id) {
                out.extend(self.impl_location(imp));
            }
        } else if let Some(sig) = env.fn_sig(id)
            && let Some(trait_id) = sig.trait_decl
            && env.trait_def(trait_id).is_some_and(|t| t.methods.get(&sig.name) == Some(&id))
        {
            let name = sig.name.clone();
            for imp in impls.iter().filter(|i| i.trait_ref.trait_id == trait_id) {
                if let Some(method) = imp.methods.get(&name)
                    && let Some(info) = env.scope_of(method.file).and_then(|s| s.def_info.get(method))
                    && let Some(file) = self.logical_of(method.file)
                {
                    out.push(Location { path: self.absolute(&file), span: info.name_span });
                }
            }
        } else if env.adt(id).is_some() {
            for imp in impls.iter().filter(|i| matches!(&i.self_ty, Ty::Adt(adt, _) if *adt == id)) {
                out.extend(self.impl_location(imp));
            }
        }
        out
    }

    /// Where the symbol at `offset` is written in this file, each with whether it is its
    /// declaration.
    pub fn highlights(&mut self, path: &Path, offset: u32) -> Vec<(Span, bool)> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let refs = self.refs(&logical);
        let Some(symbol) = ref_at(&refs, offset).map(|r| r.symbol.clone()) else { return Vec::new() };
        if !matches!(symbol, Symbol::Def(_) | Symbol::Variant(..) | Symbol::Field(..) | Symbol::Local { .. }) {
            return Vec::new();
        }
        let mut out: Vec<(Span, bool)> = refs.iter().filter(|r| r.symbol == symbol).map(|r| (r.span, r.decl)).collect();
        out.sort();
        out.dedup_by_key(|(span, _)| *span);
        out
    }

    /// The parts of a file an editor can fold: blocks and lists in braces over several lines,
    /// the `use` lines at the top, and runs of comment lines.
    pub fn folding_ranges(&mut self, path: &Path) -> Vec<(Span, FoldKind)> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some((text, _)) = self.text(&logical) else { return Vec::new() };
        let Some(parsed) = self.parse(&logical) else { return Vec::new() };
        let root = parsed.parse.syntax();
        let lines = |a: u32, b: u32| text[a as usize..b as usize].contains('\n');
        let mut out = Vec::new();
        for node in root.descendants() {
            let tokens: Vec<_> = node.children_with_tokens().filter_map(|e| e.into_token()).collect();
            let (Some(open), Some(close)) = (
                tokens.iter().find(|t| t.kind() == SyntaxKind::L_BRACE),
                tokens.iter().rev().find(|t| t.kind() == SyntaxKind::R_BRACE),
            ) else {
                continue;
            };
            let (a, b): (u32, u32) = (open.text_range().start().into(), close.text_range().end().into());
            if lines(a, b) {
                out.push(((a, b), FoldKind::Region));
            }
        }
        let uses: Vec<_> = root.children().filter(|n| n.kind() == SyntaxKind::USE).collect();
        if let (Some(first), Some(last)) = (uses.first(), uses.last()) {
            let (a, b): (u32, u32) = (first.text_range().start().into(), last.text_range().end().into());
            if lines(a, b) {
                out.push(((a, b), FoldKind::Imports));
            }
        }
        // comments on lines of their own, one after another
        let mut run: Option<(u32, u32, usize)> = None;
        for token in root.descendants_with_tokens().filter_map(|e| e.into_token()) {
            match token.kind() {
                SyntaxKind::COMMENT => {
                    let (a, b): (u32, u32) = (token.text_range().start().into(), token.text_range().end().into());
                    run = Some(match run {
                        Some((start, _, n)) => (start, b, n + 1),
                        None => (a, b, 1),
                    });
                }
                SyntaxKind::WHITESPACE if token.text().matches('\n').count() <= 1 => {}
                _ => {
                    if let Some((a, b, n)) = run.take()
                        && n > 1
                    {
                        out.push(((a, b), FoldKind::Comment));
                    }
                }
            }
        }
        if let Some((a, b, n)) = run
            && n > 1
        {
            out.push(((a, b), FoldKind::Comment));
        }
        out.sort();
        out
    }

    /// For each offset, the ranges of the syntax around it, from the innermost out: what an
    /// editor's "expand selection" steps through.
    pub fn selection_ranges(&mut self, path: &Path, offsets: &[u32]) -> Vec<Vec<Span>> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some((text, _)) = self.text(&logical) else { return Vec::new() };
        let Some(parsed) = self.parse(&logical) else { return Vec::new() };
        let root = parsed.parse.syntax();
        offsets
            .iter()
            .map(|&offset| {
                let mut out: Vec<Span> = Vec::new();
                let at = ebe_syntax::TextSize::from(offset.min(text.len() as u32));
                let token = root.token_at_offset(at).right_biased().or_else(|| root.token_at_offset(at).left_biased());
                let Some(token) = token else { return out };
                let mut push = |r: ebe_syntax::TextRange| {
                    let span = (r.start().into(), r.end().into());
                    if out.last() != Some(&span) {
                        out.push(span);
                    }
                };
                push(token.text_range());
                for node in token.parent_ancestors() {
                    push(node.text_range());
                }
                out
            })
            .collect()
    }
}

/// What an inlay hint shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlayKind {
    /// The type of a variable whose type is not written: `: Vec<i32>` after its name.
    Type,
    /// The name of the parameter an argument is for: `width:` before it.
    Parameter,
}

/// A hint an editor shows between the characters of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    /// The byte offset it is shown at.
    pub offset: u32,
    pub label: String,
    pub kind: InlayKind,
}

/// Whether an argument says by itself what it is for: it is the parameter's name, or ends
/// with it (`self.width` for `width`).
fn names_itself(arg: &str, param: &str) -> bool {
    let arg = arg.trim().trim_start_matches("&mut ").trim_start_matches('&').trim_start_matches('*');
    arg == param || arg.ends_with(&format!(".{param}")) || arg.ends_with(&format!("_{param}"))
}

fn is_literal(arg: &str) -> bool {
    let arg = arg.trim().trim_start_matches('-');
    arg.starts_with(|c: char| c.is_ascii_digit() || c == '"' || c == '\'')
        || matches!(arg, "true" | "false" | "None")
        || arg.starts_with("c\"")
}

impl Ide<'_, '_> {
    /// The hints for the part `span` of `path`: the types of variables whose type is not
    /// written, and the names of parameters at calls where the argument does not say it.
    pub fn inlay_hints(&mut self, path: &Path, span: Span) -> Vec<InlayHint> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some(text) = self.source(path) else { return Vec::new() };
        let refs = self.refs(&logical);
        let env = self.packages().env.clone();
        let within = |s: Span| s.1 >= span.0 && s.0 <= span.1;
        let mut out = Vec::new();
        for r in refs.iter().filter(|r| r.decl && within(r.span)) {
            let Symbol::Local { param: false, .. } = r.symbol else { continue };
            let Some((_, ty)) = r.detail.as_deref().and_then(|d| d.split_once(": ")) else { continue };
            if ty.contains("{unknown}") || ty == "_" {
                continue;
            }
            // a type written after the name needs no hint
            let after = text[(r.span.1 as usize).min(text.len())..].trim_start();
            if after.starts_with(':') && !after.starts_with("::") {
                continue;
            }
            out.push(InlayHint { offset: r.span.1, label: format!(": {ty}"), kind: InlayKind::Type });
        }
        let Some(parsed) = self.parse(&logical) else { return out };
        let mut def_by_end: HashMap<u32, DefId> = HashMap::with_capacity(refs.len());
        for r in &refs {
            if let Symbol::Def(id) = r.symbol {
                def_by_end.entry(r.span.1).or_insert(id);
            }
        }
        for node in parsed.parse.syntax().descendants() {
            let range = node.text_range();
            if !within((range.start().into(), range.end().into())) {
                continue;
            }
            let (name, args): (Option<ebe_syntax::TextRange>, Vec<ast::Expr>) = if let Some(call) = ast::CallExpr::cast(node.clone()) {
                let callee = call.callee().map(|c| c.syntax().text_range());
                (callee, call.args().collect())
            } else if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                (call.name_ref().map(|n| n.syntax().text_range()), call.args().collect())
            } else {
                continue;
            };
            let (Some(name), false) = (name, args.is_empty()) else { continue };
            // the function the callee names: the reference that ends where its name does
            let end: u32 = name.end().into();
            let Some(&id) = def_by_end.get(&end) else {
                continue;
            };
            let Some(sig) = env.fn_sig(id) else { continue };
            // a method called as one has its `self` before the parentheses
            let skip = usize::from(ast::MethodCallExpr::cast(node.clone()).is_some() && sig.self_kind.is_some());
            let params: Vec<&String> = sig.params.iter().skip(skip).map(|(n, _)| n).collect();
            for (arg, param) in args.iter().zip(params.iter()) {
                let arg_text = arg.syntax().text().to_string();
                if param.len() < 2 || param.starts_with('_') || names_itself(&arg_text, param) {
                    continue;
                }
                // one argument says what it is through the function's name, or the value a
                // method is called on, unless it is a bare value given to a function
                if params.len() == 1 && (skip == 1 || !is_literal(&arg_text) || sig.name.ends_with(param.as_str())) {
                    continue;
                }
                let at: u32 = arg.syntax().text_range().start().into();
                out.push(InlayHint { offset: at, label: format!("{param}:"), kind: InlayKind::Parameter });
            }
        }
        out.sort_by_key(|h| h.offset);
        out
    }
}

impl Ide<'_, '_> {
    /// A hover's text with the code that its doc comment shows from files of the package
    /// (`file="examples/blink.ebe"`) put in, as on the pages.
    fn with_snippets(&self, text: String, file: FileId) -> String {
        if !text.contains("file=") {
            return text;
        }
        let Some(root) = self.logical_of(file).and_then(|l| ebe_engine::find_root(&self.absolute(&l))) else {
            return text;
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).map_err(|e| e.to_string());
        let (expanded, _) = ebe_doc_model::examples::expand_snippets(&text, &read);
        shown_doc(&expanded)
    }

    pub fn hover(&mut self, path: &Path, offset: u32) -> Option<Hover> {
        let logical = self.logical(path)?;
        let refs = self.refs(&logical);
        let env = self.packages().env.clone();
        let r = ref_at(&refs, offset)?;
        let contents = match &r.symbol {
            Symbol::Def(id) => {
                let text = describe_def(&env, *id)?;
                self.with_snippets(text, id.file)
            }
            Symbol::Variant(adt, idx) => {
                let def = env.adt(*adt)?;
                let v = def.variants().get(*idx as usize)?;
                let tys: Vec<String> =
                    v.fields.iter().map(|f| env.display(&f.ty, &def.generics)).collect();
                let args = if tys.is_empty() { String::new() } else { format!("({})", tys.join(", ")) };
                let code = fence(&format!("{}::{}{args}", def.name, v.name));
                match &v.doc {
                    Some(doc) => format!("{code}\n\n{}", shown_doc(doc)),
                    None => code,
                }
            }
            Symbol::Field(adt, variant, idx) => {
                let code = fence(r.detail.as_deref()?);
                let doc = env
                    .adt(*adt)
                    .and_then(|def| def.fields(*variant).get(*idx as usize))
                    .and_then(|f| f.doc.as_ref());
                match doc {
                    Some(doc) => format!("{code}\n\n{}", shown_doc(doc)),
                    None => code,
                }
            }
            Symbol::Local { .. } => fence(r.detail.as_deref()?),
            Symbol::Package(p) => fence(&format!("package {}", p.replace('/', "::"))),
            Symbol::Builtin(name) => format!("{}\n\n{}", fence(name), builtin_doc(name)),
            Symbol::TypeParam => "type parameter".to_string(),
            Symbol::Primitive => "built-in type".to_string(),
            Symbol::File(file) => match std::fs::metadata(file) {
                Ok(meta) => format!("`{file}`\n\n{} bytes", meta.len()),
                Err(_) => format!("`{file}`"),
            },
        };
        Some(Hover { span: r.span, contents })
    }

    pub fn definition(&mut self, path: &Path, offset: u32) -> Option<Location> {
        let logical = self.logical(path)?;
        let refs = self.refs(&logical);
        let env = self.packages().env.clone();
        let r = ref_at(&refs, offset)?;
        match &r.symbol {
            Symbol::Def(id) => def_location(self, &env, *id),
            Symbol::Variant(adt, _) | Symbol::Field(adt, _, _) => {
                // jump to the declaration inside the type when it is in an analysed file
                let target = self.logical_of(adt.file)?;
                let target_refs = self.refs(&target);
                target_refs
                    .iter()
                    .find(|t| t.decl && t.symbol == r.symbol)
                    .map(|t| Location { path: self.absolute(&target), span: t.span })
                    .or_else(|| def_location(self, &env, *adt))
            }
            Symbol::Local { decl, .. } => Some(Location { path: path.to_path_buf(), span: *decl }),
            Symbol::File(file) => Some(Location { path: PathBuf::from(file), span: (0, 0) }),
            _ => None,
        }
    }

    pub fn type_definition(&mut self, path: &Path, offset: u32) -> Option<Location> {
        let logical = self.logical(path)?;
        let info = self.ide_info(&logical)?;
        let env = self.packages().env.clone();
        let reference = ref_at(&info.refs, offset);
        let named_type = reference.and_then(|r| match &r.symbol {
            Symbol::Def(id) if env.adt(*id).is_some() || env.trait_def(*id).is_some() => Some(*id),
            Symbol::Variant(id, _) => Some(*id),
            _ => None,
        });
        if let Some(id) = named_type {
            return def_location(self, &env, id);
        }
        let precise = reference.and_then(|r| match &r.symbol {
            Symbol::Local { decl, .. } => info.local_types.iter().find(|(span, _)| span == decl).map(|(_, ty)| ty),
            Symbol::Def(id) => env.const_sig(*id).map(|sig| &sig.ty)
                .or_else(|| env.static_sig(*id).map(|sig| &sig.ty)),
            _ => None,
        });
        let mut ty = precise.or_else(|| {
            let span = reference.map_or((offset, offset), |r| r.span);
            info.types.iter()
                .filter(|(expr, _)| expr.0 <= span.0 && span.1 <= expr.1 && span.0 < expr.1)
                .min_by_key(|(expr, _)| expr.1 - expr.0)
                .map(|(_, ty)| ty)
        })?;
        loop {
            match ty {
                Ty::Adt(id, _) => return def_location(self, &env, *id),
                Ty::Dyn(dyn_ty) => return def_location(self, &env, dyn_ty.trait_ref.trait_id),
                Ty::Ref(inner, _) | Ty::Ptr(inner) | Ty::Array(inner, _) | Ty::Slice(inner, _) => ty = inner,
                _ => return None,
            }
        }
    }

    /// Formatted source of a file, or `None` when it has syntax errors.
    pub fn format(&mut self, path: &Path) -> Option<String> {
        let logical = self.logical(path)?;
        let parsed = self.parse(&logical)?;
        if !parsed.parse.errors.is_empty() {
            return None;
        }
        Some(ebe_fmt::format(&parsed.parse.syntax()))
    }

    /// Semantic tokens for a whole file, in source order and without overlaps.
    pub fn semantic_tokens(&mut self, path: &Path) -> Vec<SemanticToken> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let refs = self.refs(&logical);
        let env = self.packages().env.clone();
        let Some(parsed) = self.parse(&logical) else { return Vec::new() };
        let mut ref_by_span: HashMap<Span, &IdeRef> = HashMap::with_capacity(refs.len());
        for r in &refs {
            ref_by_span.entry(r.span).or_insert(r);
        }
        let mut out = Vec::new();
        for event in parsed.parse.syntax().preorder_with_tokens() {
            let WalkEvent::Enter(el) = event else { continue };
            let Some(tok) = el.into_token() else { continue };
            let range = tok.text_range();
            let span: Span = (range.start().into(), range.end().into());
            let kind = tok.kind();
            let mut modifiers = 0;
            let token_kind = if kind == SyntaxKind::IDENT {
                let Some(&r) = ref_by_span.get(&span) else { continue };
                if r.decl {
                    modifiers |= MOD_DECLARATION;
                }
                match &r.symbol {
                    Symbol::Def(id) => {
                        if env.scope_of(id.file).is_some_and(|s| ebe_sema::scope::is_core_package(&s.path)) {
                            modifiers |= MOD_DEFAULT_LIBRARY;
                        }
                        if env.static_sig(*id).is_some() {
                            TokenKind::Variable
                        } else if let Some(sig) = env.fn_sig(*id) {
                            if sig.self_kind.is_some() { TokenKind::Method } else { TokenKind::Function }
                        } else if let Some(adt) = env.adt(*id) {
                            if adt.is_enum() { TokenKind::Enum } else { TokenKind::Struct }
                        } else if env.trait_def(*id).is_some() {
                            TokenKind::Interface
                        } else {
                            TokenKind::Variable
                        }
                    }
                    Symbol::Variant(..) => TokenKind::EnumMember,
                    Symbol::Field(..) => TokenKind::Property,
                    Symbol::Local { mutable, param, .. } => {
                        if *mutable {
                            modifiers |= MOD_MUTABLE;
                        }
                        if *param { TokenKind::Parameter } else { TokenKind::Variable }
                    }
                    Symbol::Package(_) => TokenKind::Namespace,
                    Symbol::Builtin(_) => {
                        modifiers |= MOD_DEFAULT_LIBRARY;
                        TokenKind::Function
                    }
                    Symbol::TypeParam => TokenKind::TypeParameter,
                    Symbol::Primitive => {
                        modifiers |= MOD_DEFAULT_LIBRARY;
                        TokenKind::Type
                    }
                    Symbol::File(_) => TokenKind::String,
                }
            } else if kind.is_keyword() {
                TokenKind::Keyword
            } else if kind == SyntaxKind::COMMENT {
                TokenKind::Comment
            } else if matches!(kind, SyntaxKind::STRING | SyntaxKind::CSTRING | SyntaxKind::CHAR) {
                TokenKind::String
            } else if matches!(kind, SyntaxKind::INT | SyntaxKind::FLOAT | SyntaxKind::BYTE) {
                TokenKind::Number
            } else {
                continue;
            };
            out.push(SemanticToken { span, kind: token_kind, modifiers });
        }
        out
    }
}

/// Completions for the members of a value of type `ty`: what can follow `value.`.
fn member_completions(
    env: &Env,
    here: &PackageScope,
    file: Option<FileId>,
    ty: &Ty,
    out: &mut Vec<Completion>,
) {
    let mut ty = ty;
    while let Ty::Ref(inner, _) = ty {
        ty = inner;
    }
    member_completions_of(env, here, ty, out);
    // the methods of the traits in scope that the type implements
    let (Some(file), Some(head)) = (file, ebe_sema::scope::head_key(ty)) else { return };
    let imported = here.imports.get(&file).into_iter().flat_map(|i| i.values()).filter_map(|i| i.ty);
    // the core traits every file has in scope; a destructor cannot be called
    let prelude = ebe_sema::scope::PRELUDE_TRAITS
        .iter()
        .filter(|name| **name != "Drop")
        .filter_map(|name| env.core_type(name));
    for trait_id in here.traits.keys().copied().chain(imported).chain(prelude) {
        let Some(tr) = env.trait_def(trait_id) else { continue };
        let implemented = env.impls_for(trait_id, &head, &here.owner).iter().any(|imp| {
            ebe_sema::scope::match_ty(&imp.self_ty, ty, &mut vec![None; imp.generics.len()])
        });
        if !implemented {
            continue;
        }
        for sig in tr.method_order.iter().filter_map(|m| env.fn_sig(*m)) {
            if sig.self_kind.is_some() && !out.iter().any(|c| c.label == sig.name) {
                out.push(Completion {
                    label: sig.name.clone(),
                    kind: CompletionKind::Method,
                    detail: Some(env.display_sig(sig)),
                });
            }
        }
    }
}

/// What a type has of its own: fields, its methods and the ones the compiler provides.
fn member_completions_of(env: &Env, here: &PackageScope, ty: &Ty, out: &mut Vec<Completion>) {
    let method = |out: &mut Vec<Completion>, id: &DefId| {
        let Some(sig) = env.fn_sig(*id) else { return };
        // only what can be called on a value, and only what this file may call
        if sig.self_kind.is_some() && (sig.is_pub || sig.package == here.path) && sig.name != "drop" {
            out.push(Completion {
                label: sig.name.clone(),
                kind: CompletionKind::Method,
                detail: Some(env.display_sig(sig)),
            });
        }
    };
    let builtin = |out: &mut Vec<Completion>, names: &[&str]| {
        for name in names {
            out.push(Completion { label: name.to_string(), kind: CompletionKind::Method, detail: None });
        }
    };
    let str_methods = |out: &mut Vec<Completion>| {
        if let Some(table) = env.core().and_then(|core| core.prim_methods.get("str")) {
            table.values().for_each(|id| method(out, id));
        }
    };
    // the methods of `[T]`, and of `[mut T]` for a view that can be written through
    let view_methods = |out: &mut Vec<Completion>, mutable: bool| {
        let keys: &[&str] = if mutable { &["[]", "[mut]"] } else { &["[]"] };
        for key in keys {
            if let Some(table) = env.core().and_then(|core| core.prim_methods.get(*key)) {
                table.values().for_each(|id| {
                    let known = env.fn_sig(*id).is_some_and(|sig| out.iter().any(|c| c.label == sig.name));
                    if !known {
                        method(out, id);
                    }
                });
            }
        }
    };
    if let Some(elems) = env.tuple_elems(ty) {
        for (i, elem) in elems.iter().enumerate() {
            out.push(Completion {
                label: i.to_string(),
                kind: CompletionKind::Field,
                detail: Some(env.display(elem, &[])),
            });
        }
        return;
    }
    match ty {
        Ty::Adt(id, _) => {
            let Some(adt) = env.adt(*id) else { return };
            for field in adt.struct_fields() {
                if field.is_pub || adt.package == here.path {
                    out.push(Completion {
                        label: field.name.clone(),
                        kind: CompletionKind::Field,
                        detail: Some(env.display(&field.ty, &adt.generics)),
                    });
                }
            }
            if let Some(table) = env.scope_of(id.file).and_then(|s| s.methods.get(id)) {
                table.values().for_each(|id| method(out, id));
            }
            if env.as_str_method(*id).is_some() {
                str_methods(out);
            }
            if adt.hooks.as_slice.is_some() {
                view_methods(out, adt.hooks.as_mut_slice.is_some());
            }
            if !out.iter().any(|c| c.label == "clone") {
                builtin(out, &["clone"]);
            }
        }
        Ty::Str => {
            str_methods(out);
            builtin(out, &["len", "bytes", "ptr"]);
        }
        Ty::Slice(_, mutable) => {
            builtin(out, &["len", "ptr"]);
            view_methods(out, *mutable);
        }
        Ty::Array(_, _) => {
            builtin(out, &["len", "as_slice", "as_mut_slice"]);
            view_methods(out, true);
        }
        Ty::Ptr(_) => builtin(out, &["read", "write", "add", "offset", "is_null"]),
        other => {
            let key = ebe_sema::scope::prim_key(other);
            if let Some(table) = key.and_then(|k| env.core()?.prim_methods.get(k)) {
                table.values().for_each(|id| method(out, id));
            }
        }
    }
}

/// Completions for what a package offers to the file that `here` describes.
fn package_completions(env: &Env, here: &PackageScope, package: &PackageScope, out: &mut Vec<Completion>) {
    let visible = |is_pub: bool| is_pub || package.path == here.path;
    for (name, id) in &package.values {
        if let Some(sig) = package.fns.get(id).filter(|s| visible(s.is_pub)) {
            out.push(Completion {
                label: name.clone(),
                kind: CompletionKind::Function,
                detail: Some(env.display_sig(sig)),
            });
        } else if let Some(c) = package.consts.get(id).filter(|c| visible(c.is_pub)) {
            out.push(Completion {
                label: name.clone(),
                kind: CompletionKind::Constant,
                detail: Some(env.display(&c.ty, &[])),
            });
        } else if let Some(s) = package.statics.get(id).filter(|s| visible(s.is_pub)) {
            out.push(Completion {
                label: name.clone(),
                kind: CompletionKind::Constant,
                detail: Some(env.display(&s.ty, &[])),
            });
        }
    }
    for (name, id) in &package.types {
        if let Some(adt) = package.adts.get(id).filter(|a| visible(a.is_pub)) {
            let kind = if adt.is_enum() { CompletionKind::Enum } else { CompletionKind::Struct };
            out.push(Completion { label: name.clone(), kind, detail: None });
        } else if package.traits.get(id).is_some_and(|t| visible(t.is_pub)) {
            out.push(Completion { label: name.clone(), kind: CompletionKind::Trait, detail: None });
        }
    }
}

struct RenameEdit {
    original: Span,
    replacement: String,
    // A shorthand token names two symbols. Each gets its own span in the expanded edit.
    renamed: Span,
    other: Option<Span>,
    shift_after: i64,
}

impl RenameEdit {
    fn apply(
        output: &mut String,
        text: &str,
        previous_end: u32,
        reference: &IdeRef,
        new_name: &str,
    ) -> Result<Self, String> {
        let (start, end) = reference.span;
        let old = text.get(start as usize..end as usize).ok_or("an invalid rename range")?;
        let prefix = text.get(previous_end as usize..start as usize).ok_or("overlapping rename ranges")?;
        output.push_str(prefix);
        let first = output.len() as u32;
        let renamed_len = new_name.len() as u32;
        let old_len = end - start;
        let (replacement, renamed, other) = match (&reference.symbol, reference.shorthand) {
            (Symbol::Field(..), true) => {
                let second = first + renamed_len + 2;
                (format!("{new_name}: {old}"), (first, first + renamed_len), Some((second, second + old_len)))
            }
            (Symbol::Local { .. }, true) => {
                let second = first + old_len + 2;
                (format!("{old}: {new_name}"), (second, second + renamed_len), Some((first, first + old_len)))
            }
            _ => (new_name.to_string(), (first, first + renamed_len), None),
        };
        output.push_str(&replacement);
        Ok(Self {
            original: reference.span,
            replacement,
            renamed,
            other,
            shift_after: output.len() as i64 - i64::from(end),
        })
    }

    fn project_point(edits: &[Self], offset: u32, end: bool) -> u32 {
        let i = edits.partition_point(|edit| edit.original.0 < offset);
        let Some(edit) = i.checked_sub(1).map(|i| &edits[i]) else { return offset };
        if offset >= edit.original.1 || end {
            (i64::from(offset.max(edit.original.1)) + edit.shift_after) as u32
        } else {
            edit.other.map_or(edit.renamed.0, |other| other.0.min(edit.renamed.0))
        }
    }

    fn project_span(edits: &[Self], span: Span) -> Span {
        (Self::project_point(edits, span.0, false), Self::project_point(edits, span.1, true))
    }

    fn project_reference(edits: &[Self], span: Span, renamed: bool) -> Span {
        if let Ok(i) = edits.binary_search_by_key(&span, |edit| edit.original) {
            let edit = &edits[i];
            if renamed {
                return edit.renamed;
            }
            if let Some(other) = edit.other {
                return other;
            }
        }
        Self::project_span(edits, span)
    }
}

fn project_symbol(symbol: &Symbol, target: &Symbol, edits: &[RenameEdit]) -> Symbol {
    match symbol {
        Symbol::Local { decl, mutable, param } => Symbol::Local {
            decl: RenameEdit::project_reference(edits, *decl, symbol == target),
            mutable: *mutable,
            param: *param,
        },
        _ => symbol.clone(),
    }
}

/// What a name resolves to, as a rename has to keep it: a definition by where it is declared
/// once the edits are made, since its `DefId` is made from its name (and the name of the type
/// whose impl it is in), and anything else as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolved {
    Decl(FileId, Span, Option<u32>, Option<Option<u32>>),
    Symbol(Symbol),
}

type RenameRefs = BTreeMap<Span, Vec<(Resolved, bool)>>;
type RenameErrors = BTreeSet<(Span, String)>;

fn validate_rename_file(
    before: (RenameRefs, RenameErrors),
    after: (RenameRefs, RenameErrors),
    target: &Resolved,
) -> bool {
    let (original_refs, original_errors) = before;
    let (new_refs, new_errors) = after;
    new_errors.is_subset(&original_errors)
        && original_refs.iter().all(|(span, refs)| {
            new_refs.get(span).is_some_and(|new| refs.iter().all(|r| new.contains(r)))
        })
        && new_refs.iter().all(|(span, refs)| {
            refs.iter().filter(|(symbol, _)| symbol == target).all(|r| {
                original_refs.get(span).is_some_and(|old| old.contains(r))
            })
        })
}

impl Ide<'_, '_> {
    /// The items of a file, for an editor's outline.
    pub fn document_symbols(&mut self, path: &Path) -> Vec<DocumentSymbol> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some(items) = self.items(&logical) else { return Vec::new() };
        let mut out = Vec::new();
        for def in &items.tree.defs {
            let mut children = Vec::new();
            let kind = match &def.kind {
                DefKind::Fn(_) if def.parent_impl.is_some() || def.parent_trait.is_some() => {
                    SymbolKind::Method
                }
                DefKind::Trait(_) => SymbolKind::Trait,
                DefKind::TypeAlias(_) => SymbolKind::TypeAlias,
                DefKind::Fn(_) => SymbolKind::Function,
                DefKind::Const(_) | DefKind::Static(_) => SymbolKind::Constant,
                DefKind::Struct(decl) => {
                    children.extend(decl.fields.iter().map(|f| DocumentSymbol {
                        name: f.name.clone(),
                        kind: SymbolKind::Field,
                        span: f.span,
                        name_span: f.span,
                        children: Vec::new(),
                    }));
                    SymbolKind::Struct
                }
                DefKind::Enum(decl) => {
                    children.extend(decl.variants.iter().map(|v| DocumentSymbol {
                        name: match v.kind {
                            VariantKind::Unit => v.name.clone(),
                            _ => format!("{}(..)", v.name),
                        },
                        kind: SymbolKind::EnumMember,
                        span: v.span,
                        name_span: v.span,
                        children: Vec::new(),
                    }));
                    SymbolKind::Enum
                }
            };
            out.push(DocumentSymbol {
                name: def.name.clone(),
                kind,
                span: def.span,
                name_span: def.name_span,
                children,
            });
        }
        out
    }

    /// Every place the symbol at `offset` is written, as (logical path, reference).
    fn occurrences(s: &mut Session, logical: &str, offset: u32) -> Option<(Symbol, Vec<(String, IdeRef)>)> {
        let refs = Ide(s).refs(logical);
        let symbol = ref_at(&refs, offset)?.symbol.clone();
        let files = match &symbol {
            Symbol::Local { .. } => vec![logical.to_string()],
            Symbol::Def(_) | Symbol::Variant(..) | Symbol::Field(..) => s.paths(),
            _ => return None,
        };
        let mut found = Vec::new();
        for file in files {
            let mut seen = BTreeSet::new();
            for r in Ide(s).refs(&file) {
                if r.symbol == symbol && seen.insert(r.span) {
                    found.push((file.clone(), r));
                }
            }
        }
        Some((symbol, found))
    }

    /// Where the symbol at `offset` is used, optionally with where it is declared.
    pub fn references(&mut self, path: &Path, offset: u32, with_declaration: bool) -> Vec<Location> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some((_, found)) = Self::occurrences(self, &logical, offset) else { return Vec::new() };
        found
            .into_iter()
            .filter(|(_, r)| with_declaration || !r.decl)
            .map(|(file, r)| Location { path: self.absolute(&file), span: r.span })
            .collect()
    }

    fn rename_target(&mut self, logical: &str, offset: u32) -> Result<(Symbol, Vec<(String, IdeRef)>), String> {
        let (symbol, found) = Self::occurrences(self, logical, offset)
            .ok_or("there is nothing here that can be renamed")?;
        if found.iter().any(|(file, _)| !file.starts_with("src/")) {
            return Err("this name is defined or used outside the project and cannot be renamed here".into());
        }
        if !found.iter().any(|(_, reference)| reference.decl) {
            return Err("the declaration of this name could not be resolved".into());
        }
        Ok((symbol, found))
    }

    pub fn prepare_rename(&mut self, path: &Path, offset: u32) -> Option<Span> {
        let logical = self.logical(path)?;
        let span = ref_at(&self.refs(&logical), offset)?.span;
        self.rename_target(&logical, offset).ok()?;
        Some(span)
    }

    /// The edits that rename the symbol at `offset` to `new_name`: for each file, spans and
    /// the text to put there.
    pub fn rename(
        &mut self,
        path: &Path,
        offset: u32,
        new_name: &str,
    ) -> Result<FileEdits, String> {
        if !is_identifier(new_name) {
            return Err(format!("`{new_name}` is not a valid name"));
        }
        let logical = self.logical(path).ok_or("this file is not part of the workspace")?;
        let (symbol, mut found) = self.rename_target(&logical, offset)?;
        let (decl_file, decl) = found.iter().find(|(_, r)| r.decl)
            .map(|(file, r)| (file.clone(), r.clone()))
            .ok_or("the declaration of this name could not be resolved")?;
        let text = self.text(&decl_file).map(|t| t.0).ok_or("a file disappeared")?;
        if text.get(decl.span.0 as usize..decl.span.1 as usize) == Some(new_name) {
            return Ok(Vec::new());
        }

        found.sort_by(|(a, r), (b, s)| (a, r.span).cmp(&(b, s.span)));
        let mut changes = BTreeMap::new();
        let mut sources = BTreeMap::new();
        for group in found.chunk_by(|a, b| a.0 == b.0) {
            let file = &group[0].0;
            let text = self.text(file).map(|t| t.0).ok_or("a file disappeared")?;
            let mut updated = String::with_capacity(text.len());
            let mut edits = Vec::new();
            let mut end = 0;
            for (_, reference) in group {
                edits.push(RenameEdit::apply(&mut updated, &text, end, reference, new_name)?);
                end = reference.span.1;
            }
            updated.push_str(&text[end as usize..]);
            sources.insert(file.clone(), Arc::<str>::from(updated));
            changes.insert(file.clone(), edits);
        }

        let files = if matches!(symbol, Symbol::Local { .. }) { vec![logical] } else { self.paths() };
        // Compare bindings at their post-edit locations so a shifted declaration in
        // the same file keeps its identity, including locals introduced by a pattern.
        let originals: Vec<_> = files.iter().map(|file| {
            self.rename_analysis(file, &symbol, Some(&changes))
        }).collect();
        let decl_edits = changes.get(&decl_file).map_or(&[][..], Vec::as_slice);
        let projected = project_symbol(&symbol, &symbol, decl_edits);
        let target = self.resolved(&projected, &symbol, Some(&changes));
        let valid = self.with_speculative_sources(sources, |session| {
            files.iter().zip(originals).all(|(file, original)| {
                validate_rename_file(original, Ide(session).rename_analysis(file, &projected, None), &target)
            })
        });
        if !valid {
            return Err(format!("renaming to `{new_name}` would change name resolution or introduce errors"));
        }
        Ok(changes.into_iter().map(|(file, edits)| {
            (self.absolute(&file), edits.into_iter().map(|e| (e.original, e.replacement)).collect())
        }).collect())
    }

    /// The names of a file and what they resolve to, and its errors: with `changes`, where
    /// they will be once the rename's edits are made; without, as they are.
    fn rename_analysis(
        &mut self,
        file: &str,
        target: &Symbol,
        changes: Option<&BTreeMap<String, Vec<RenameEdit>>>,
    ) -> (RenameRefs, RenameErrors) {
        let edits = changes.and_then(|c| c.get(file)).map_or(&[][..], Vec::as_slice);
        let mut refs = RenameRefs::new();
        for r in self.refs(file) {
            let span = RenameEdit::project_reference(edits, r.span, r.symbol == *target);
            let symbol = project_symbol(&r.symbol, target, edits);
            refs.entry(span).or_default().push((self.resolved(&symbol, target, changes), r.decl));
        }
        let errors = self.file_diagnostics(file).into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| (RenameEdit::project_span(edits, d.span), d.message))
            .collect();
        (refs, errors)
    }

    /// What `symbol` resolves to, for comparing a file before and after a rename.
    fn resolved(&mut self, symbol: &Symbol, target: &Symbol, changes: Option<&BTreeMap<String, Vec<RenameEdit>>>) -> Resolved {
        let (id, variant, field) = match symbol {
            Symbol::Def(id) => (*id, None, None),
            Symbol::Variant(id, variant) => (*id, Some(*variant), None),
            Symbol::Field(id, variant, field) => (*id, Some(*field), Some(*variant)),
            other => return Resolved::Symbol(other.clone()),
        };
        let env = self.packages().env.clone();
        let Some(span) = env.scope_of(id.file).and_then(|s| s.def_info.get(&id)).map(|d| d.name_span) else {
            return Resolved::Symbol(symbol.clone());
        };
        let span = match changes {
            Some(changes) => {
                let edits = self.logical_of(id.file).and_then(|file| changes.get(&file)).map_or(&[][..], Vec::as_slice);
                let renamed = matches!(target, Symbol::Def(target) if *target == id);
                RenameEdit::project_reference(edits, span, renamed)
            }
            None => span,
        };
        Resolved::Decl(id.file, span, variant, field)
    }

    /// What can be written at `offset`. The editor narrows the list down as the user types.
    pub fn completions(&mut self, path: &Path, offset: u32) -> Vec<Completion> {
        let Some(logical) = self.logical(path) else { return Vec::new() };
        let Some((text, _)) = self.text(&logical) else { return Vec::new() };
        let env = self.packages().env.clone();
        let Some(here) = self.file_id(&logical).and_then(|id| env.scope_of(id)) else { return Vec::new() };
        let bytes = text.as_bytes();
        let offset = (offset as usize).min(bytes.len());
        // the start of the word being typed, and what is in front of it
        let mut start = offset;
        while start > 0 && is_ident_byte(bytes[start - 1]) {
            start -= 1;
        }
        let before = &text[..start];
        let mut out = Vec::new();

        if let Some(receiver) = before.strip_suffix('.') {
            // members of the value in front of the dot: the widest expression ending there
            let end = receiver.trim_end().len() as u32;
            let types = self.ide_info(&logical).map(|i| i.types.clone()).unwrap_or_default();
            let ty = types
                .iter()
                .filter(|(span, _)| span.1 == end)
                .min_by_key(|(span, _)| span.0)
                .map(|(_, ty)| ty.clone());
            if let Some(ty) = ty {
                member_completions(&env, here, self.file_id(&logical), &ty, &mut out);
            }
        } else if let Some(prefix) = before.strip_suffix("::") {
            // what a package, type or number type offers
            let path_start = prefix
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
                .map_or(0, |i| i + 1);
            let segments: Vec<String> =
                prefix[path_start..].split("::").filter(|s| !s.is_empty()).map(String::from).collect();
            let file = self.file_id(&logical);
            let resolver = file.map(|f| ebe_sema::scope::Resolver::for_file(&env, here, f));
            let (package, used) = resolver.as_ref().map_or((None, 0), |r| r.package_prefix(&segments));
            match (package, &segments[used..]) {
                (Some(package), []) => {
                    if let Some(scope) = env.package_scope(&package) {
                        package_completions(&env, here, scope, &mut out);
                    }
                }
                (package, [name]) => {
                    let scope = package.as_ref().and_then(|p| env.package_scope(p));
                    let ty = match scope {
                        Some(scope) => scope.types.get(name).copied(),
                        None => resolver.as_ref().and_then(|r| r.type_named(name)),
                    };
                    if let Some(adt) = ty.and_then(|id| env.adt(id)) {
                        for v in adt.variants() {
                            out.push(Completion {
                                label: v.name.clone(),
                                kind: CompletionKind::EnumMember,
                                detail: None,
                            });
                        }
                        let methods = env.scope_of(adt.id.file).and_then(|s| s.methods.get(&adt.id));
                        for id in methods.into_iter().flat_map(|t| t.values()) {
                            let Some(sig) = env.fn_sig(*id) else { continue };
                            if (sig.is_pub || sig.package == here.path) && sig.name != "drop" {
                                out.push(Completion {
                                    label: sig.name.clone(),
                                    kind: CompletionKind::Function,
                                    detail: Some(env.display_sig(sig)),
                                });
                            }
                        }
                    } else if let Some(primitive) = ebe_sema::ty::primitive_type(name) {
                        let methods = ebe_sema::scope::prim_key(&primitive)
                            .and_then(|key| env.core()?.prim_methods.get(key));
                        for id in methods.into_iter().flat_map(|table| table.values()) {
                            let Some(sig) = env.fn_sig(*id) else { continue };
                            if sig.self_kind.is_none() && (sig.is_pub || sig.package == here.path) {
                                out.push(Completion {
                                    label: sig.name.clone(),
                                    kind: CompletionKind::Function,
                                    detail: Some(env.display_sig(sig)),
                                });
                            }
                        }
                        for constant in ["MIN", "MAX", "EPSILON", "INFINITY", "NAN"] {
                            if ebe_sema::consteval::primitive_const(name, constant).is_some() {
                                out.push(Completion {
                                    label: constant.to_string(),
                                    kind: CompletionKind::Constant,
                                    detail: None,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        } else {
            if let Some(parsed) = self.parse(&logical) {
                let root = parsed.parse.syntax();
                // Later declarations shadow earlier declarations in enclosing scopes.
                for r in self.refs(&logical).iter().rev() {
                    let Symbol::Local { decl, .. } = r.symbol else { continue };
                    if !r.decl || decl.1 as usize > start {
                        continue;
                    }
                    let name = text.get(r.span.0 as usize..r.span.1 as usize).unwrap_or_default();
                    let visible = lexical_scope(&root, decl).is_some_and(|(lo, hi)| {
                        lo as usize <= start
                            && (start < hi as usize || start == text.len() && start == hi as usize)
                    });
                    if visible && name != "_" && !out.iter().any(|c: &Completion| c.label == name) {
                        let detail = r.detail.as_deref().and_then(|d| d.split_once(": ")).map(|d| d.1.to_string());
                        out.push(Completion { label: name.to_string(), kind: CompletionKind::Variable, detail });
                    }
                }
            }
            package_completions(&env, here, here, &mut out);
            if let Some(file) = self.file_id(&logical)
                && let Some(imports) = here.imports.get(&file)
            {
                for name in imports.keys() {
                    if !out.iter().any(|c| c.label == *name) {
                        out.push(Completion { label: name.clone(), kind: CompletionKind::Package, detail: None });
                    }
                }
            }
            for (name, kind) in PRELUDE {
                out.push(Completion { label: name.to_string(), kind: *kind, detail: None });
            }
            // what only the core library may call is not offered
            for name in ebe_sema::check::BUILTIN_FNS.iter().filter(|n| !n.starts_with("app_")) {
                out.push(Completion {
                    label: name.to_string(),
                    kind: CompletionKind::Function,
                    detail: Some(builtin_doc(name).to_string()),
                });
            }
            for name in PRIMITIVES {
                out.push(Completion { label: name.to_string(), kind: CompletionKind::Struct, detail: None });
            }
            for name in KEYWORDS {
                out.push(Completion { label: name.to_string(), kind: CompletionKind::Keyword, detail: None });
            }
        }
        out.sort_by(|a, b| a.label.cmp(&b.label));
        out.dedup_by(|a, b| a.label == b.label);
        out
    }

    /// The function whose arguments the cursor is among, and which argument it is at.
    pub fn signature_help(&mut self, path: &Path, offset: u32) -> Option<SignatureHelp> {
        let logical = self.logical(path)?;
        let parsed = self.parse(&logical)?;
        let root = parsed.parse.syntax();
        let cursor = ebe_syntax::TextSize::from(offset).min(root.text_range().end());
        let args = root.token_at_offset(cursor).left_biased()?.parent()?.ancestors().find(|node| {
            node.kind() == SyntaxKind::ARG_LIST && node.text_range().start() < cursor
                && !node.children_with_tokens().filter_map(|e| e.into_token())
                    .any(|token| token.kind() == SyntaxKind::R_PAREN && token.text_range().end() <= cursor)
        })?;
        let active = args.children_with_tokens().filter_map(|e| e.into_token())
            .filter(|token| token.kind() == SyntaxKind::COMMA && token.text_range().end() <= cursor)
            .count();
        let call = args.parent()?;
        let is_method_call = call.kind() == SyntaxKind::METHOD_CALL_EXPR;
        let callee = if let Some(method) = ast::MethodCallExpr::cast(call.clone()) {
            method.name_ref()?.syntax().clone()
        } else {
            let mut callee = ast::CallExpr::cast(call)?.callee()?;
            while let ast::Expr::Paren(paren) = callee {
                callee = paren.expr()?;
            }
            let ast::Expr::Path(path) = callee else { return None };
            path.path()?.segments().last()?.name_ref()?.syntax().clone()
        };
        let callee_end: u32 = callee.text_range().end().into();
        let refs = self.refs(&logical);
        let env = self.packages().env.clone();
        let callee = refs.iter().find(|r| r.span.1 == callee_end)?;
        let (label, params) = match &callee.symbol {
            Symbol::Def(id) => {
                let sig = env.fn_sig(*id)?;
                let skip = usize::from(is_method_call && sig.self_kind.is_some());
                let params: Vec<String> = sig
                    .params
                    .iter()
                    .skip(skip)
                    .map(|(name, ty)| match name.as_str() {
                        "self" => env.display(ty, &sig.generics).replace(&env.display(&self_type(&env, sig), &sig.generics), "self"),
                        _ => format!("{name}: {}", env.display(ty, &sig.generics)),
                    })
                    .collect();
                let ret = match &sig.ret {
                    Ty::Unit => String::new(),
                    ret => format!(" -> {}", env.display(ret, &sig.generics)),
                };
                (format!("fn {}({}){ret}", sig.name, params.join(", ")), params)
            }
            Symbol::Variant(adt, index) => {
                let def = env.adt(*adt)?;
                let variant = def.variants().get(*index as usize)?;
                let params: Vec<String> =
                    variant.fields.iter().map(|f| env.display(&f.ty, &def.generics)).collect();
                (format!("{}::{}({})", def.name, variant.name, params.join(", ")), params)
            }
            Symbol::Builtin(name) => (builtin_doc(name).to_string(), Vec::new()),
            _ => return None,
        };
        Some(SignatureHelp { label, params, active })
    }
}

/// The type a method belongs to, as its `self` parameter refers to it.
fn self_type(env: &Env, sig: &ebe_sema::scope::FnSig) -> Ty {
    let _ = env;
    sig.self_ty.clone().unwrap_or(Ty::Error)
}
