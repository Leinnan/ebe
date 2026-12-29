//! Quick fixes: edits an editor offers for a diagnostic, from its code and data.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use ebe_engine::{FileDiagnostic, Session};
use ebe_inspect_model::layout::LayoutKind;
use ebe_sema::ty::{Code, Span};
use ebe_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, ast};

use crate::ide::{CompletionKind, is_ident_byte};

pub(crate) struct FixCx<'a, 'e>(pub &'a mut Session<'e>);

impl<'e> Deref for FixCx<'_, 'e> {
    type Target = Session<'e>;
    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl DerefMut for FixCx<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
    }
}

/// A fix: what an editor shows, and the edits it makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    /// Replacements of byte ranges, by file.
    pub edits: Vec<(PathBuf, Vec<(Span, String)>)>,
    /// The fix to choose without asking, when there is one.
    pub preferred: bool,
    /// The diagnostic it fixes, as the editor knows it: its range and message.
    pub diagnostic: Option<(Span, String)>,
    /// A command for the editor to run instead of edits: `ebe.fetch`.
    pub command: Option<String>,
    /// A change offered for what the cursor is on, and not for a diagnostic.
    pub refactor: bool,
}

pub struct ImportCompletion {
    pub name: String,
    pub path: String,
    pub kind: CompletionKind,
    pub replacement: Span,
    pub import: (Span, String),
}

impl Fix {
    fn edit(
        title: impl Into<String>,
        path: &Path,
        edits: Vec<(Span, String)>,
        d: &FileDiagnostic,
    ) -> Fix {
        Fix {
            title: title.into(),
            edits: vec![(path.to_path_buf(), edits)],
            preferred: false,
            diagnostic: Some((d.span, d.message.clone())),
            command: None,
            refactor: false,
        }
    }
}

/// The struct whose name `span` touches.
fn struct_named_at(root: &SyntaxNode, span: Span) -> Option<(ast::Struct, Span)> {
    let token = root.token_at_offset(span.0.into()).find(|t| t.kind() == SyntaxKind::IDENT)?;
    let name = token.parent().filter(|n| n.kind() == SyntaxKind::NAME)?;
    let item = ast::Struct::cast(name.parent()?)?;
    let range = name.text_range();
    let at = (u32::from(range.start()), u32::from(range.end()));
    touches(at, span).then_some((item, at))
}

/// Whether two byte ranges touch.
fn touches(a: Span, b: Span) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

/// The innermost node of `root` that holds `span`.
fn node_at(root: &SyntaxNode, span: Span) -> Option<SyntaxNode> {
    let range = ebe_syntax::TextRange::new(span.0.into(), span.1.into());
    let mut node = root.clone();
    loop {
        let child = node.children().find(|c| c.text_range().contains_range(range));
        match child {
            Some(c) => node = c,
            None => return Some(node),
        }
    }
}

/// Where a new `use` goes: after the last `use` at the top of the file, else after the
/// leading `//!` comments.
fn import_place(text: &str, root: &SyntaxNode) -> (u32, bool) {
    let last_use = root.children().filter(|n| n.kind() == SyntaxKind::USE).last();
    if let Some(node) = last_use {
        let mut at = u32::from(node.text_range().end());
        let mut next = node.next_sibling_or_token();
        while let Some(NodeOrToken::Token(token)) = next {
            match token.kind() {
                SyntaxKind::WHITESPACE => {
                    if let Some(newline) = token.text().find('\n') {
                        return (u32::from(token.text_range().start()) + newline as u32 + 1, false);
                    }
                }
                SyntaxKind::COMMENT => {}
                _ => break,
            }
            at = token.text_range().end().into();
            next = token.next_sibling_or_token();
        }
        return (at, false);
    }
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("//!") {
            at += line.len();
        } else {
            break;
        }
    }
    // a blank line after the inner doc comments, and before what follows
    (at as u32, at > 0)
}

fn import_edit(text: &str, root: &SyntaxNode, path: &str) -> (Span, String) {
    let (at, blank) = import_place(text, root);
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let leading =
        if blank || (at > 0 && !text[..at as usize].ends_with('\n')) { ending } else { "" };
    ((at, at), format!("{leading}use {path};{ending}"))
}

impl FixCx<'_, '_> {
    /// Putting the fields of the struct whose name `span` touches in the order that takes
    /// the fewest bytes: the fix for the warning about its padding when there is one, and
    /// offered without one whenever another order saves anything.
    ///
    /// The order of fields is also the order a struct prints and compares its fields in
    /// and the order they are dropped in, so this is never the fix to take without asking.
    /// It is not offered for a struct whose order is fixed (`#[keep_order]`, `#[reflect]`,
    /// `#[simd]`, shared with C).
    fn reorder_fields(
        &mut self,
        path: &Path,
        text: &str,
        root: &SyntaxNode,
        span: Span,
        diags: &[FileDiagnostic],
    ) -> Option<Fix> {
        let (item, name) = struct_named_at(root, span)?;
        let logical = self.queried(path)?;
        let layout = self.layout_at(&logical, name.0)?;
        if layout.kind != LayoutKind::Struct || layout.order_fixed.is_some() {
            return None;
        }
        let best = layout.best_order.as_ref()?;
        let edit = crate::reorder::reorder_fields(text, &item, &best.fields)?;
        let warning =
            diags.iter().find(|d| d.code == Some(Code::AvoidablePadding) && touches(d.span, name));
        Some(Fix {
            title: format!(
                "Reorder fields to save {} bytes ({} → {})",
                layout.size - best.size,
                layout.size,
                best.size
            ),
            edits: vec![(path.to_path_buf(), vec![edit])],
            preferred: false,
            diagnostic: warning.map(|d| (d.span, d.message.clone())),
            command: None,
            refactor: warning.is_none(),
        })
    }

    /// The fixes for the diagnostics of `path` that touch `span`, and the changes offered
    /// for what `span` is on.
    pub fn code_actions(&mut self, path: &Path, span: Span) -> Vec<Fix> {
        // Check only the requested file (or its manifest diagnostics) instead of warming
        // diagnostics across the entire workspace on every cursor move.
        let (diags, text, root) = if let Some(logical) = self.queried(path) {
            let mut diags = self.file_diagnostics(&logical);
            if let Some(mut manifest) = self.manifest_diagnostics().remove(path) {
                diags.append(&mut manifest);
            }
            let text = self.text(&logical).map(|(t, _)| t).unwrap_or_else(|| "".into());
            let root = self
                .parse(&logical)
                .map(|p| p.parse.syntax())
                .unwrap_or_else(|| ebe_syntax::parse(&text).syntax());
            (diags, text, root)
        } else {
            let Some(diags) = self.manifest_diagnostics().remove(path) else { return Vec::new() };
            let text: std::sync::Arc<str> = self.source(path).unwrap_or_else(|| "".into());
            let root = ebe_syntax::parse(&text).syntax();
            (diags, text, root)
        };
        let mut out = Vec::new();
        // a manifest has no text here, and a place in it is none in the tree
        if span.1 as usize <= text.len() {
            out.extend(self.reorder_fields(path, &text, &root, span, &diags));
        }
        for d in diags.iter().filter(|d| touches(d.span, span)) {
            if d.message.contains("run `ebe fetch`") {
                out.push(Fix {
                    title: "Fetch the git dependencies".to_string(),
                    edits: Vec::new(),
                    preferred: true,
                    diagnostic: Some((d.span, d.message.clone())),
                    command: Some("ebe.fetch".to_string()),
                    refactor: false,
                });
                continue;
            }
            let Some(code) = d.code else { continue };
            let data = d.data.as_deref().cloned().unwrap_or_default();
            let name = data.name.clone().unwrap_or_default();
            match code {
                Code::UnknownName | Code::NoMethod => {
                    let candidates = if code == Code::UnknownName {
                        self.importable(path, &name)
                    } else {
                        self.traits_with(path, &name)
                    };
                    let only = candidates.len() == 1;
                    for candidate in candidates {
                        let what = if code == Code::NoMethod { "the trait " } else { "" };
                        let mut fix = Fix::edit(
                            format!("Import {what}`{candidate}`"),
                            path,
                            vec![import_edit(&text, &root, &candidate)],
                            d,
                        );
                        fix.preferred = only;
                        out.push(fix);
                    }
                }
                Code::NotMut => {
                    if let Some(at) = data.span {
                        let mut fix = Fix::edit(
                            format!("Make `{name}` mutable"),
                            path,
                            vec![((at.0, at.0), "mut ".to_string())],
                            d,
                        );
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                Code::UnneededMut => {
                    if let Some(at) = data.span
                        && let Some(start) = mut_before(&text, at.0)
                    {
                        let mut fix = Fix::edit(
                            "Remove `mut`",
                            path,
                            vec![((start, at.0), String::new())],
                            d,
                        );
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                Code::UnusedVariable => {
                    if let Some(at) = data.span {
                        // a field pattern written short, `Point { x }`, keeps the field's name
                        let shorthand = node_at(&root, at).is_some_and(|node| {
                            node.ancestors().any(|a| a.kind() == SyntaxKind::RECORD_PAT_FIELD)
                                && !node
                                    .ancestors()
                                    .find(|a| a.kind() == SyntaxKind::RECORD_PAT_FIELD)
                                    .is_some_and(|f| f.text().to_string().contains(':'))
                        });
                        let edit = if shorthand {
                            (at, format!("{name}: _{name}"))
                        } else {
                            ((at.0, at.0), "_".to_string())
                        };
                        let mut fix = Fix::edit(format!("Name it `_{name}`"), path, vec![edit], d);
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                // offered only where nothing else writes the name, so that nothing breaks
                Code::DeadCode | Code::UnusedField | Code::UnusedVariant => {
                    if let Some(name) = &data.name
                        && !data.edits.is_empty()
                    {
                        let mut fix = Fix::edit(format!("Name it `_{name}`"), path, data.edits, d);
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                Code::UnusedImport => {
                    if let Some(at) = data.span
                        && let Some(edit) = remove_import(&text, &root, at)
                    {
                        let mut fix = Fix::edit("Remove the unused import", path, vec![edit], d);
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                Code::NonExhaustive => {
                    if let Some(at) = data.span
                        && let Some(edits) = missing_arms(&text, at, &data.items)
                    {
                        let mut fix = Fix::edit("Add the missing arms", path, edits, d);
                        fix.preferred = true;
                        out.push(fix);
                    }
                }
                Code::Foreign | Code::MismatchedTypes if !data.edits.is_empty() => {
                    let mut fix = Fix::edit("Write it as Ebe does", path, data.edits, d);
                    fix.preferred = true;
                    out.push(fix);
                }
                _ => {}
            }
        }
        out
    }

    /// The paths a `use` in `path` could bring `name` in by: public items of that name in
    /// other packages.
    fn importable(&mut self, path: &Path, name: &str) -> Vec<String> {
        self.require_all_core();
        self.import_candidates(path, name, true).into_iter().map(|(_, path, _)| path).collect()
    }

    fn import_candidates(
        &mut self,
        path: &Path,
        prefix: &str,
        exact: bool,
    ) -> Vec<(String, String, CompletionKind)> {
        let here = self.package_of(path);
        let logical = self.queried(path).unwrap_or_default();
        let env = self.packages().env.clone();
        let mut out = Vec::new();
        for scope in env.scopes() {
            // the project's root package is the program, which nothing imports
            if scope.path == here
                || scope.path.is_empty()
                || !exact && !self.project_can_import(&logical, scope)
            {
                continue;
            }
            for names in [&scope.types, &scope.values] {
                for (name, id) in names
                    .range(prefix.to_string()..)
                    .take_while(|(name, _)| name.starts_with(prefix))
                {
                    if exact && name != prefix {
                        break;
                    }
                    let kind = if let Some(adt) = env.adt(*id).filter(|a| a.is_pub) {
                        Some(match adt.kind {
                            ebe_sema::scope::AdtKind::Struct(_) => CompletionKind::Struct,
                            ebe_sema::scope::AdtKind::Enum(_) => CompletionKind::Enum,
                        })
                    } else if env.fn_sig(*id).is_some_and(|f| f.is_pub && f.self_ty.is_none()) {
                        Some(CompletionKind::Function)
                    } else if env.const_sig(*id).is_some_and(|c| c.is_pub) {
                        Some(CompletionKind::Constant)
                    } else if env.static_sig(*id).is_some_and(|s| s.is_pub) {
                        Some(CompletionKind::Variable)
                    } else if env.trait_def(*id).is_some_and(|t| t.is_pub) {
                        Some(CompletionKind::Trait)
                    } else if env.alias(*id).is_some_and(|a| a.is_pub) {
                        Some(CompletionKind::Struct)
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        out.push((
                            name.clone(),
                            format!("{}::{name}", import_path(&scope.path)),
                            kind,
                        ));
                    }
                }
            }
        }
        out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        out.dedup_by(|a, b| a.1 == b.1);
        out
    }

    pub fn import_completions(
        &mut self,
        path: &Path,
        offset: u32,
    ) -> Option<Vec<ImportCompletion>> {
        let logical = self.queried(path)?;
        if !logical.starts_with("src/") {
            return None;
        }
        let (text, _) = self.text(&logical)?;
        let before = text.get(..offset as usize)?;
        let start = before.bytes().rposition(|byte| !is_ident_byte(byte)).map_or(0, |i| i + 1);
        let prefix = &before[start..];
        if prefix.len() < 2 || before[..start].trim_end().ends_with(['.', ':']) {
            return None;
        }
        let root = self.parse(&logical)?.parse.syntax();
        let token = root.token_at_offset(offset.into()).left_biased()?;
        if token.kind() != SyntaxKind::IDENT
            || !token
                .parent()?
                .ancestors()
                .any(|node| matches!(node.kind(), SyntaxKind::PATH_EXPR | SyntaxKind::PATH_TYPE))
        {
            return None;
        }
        let range = token.text_range();
        Some(
            self.import_candidates(path, prefix, false)
                .into_iter()
                .map(|(name, path, kind)| {
                    let import = import_edit(&text, &root, &path);
                    ImportCompletion {
                        name,
                        path,
                        kind,
                        replacement: (range.start().into(), range.end().into()),
                        import,
                    }
                })
                .collect(),
        )
    }

    pub fn organize_imports(&mut self, path: &Path) -> Option<Vec<(Span, String)>> {
        let logical = self.queried(path)?;
        let (text, _) = self.text(&logical)?;
        let parsed = self.parse(&logical)?;
        if !parsed.parse.errors.is_empty() {
            return None;
        }
        let root = parsed.parse.syntax();
        let mut edits = Vec::new();
        let mut group = Vec::new();
        let errors = self.file_diagnostics(&logical);
        for node in root.children() {
            let range = node.text_range();
            let span = (range.start().into(), range.end().into());
            let eligible = node.kind() == SyntaxKind::USE
                && !node.descendants().any(|n| n.kind() == SyntaxKind::ATTR)
                && !node.descendants_with_tokens().any(|part| part.kind() == SyntaxKind::COMMENT)
                && !attached_import_comment(&node)
                && !errors.iter().any(|d| d.is_broken() && touches(d.span, span));
            if !eligible
                || group.last().is_some_and(|&((_, previous), _)| {
                    let gap: &str = &text[previous as usize..span.0 as usize];
                    !gap.trim().is_empty() || gap.bytes().filter(|&b| b == b'\n').count() > 1
                })
            {
                sort_import_group(&mut edits, &mut group);
            }
            if eligible {
                group.push((span, &text[span.0 as usize..span.1 as usize]));
            }
        }
        sort_import_group(&mut edits, &mut group);
        Some(edits)
    }

    /// The public traits of other packages with a method `name`, as paths to import.
    fn traits_with(&mut self, path: &Path, name: &str) -> Vec<String> {
        let here = self.package_of(path);
        self.require_all_core();
        let env = self.packages().env.clone();
        let mut out = Vec::new();
        for scope in env.scopes() {
            // the project's root package is the program, which nothing imports
            if scope.path == here || scope.path.is_empty() {
                continue;
            }
            for (trait_name, id) in &scope.types {
                if env.trait_def(*id).is_some_and(|t| t.is_pub && t.methods.contains_key(name)) {
                    out.push(format!("{}::{trait_name}", import_path(&scope.path)));
                }
            }
        }
        out.sort();
        out
    }

    /// The package a file is part of, as `Env` names packages: the project's own by their
    /// directory under `src` (the root package is ``), the others by their logical directory
    /// (`core/sync`, `geo`).
    fn package_of(&mut self, path: &Path) -> String {
        match self.queried(path) {
            Some(logical) => self.0.package_of(&logical),
            None => String::new(),
        }
    }
}

fn attached_import_comment(node: &SyntaxNode) -> bool {
    use ebe_syntax::NodeOrToken::Token;
    for (neighbor, before) in
        [(node.prev_sibling_or_token(), true), (node.next_sibling_or_token(), false)]
    {
        let mut lines = 0;
        let mut neighbor = neighbor;
        while let Some(Token(token)) = neighbor {
            if token.kind() == SyntaxKind::COMMENT {
                return true;
            }
            if token.kind() != SyntaxKind::WHITESPACE {
                break;
            }
            lines += token.text().bytes().filter(|&b| b == b'\n').count();
            if lines > usize::from(before) {
                break;
            }
            neighbor =
                if before { token.prev_sibling_or_token() } else { token.next_sibling_or_token() };
        }
    }
    false
}

fn sort_import_group(edits: &mut Vec<(Span, String)>, group: &mut Vec<(Span, &str)>) {
    let mut sorted: Vec<_> = group.iter().map(|&(_, original)| original).collect();
    sorted.sort_unstable();
    edits.extend(
        group
            .drain(..)
            .zip(sorted)
            .filter(|((_, original), sorted)| original != sorted)
            .map(|((span, _), sorted)| (span, sorted.to_string())),
    );
}

/// How a `use` names a package: `core/sync` is `core::sync`.
fn import_path(package: &str) -> String {
    package.replace('/', "::")
}

/// The start of the `mut ` just before `at`, if there is one.
fn mut_before(text: &str, at: u32) -> Option<u32> {
    let before = text[..at as usize].trim_end();
    let start = before.strip_suffix("mut")?;
    // a whole word
    if start.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(start.len() as u32)
}

/// The edit that removes the import at `at`: its whole `use` line when it is the only name
/// there, else the name and the comma beside it.
fn remove_import(text: &str, root: &SyntaxNode, at: Span) -> Option<(Span, String)> {
    let node = node_at(root, at)?;
    let item = node.ancestors().find(|n| n.kind() == SyntaxKind::USE)?;
    let range = item.text_range();
    let (start, end) = (u32::from(range.start()) as usize, u32::from(range.end()) as usize);
    let whole = &text[start..end];
    if !whole.contains('{') || whole.matches(',').count() == 0 {
        // the line with its line break
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
        let only_this =
            text[line_start..start].trim().is_empty() && text[end..line_end].trim().is_empty();
        return Some(if only_this {
            ((line_start as u32, line_end as u32), String::new())
        } else {
            ((start as u32, end as u32), String::new())
        });
    }
    // one name of a group: it and the comma after it, or the one before it at the end
    let tree = node.ancestors().find(|n| {
        n.kind() == SyntaxKind::USE_TREE
            && n.parent().is_some_and(|p| p.kind() == SyntaxKind::USE_TREE_LIST)
    })?;
    let r = tree.text_range();
    let (s, e) = (u32::from(r.start()) as usize, u32::from(r.end()) as usize);
    let after = &text[e..];
    let comma_after = after.trim_start().starts_with(',');
    if comma_after {
        let skip = after.find(',').unwrap() + 1;
        let spaces = after[skip..].len() - after[skip..].trim_start_matches(' ').len();
        return Some(((s as u32, (e + skip + spaces) as u32), String::new()));
    }
    let before = text[..s].trim_end();
    let comma = before.strip_suffix(',')?;
    Some(((comma.len() as u32, e as u32), String::new()))
}

/// Edits that add an arm `pattern => todo(),` for each of `patterns` before the `}` that ends
/// the `match` at `at`.
fn missing_arms(text: &str, at: Span, patterns: &[String]) -> Option<Vec<(Span, String)>> {
    let end = at.1 as usize;
    if end == 0 || text.as_bytes().get(end - 1) != Some(&b'}') {
        return None;
    }
    let close = end - 1;
    let line_start = text[..close].rfind('\n').map_or(0, |i| i + 1);
    let indent: String =
        text[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let arm_indent = format!("{indent}    ");
    let before = text[..close].trim_end();
    let mut edits = Vec::new();
    // the last arm needs a comma unless it is a block
    if !before.ends_with(',') && !before.ends_with('{') && !before.ends_with('}') {
        let at = before.len() as u32;
        edits.push(((at, at), ",".to_string()));
    }
    let mut arms = String::new();
    let on_own_line = text[line_start..close].trim().is_empty();
    if !on_own_line {
        arms.push('\n');
    }
    for p in patterns {
        arms.push_str(&format!("{arm_indent}{p} => todo(),\n"));
    }
    if !on_own_line {
        arms.push_str(&indent);
    }
    let insert = if on_own_line { line_start as u32 } else { close as u32 };
    edits.push(((insert, insert), arms));
    Some(edits)
}
