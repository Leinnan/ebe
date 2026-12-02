//! What `ebe doc` shows: the public items of the project's own packages, with their
//! declarations and the text of their doc comments.
//!
//! This is a description and not a page. It names every type and trait a declaration
//! mentions that has a page of its own, so whoever lays the pages out can link to it, and it
//! travels from the daemon to the command line as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::sync::Arc;

use ebe_doc_model::{
    DocFile, DocImpl, DocItem, DocKind, DocLibrary, DocLink, DocMember, DocPackage, DocPiece, DocScope, DocSource, Docs,
    prim_page,
};
use ebe_sema::item_tree::VariantKind;
use ebe_sema::scope::{
    AdtDef, AdtKind, Bound, Env, FieldDef, FnSig, HeadKey, ImplDef, PackageScope, TraitDef, VariantDef, head_key,
    is_core_package,
};
use ebe_sema::ty::{DefId, FileId, TraitRef, Ty};
use ebe_syntax::{NodeOrToken, SyntaxKind, SyntaxNode, TextRange, TextSize, ast};

use crate::{Engine, Session, View};

/// What a built-in type is, for its page when no doc comment says it.
fn prim_summary(key: &str) -> Option<String> {
    let int = |bits: &str, signed: bool| {
        let sign = if signed { "signed" } else { "unsigned" };
        format!("The {bits} {sign} integer type.")
    };
    Some(match key {
        "bool" => "The boolean type: `true` or `false`.".to_string(),
        "char" => "A Unicode scalar value: one character of text, as a number.".to_string(),
        "str" => "Text: a run of UTF-8 bytes, which `String` owns and `str` views.".to_string(),
        "f32" => "The 32-bit floating-point type (IEEE 754 single precision).".to_string(),
        "f64" => "The 64-bit floating-point type (IEEE 754 double precision).".to_string(),
        "[]" => "`[T]`: a view of values of one type that sit one after another.".to_string(),
        "[mut]" => "`[mut T]`: a view of values of one type through which they can be changed.".to_string(),
        "isize" => int("pointer-sized", true),
        "usize" => int("pointer-sized", false),
        other => {
            let (signed, bits) = match other.split_at_checked(1)? {
                ("i", bits) => (true, bits),
                ("u", bits) => (false, bits),
                _ => return None,
            };
            bits.parse::<u32>().ok()?;
            int(&format!("{bits}-bit"), signed)
        }
    })
}

/// What a declaration may link to: the structs, enums and traits that have a page, and the
/// built-in types that do.
struct Links<'a> {
    env: &'a Env,
    documented: BTreeSet<DefId>,
    prims: BTreeSet<String>,
}

impl Links<'_> {
    fn of_def(&self, id: DefId) -> Option<DocLink> {
        if !self.documented.contains(&id) {
            return None;
        }
        if let Some(adt) = self.env.adt(id) {
            return Some(link_to(adt));
        }
        let tr = self.env.trait_def(id)?;
        Some(DocLink { package: tr.package.clone(), name: tr.name.clone(), kind: DocKind::Trait })
    }

    fn of_prim(&self, name: &str) -> Option<DocLink> {
        self.prims
            .contains(name)
            .then(|| DocLink { package: "core".to_string(), name: name.to_string(), kind: DocKind::Prim })
    }

    /// The page of the type an impl is for.
    fn of_head(&self, ty: &Ty) -> Option<DocLink> {
        match head_key(ty)? {
            HeadKey::Adt(id) => self.of_def(id),
            HeadKey::Prim(name) => self.of_prim(&name),
            HeadKey::Slice => self.of_prim("slice"),
        }
    }
}

/// Collects the pieces of one declaration.
struct Writer<'a> {
    env: &'a Env,
    links: &'a Links<'a>,
    pieces: Vec<DocPiece>,
}

impl Writer<'_> {
    fn text(&mut self, text: &str) {
        match self.pieces.last_mut() {
            Some(last) if last.link.is_none() => last.text.push_str(text),
            _ => self.pieces.push(DocPiece { text: text.to_string(), link: None }),
        }
    }

    /// A piece as the type printer hands it over: one that names something with a page
    /// links to it.
    fn piece(&mut self, text: &str, id: Option<DefId>) {
        let link = match id {
            Some(id) => self.links.of_def(id),
            None => self.links.of_prim(text),
        };
        match link {
            Some(link) => self.pieces.push(DocPiece { text: text.to_string(), link: Some(link) }),
            None => self.text(text),
        }
    }

    fn ty(&mut self, ty: &Ty, generics: &[String]) {
        let env = self.env;
        env.display_pieces(ty, generics, &mut |text, id| self.piece(text, id));
    }

    fn sig(&mut self, sig: &FnSig) {
        let env = self.env;
        env.sig_pieces(sig, false, &mut |text, id| self.piece(text, id));
    }

    fn trait_ref(&mut self, tr: &TraitRef, generics: &[String]) {
        let env = self.env;
        env.trait_ref_pieces(tr, generics, &mut |text, id| self.piece(text, id));
    }

    fn bound(&mut self, bound: &Bound, generics: &[String]) {
        let env = self.env;
        env.bound_pieces(bound, generics, &mut |text, id| self.piece(text, id));
    }

    fn generics(&mut self, names: &[String]) {
        if !names.is_empty() {
            self.text(&format!("<{}>", names.join(", ")));
        }
    }

    /// `<T: Shape, U>`: type parameters with the bounds on each; the bounds on anything
    /// else are left for `where`.
    fn params_with_bounds<'b>(&mut self, names: &[String], bounds: &'b [Bound]) -> Vec<&'b Bound> {
        if !names.is_empty() {
            self.text("<");
            for (i, name) in names.iter().enumerate() {
                if i > 0 {
                    self.text(", ");
                }
                self.text(name);
                let param = Ty::Param(i as u32);
                for (j, bound) in bounds.iter().filter(|b| b.ty == param).enumerate() {
                    self.text(if j == 0 { ": " } else { " + " });
                    self.bound(bound, names);
                }
            }
            self.text(">");
        }
        bounds.iter().filter(|b| !matches!(b.ty, Ty::Param(i) if (i as usize) < names.len())).collect()
    }

    fn where_clause(&mut self, bounds: &[&Bound], generics: &[String]) {
        for (j, bound) in bounds.iter().enumerate() {
            self.text(if j == 0 { " where " } else { ", " });
            self.ty(&bound.ty, generics);
            self.text(": ");
            self.bound(bound, generics);
        }
    }

    fn finish(self) -> Vec<DocPiece> {
        self.pieces
    }
}

fn link_to(adt: &AdtDef) -> DocLink {
    DocLink { package: adt.package.clone(), name: adt.name.clone(), kind: kind_of(adt) }
}

fn kind_of(adt: &AdtDef) -> DocKind {
    if adt.is_enum() { DocKind::Enum } else { DocKind::Struct }
}

/// What the builder knows of a file besides its package's scope.
struct FileFacts {
    logical: String,
    /// Where each line starts.
    lines: Vec<u32>,
    root: Option<SyntaxNode>,
}

impl FileFacts {
    fn new(logical: String, text: &str, root: Option<SyntaxNode>) -> FileFacts {
        let mut lines = vec![0];
        lines.extend(text.match_indices('\n').map(|(i, _)| i as u32 + 1));
        FileFacts { logical, lines, root }
    }
}

/// Whether a file says, in the comments it starts with, that a program wrote it and it is
/// not to be edited.
fn is_generated(text: &str) -> bool {
    let head: String = text.lines().take(6).take_while(|l| l.starts_with("//")).collect::<Vec<_>>().join(" ");
    let head = head.to_ascii_lowercase();
    head.contains("generated") && head.contains("do not edit")
}

struct Builder<'a> {
    env: &'a Env,
    links: Links<'a>,
    files: BTreeMap<FileId, FileFacts>,
    /// The impls of traits in the described packages, by the head of the type they are for.
    impls_for: BTreeMap<HeadKey, Vec<&'a ImplDef>>,
    /// The same impls by trait.
    impls_of: BTreeMap<DefId, Vec<&'a ImplDef>>,
}

impl<'a> Builder<'a> {
    fn writer(&self) -> Writer<'_> {
        Writer { env: self.env, links: &self.links, pieces: Vec::new() }
    }

    /// Where `offset` of `file` is.
    fn at(&self, file: FileId, offset: u32) -> Option<DocSource> {
        let facts = self.files.get(&file)?;
        let line = facts.lines.partition_point(|start| *start <= offset) as u32;
        Some(DocSource { file: facts.logical.clone(), line })
    }

    fn source(&self, scope: &PackageScope, id: DefId) -> Option<DocSource> {
        let span = scope.def_info.get(&id)?.name_span;
        self.at(id.file, span.0)
    }

    /// The syntax node a definition's name is in.
    fn node(&self, scope: &PackageScope, id: DefId) -> Option<SyntaxNode> {
        let span = scope.def_info.get(&id)?.name_span;
        let root = self.files.get(&id.file)?.root.as_ref()?;
        let range = TextRange::new(TextSize::from(span.0), TextSize::from(span.1));
        if range.end() > root.text_range().end() {
            return None;
        }
        match root.covering_element(range) {
            NodeOrToken::Node(node) => Some(node),
            NodeOrToken::Token(token) => token.parent(),
        }
    }

    /// The `#[cfg(..)]` attributes of a definition and of what it is written in.
    fn cfg(&self, scope: &PackageScope, id: DefId) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for node in self.node(scope, id).into_iter().flat_map(|n| n.ancestors()) {
            for attr in ast::attrs(&node).filter(|a| a.name().as_deref() == Some("cfg")) {
                let args = attr.args().unwrap_or_default();
                let text = args
                    .iter()
                    .map(|a| if a.key.is_empty() { format!("\"{}\"", a.value) } else { format!("{} = \"{}\"", a.key, a.value) })
                    .collect::<Vec<_>>()
                    .join(", ");
                if !text.is_empty() && !out.contains(&text) {
                    out.push(text);
                }
            }
        }
        out
    }

    /// The doc comment of the impl block a method is written in.
    fn impl_doc(&self, scope: &PackageScope, method: DefId) -> Option<String> {
        let block = self.node(scope, method)?.ancestors().find(|n| n.kind() == SyntaxKind::IMPL)?;
        ast::doc_comment(&block)
    }

    fn package(&self, scope: &'a PackageScope, library: String, doc: Option<String>, files: Vec<DocFile>) -> DocPackage {
        let in_tests = |file: FileId| scope.test_files.contains(&file);
        let mut items = Vec::new();
        // what is there for the tests is not part of the package
        for id in scope.types.values().filter(|id| !in_tests(id.file)) {
            if let Some(adt) = scope.adts.get(id).filter(|a| a.is_pub) {
                items.push(self.adt(scope, adt));
            }
        }
        for tr in scope.traits.values().filter(|t| t.is_pub && !in_tests(t.id.file)) {
            items.push(self.trait_item(scope, tr));
        }
        for (key, table) in &scope.prim_methods {
            if let Some(item) = self.prim(scope, key, table) {
                items.push(item);
            }
        }
        for id in scope.values.values().filter(|id| !in_tests(id.file)) {
            if let Some(sig) = scope.fns.get(id) {
                if sig.is_pub && sig.test.is_none() && sig.parent.is_none() && sig.prim_self.is_none() {
                    items.push(self.function(scope, sig, true));
                }
            } else if let Some(c) = scope.consts.get(id).filter(|c| c.is_pub) {
                let mut w = self.writer();
                w.text(&format!("pub const {}: ", c.name));
                w.ty(&c.ty, &[]);
                w.text(&format!(" = {}", c.value.display_text()));
                items.push(DocItem {
                    name: c.name.clone(),
                    kind: DocKind::Const,
                    signature: w.finish(),
                    doc: doc_of(scope, c.id),
                    source: self.source(scope, c.id),
                    cfg: self.cfg(scope, c.id),
                    ..DocItem::default()
                });
            } else if let Some(s) = scope.statics.get(id).filter(|s| s.is_pub) {
                let mut w = self.writer();
                if s.thread_local {
                    w.text("#[thread_local] ");
                }
                w.text(&format!("pub static {}: ", s.name));
                w.ty(&s.ty, &[]);
                items.push(DocItem {
                    name: s.name.clone(),
                    kind: DocKind::Static,
                    signature: w.finish(),
                    doc: doc_of(scope, s.id),
                    source: self.source(scope, s.id),
                    cfg: self.cfg(scope, s.id),
                    ..DocItem::default()
                });
            }
        }
        items.sort_by(|a, b| a.name.cmp(&b.name));
        DocPackage { path: scope.path.clone(), library, doc, files, items }
    }

    /// A function, or a method; `pub` is left out for the methods of a trait.
    fn function(&self, scope: &PackageScope, sig: &FnSig, public: bool) -> DocItem {
        let mut w = self.writer();
        if public {
            w.text("pub ");
        }
        w.sig(sig);
        DocItem {
            name: sig.name.clone(),
            kind: DocKind::Fn,
            signature: w.finish(),
            doc: doc_of(scope, sig.id),
            source: self.source(scope, sig.id),
            cfg: self.cfg(scope, sig.id),
            is_extern: sig.is_extern,
            provided: sig.trait_decl.is_some() && sig.has_body,
            ..DocItem::default()
        }
    }

    fn methods(&self, scope: &PackageScope, ids: impl Iterator<Item = DefId>) -> Vec<DocItem> {
        let mut sigs: Vec<&FnSig> = ids
            .filter_map(|id| self.env.fn_sig(id))
            .filter(|sig| sig.is_pub && sig.test.is_none() && !scope.test_files.contains(&sig.id.file))
            .collect();
        sigs.sort_by_key(|sig| self.env.def_order(sig.id));
        sigs.into_iter().map(|sig| self.function(scope, sig, true)).collect()
    }

    fn impls(&self, head: Option<HeadKey>) -> Vec<DocImpl> {
        head.and_then(|h| self.impls_for.get(&h)).into_iter().flatten().map(|imp| self.impl_of(imp)).collect()
    }

    fn adt(&self, scope: &PackageScope, adt: &AdtDef) -> DocItem {
        let mut w = self.writer();
        if adt.copy {
            w.text("#[copy]\n");
        }
        if adt.reflect {
            w.text("#[reflect]\n");
        }
        let mut fields = Vec::new();
        let mut variants = Vec::new();
        match &adt.kind {
            AdtKind::Struct(all) => {
                w.text(&format!("pub struct {}", adt.name));
                w.generics(&adt.generics);
                let shown: Vec<&FieldDef> = all.iter().filter(|f| f.is_pub).collect();
                if all.is_empty() {
                    w.text(";");
                } else if shown.is_empty() {
                    w.text(" { /* private fields */ }");
                } else {
                    w.text(" {\n");
                    for field in &shown {
                        w.text(&format!("    pub {}: ", field.name));
                        w.ty(&field.ty, &adt.generics);
                        w.text(",\n");
                    }
                    if shown.len() < all.len() {
                        w.text("    /* private fields */\n");
                    }
                    w.text("}");
                }
                fields = shown.iter().map(|f| self.field(f, &adt.generics)).collect();
            }
            AdtKind::Enum(all) => {
                w.text(&format!("pub enum {}", adt.name));
                w.generics(&adt.generics);
                w.text(" {\n");
                // A variant's number is shown where it is not the one counting gives it.
                let mut expected = 0;
                for variant in all {
                    w.text("    ");
                    self.variant(&mut w, variant, &adt.generics);
                    if variant.value != expected {
                        w.text(&format!(" = {}", variant.value));
                    }
                    expected = variant.value + 1;
                    w.text(",\n");
                }
                w.text("}");
                variants = all
                    .iter()
                    .map(|v| {
                        let mut w = self.writer();
                        self.variant(&mut w, v, &adt.generics);
                        let fields = match v.kind {
                            VariantKind::Record => v.fields.iter().map(|f| self.field(f, &adt.generics)).collect(),
                            VariantKind::Unit | VariantKind::Tuple => Vec::new(),
                        };
                        DocMember { name: v.name.clone(), signature: w.finish(), doc: v.doc.clone(), fields }
                    })
                    .collect();
            }
        }
        let methods = self.methods(scope, scope.methods.get(&adt.id).into_iter().flat_map(|table| table.values().copied()));
        DocItem {
            name: adt.name.clone(),
            kind: kind_of(adt),
            signature: w.finish(),
            doc: adt.doc.clone(),
            source: self.source(scope, adt.id),
            cfg: self.cfg(scope, adt.id),
            fields,
            variants,
            methods,
            impls: self.impls(Some(HeadKey::Adt(adt.id))),
            ..DocItem::default()
        }
    }

    fn trait_item(&self, scope: &PackageScope, tr: &TraitDef) -> DocItem {
        let mut w = self.writer();
        w.text(&format!("pub trait {}", tr.name));
        w.generics(tr.generics.get(1..).unwrap_or(&[]));
        for (i, sup) in tr.supertraits.iter().enumerate() {
            w.text(if i == 0 { ": " } else { " + " });
            w.trait_ref(sup, &tr.generics);
        }
        let sigs: Vec<&FnSig> = tr.method_order.iter().filter_map(|id| self.env.fn_sig(*id)).collect();
        if tr.assoc_types.is_empty() && sigs.is_empty() {
            w.text(" {}");
        } else {
            w.text(" {\n");
            for name in &tr.assoc_types {
                w.text(&format!("    type {name};\n"));
            }
            for sig in &sigs {
                w.text("    ");
                w.sig(sig);
                w.text(if sig.has_body { " { ... }\n" } else { ";\n" });
            }
            w.text("}");
        }
        DocItem {
            name: tr.name.clone(),
            kind: DocKind::Trait,
            signature: w.finish(),
            doc: tr.doc.clone(),
            source: self.source(scope, tr.id),
            cfg: self.cfg(scope, tr.id),
            methods: sigs.iter().map(|sig| self.function(scope, sig, false)).collect(),
            implementors: self.impls_of.get(&tr.id).into_iter().flatten().map(|imp| self.impl_of(imp)).collect(),
            ..DocItem::default()
        }
    }

    /// The page of a built-in type: the methods `core` gives it and the traits it
    /// implements. Without public methods it has none.
    fn prim(&self, scope: &PackageScope, key: &str, table: &BTreeMap<String, DefId>) -> Option<DocItem> {
        let methods = self.methods(scope, table.values().copied());
        if methods.is_empty() {
            return None;
        }
        let shown = match key {
            "[]" => "[T]",
            "[mut]" => "[mut T]",
            other => other,
        };
        let mut w = self.writer();
        w.text(shown);
        let doc = table.values().find_map(|id| self.impl_doc(scope, *id)).or_else(|| prim_summary(key));
        let head = match key {
            "[]" => Some(HeadKey::Slice),
            "[mut]" => None,
            other => Some(HeadKey::Prim(other.to_string())),
        };
        Some(DocItem {
            name: prim_page(key).to_string(),
            kind: DocKind::Prim,
            signature: w.finish(),
            doc,
            methods,
            impls: self.impls(head),
            ..DocItem::default()
        })
    }

    /// `impl<T: Display> Display for Vec<T>`, with the associated types it names.
    fn impl_of(&self, imp: &ImplDef) -> DocImpl {
        let mut w = self.writer();
        w.text("impl");
        let elsewhere = w.params_with_bounds(&imp.generics, &imp.bounds);
        w.text(" ");
        if imp.negative {
            w.text("!");
        }
        w.trait_ref(&imp.trait_ref, &imp.generics);
        w.text(" for ");
        w.ty(&imp.self_ty, &imp.generics);
        w.where_clause(&elsewhere, &imp.generics);
        if !imp.assoc_types.is_empty() {
            let tr = self.env.trait_def(imp.trait_ref.trait_id);
            w.text(" {\n");
            for (i, ty) in imp.assoc_types.iter().enumerate() {
                let name = tr.and_then(|t| t.assoc_types.get(i)).map_or("?", String::as_str);
                w.text(&format!("    type {name} = "));
                w.ty(ty, &imp.generics);
                w.text(";\n");
            }
            w.text("}");
        }
        DocImpl {
            signature: w.finish(),
            trait_link: self.links.of_def(imp.trait_ref.trait_id),
            ty_link: self.links.of_head(&imp.self_ty),
            negative: imp.negative,
            source: self.env.impl_span(imp.id).and_then(|span| self.at(imp.id.file, span.0)),
        }
    }

    fn field(&self, field: &FieldDef, generics: &[String]) -> DocMember {
        let mut w = self.writer();
        w.text(&format!("{}: ", field.name));
        w.ty(&field.ty, generics);
        DocMember { name: field.name.clone(), signature: w.finish(), doc: field.doc.clone(), fields: Vec::new() }
    }

    fn variant(&self, w: &mut Writer<'_>, variant: &VariantDef, generics: &[String]) {
        w.text(&variant.name);
        let (open, close) = match variant.kind {
            VariantKind::Unit => return,
            VariantKind::Tuple => ("(", ")"),
            VariantKind::Record => (" { ", " }"),
        };
        w.text(open);
        for (i, field) in variant.fields.iter().enumerate() {
            if i > 0 {
                w.text(", ");
            }
            if variant.kind == VariantKind::Record {
                w.text(&format!("{}: ", field.name));
            }
            w.ty(&field.ty, generics);
        }
        w.text(close);
    }
}

fn doc_of(scope: &PackageScope, id: DefId) -> Option<String> {
    scope.def_info.get(&id).and_then(|info| info.doc.clone())
}

/// The way from directory `from` to directory `to`, with `/` between the parts.
fn relative_dir(from: &Path, to: &Path) -> String {
    let from: Vec<Component<'_>> = from.components().collect();
    let to: Vec<Component<'_>> = to.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); from.len() - common];
    parts.extend(to[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if parts.is_empty() { ".".to_string() } else { parts.join("/") }
}

fn readme(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("README.md")).ok()
}

impl Session<'_> {
    /// Describe the packages `scope` names: the project's own (those of its `src/`), with
    /// those of its dependencies, the core library's, or all of them.
    pub(crate) fn docs(&mut self, scope_of_docs: DocScope) -> Docs {
        if scope_of_docs.wants("core/core.ebe") {
            self.require_all_core();
        }
        let packages = self.packages();
        let env = &*packages.env;
        let mut own: Vec<(&PackageScope, Vec<(FileId, String)>)> = Vec::new();
        for scope in env.scopes() {
            let mut files: Vec<(FileId, String)> = scope
                .files
                .iter()
                .filter(|id| !scope.test_files.contains(id))
                .filter_map(|id| Some((*id, self.logical_of(*id)?)))
                .collect();
            if files.iter().any(|(_, f)| scope_of_docs.wants(f)) {
                files.sort_by(|a, b| a.1.cmp(&b.1));
                own.push((scope, files));
            }
        }
        own.sort_by(|a, b| a.0.path.cmp(&b.0.path));

        let documented: BTreeSet<DefId> = own
            .iter()
            .flat_map(|(scope, _)| {
                let adts = scope.adts.values().filter(|adt| adt.is_pub).map(|adt| adt.id);
                let traits = scope.traits.values().filter(|tr| tr.is_pub).map(|tr| tr.id);
                adts.chain(traits).collect::<Vec<_>>()
            })
            .collect();
        let prims: BTreeSet<String> = own
            .iter()
            .flat_map(|(scope, _)| scope.prim_methods.iter())
            .filter(|(_, table)| table.values().filter_map(|id| env.fn_sig(*id)).any(|sig| sig.is_pub && sig.test.is_none()))
            .map(|(key, _)| prim_page(key).to_string())
            .collect();
        // the impls the described packages write, of traits that have a page or of others
        let mut impls_for: BTreeMap<HeadKey, Vec<&ImplDef>> = BTreeMap::new();
        let mut impls_of: BTreeMap<DefId, Vec<&ImplDef>> = BTreeMap::new();
        for (scope, _) in &own {
            for imp in scope.impls.values().filter(|imp| !scope.test_files.contains(&imp.id.file)) {
                let public = env.trait_def(imp.trait_ref.trait_id).is_some_and(|tr| tr.is_pub);
                if !public {
                    continue;
                }
                if let Some(head) = head_key(&imp.self_ty) {
                    impls_for.entry(head).or_default().push(imp);
                }
                impls_of.entry(imp.trait_ref.trait_id).or_default().push(imp);
            }
        }

        let mut files = BTreeMap::new();
        let mut file_docs: BTreeMap<FileId, (Option<String>, bool)> = BTreeMap::new();
        for (_, list) in &own {
            for (id, logical) in list {
                let text = self.text(logical).map(|(text, _)| text).unwrap_or_else(|| Arc::from(""));
                let parse = self.parse(logical);
                let doc = parse.as_ref().and_then(|p| p.parse.tree().module_doc());
                file_docs.insert(*id, (doc, is_generated(&text)));
                files.insert(*id, FileFacts::new(logical.clone(), &text, parse.map(|p| p.parse.syntax())));
            }
        }
        let builder = Builder { env, links: Links { env, documented, prims }, files, impls_for, impls_of };

        let project = self.ws.manifest.package.name.clone();
        let mut out = Vec::new();
        for (scope, list) in &own {
            // the package's own file is named after it; the project's root package after the project
            let named = scope.path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(&project);
            let is_named = |logical: &str| Path::new(logical).file_stem().is_some_and(|s| s == named);
            let overview = list.iter().find(|(_, f)| is_named(f)).map(|(id, _)| *id);
            let doc = match overview {
                Some(id) => file_docs.get(&id).and_then(|d| d.0.clone()),
                None => {
                    let texts: Vec<String> = list.iter().filter_map(|(id, _)| file_docs.get(id)?.0.clone()).collect();
                    (!texts.is_empty()).then(|| texts.join("\n\n"))
                }
            };
            let doc_files = list
                .iter()
                .map(|(id, logical)| {
                    let (text, generated) = file_docs.get(id).cloned().unwrap_or_default();
                    // without a file of its own, every file's comment is the package's
                    let doc = if overview.is_some() && overview != Some(*id) { text } else { None };
                    DocFile { path: logical.clone(), doc, generated }
                })
                .collect();
            let library = if is_core_package(&scope.path) { "core".to_string() } else { scope.owner.clone() };
            out.push(builder.package(scope, library, doc, doc_files));
        }

        let mut libraries = Vec::new();
        let used = |name: &str| out.iter().any(|p| p.library == name);
        let manifest = &self.ws.manifest;
        if used("") {
            libraries.push(DocLibrary {
                name: String::new(),
                version: manifest.package.version.clone(),
                description: manifest.package.description.clone(),
                dir: None,
                readme: readme(&self.engine.root),
                deps: manifest.dependencies.keys().cloned().collect(),
            });
        }
        if used("core") {
            libraries.push(DocLibrary { name: "core".to_string(), ..DocLibrary::default() });
        }
        let root = dunce::canonicalize(&self.engine.root).unwrap_or_else(|_| self.engine.root.clone());
        for dep in self.ws.deps.values().filter(|dep| used(&dep.name)) {
            libraries.push(DocLibrary {
                name: dep.name.clone(),
                version: dep.manifest.package.version.clone(),
                description: dep.manifest.package.description.clone(),
                dir: Some(relative_dir(&root, &dep.root)),
                readme: readme(&dep.root),
                deps: dep.manifest.dependencies.keys().cloned().collect(),
            });
        }

        let (name, version) = match scope_of_docs {
            DocScope::Core => ("core".to_string(), None),
            _ => (project, manifest.package.version.clone()),
        };
        Docs { name, version, libraries, packages: out }
    }
}

impl Engine {
    /// The documentation of the project's own packages.
    pub fn docs(&self, view: View) -> Docs {
        self.docs_of(view, DocScope::Project)
    }

    /// The documentation of the packages `scope` names.
    pub fn docs_of(&self, view: View, scope: DocScope) -> Docs {
        let mut s = self.session(view);
        let out = s.docs(scope);
        s.flush();
        out
    }
}
