//! The levels of warnings: `[lints]` in `ebe.toml` and `#[allow(..)]`.
//!
//! They are applied to the diagnostics of a file after checking, so that nothing cached
//! depends on them: changing a level checks and builds nothing again.

use std::collections::BTreeMap;

use ebe_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, ast};
use serde::Deserialize;

use crate::{Code, FileDiagnostic, Severity, Span};

/// What `[lints]` does with a warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LintLevel {
    /// Not reported.
    Allow,
    /// Reported as a warning, as without `[lints]`.
    Warn,
    /// Reported as an error.
    Deny,
}

/// `#[allow]` of one warning, and the code it covers.
pub(crate) struct Allow {
    span: Span,
    code: Code,
}

/// What is wrong with the names in `[lints]`.
pub(crate) fn problems(levels: &BTreeMap<String, LintLevel>) -> impl Iterator<Item = String> {
    levels
        .keys()
        .filter_map(|name| Code::warning_named(name).err().map(|why| format!("`[lints]`: {why}")))
}

/// The `#[allow]` attributes of a file, adding to `errors` what is wrong in them.
pub(crate) fn allows(root: &SyntaxNode, errors: &mut Vec<FileDiagnostic>) -> Vec<Allow> {
    let mut out = Vec::new();
    for attr in root.descendants().filter_map(ast::Attr::cast) {
        if attr.name().as_deref() != Some("allow") {
            continue;
        }
        let Some(parent) = attr.syntax().parent() else { continue };
        let on = match parent.kind() {
            // one that is on nothing is a syntax error, and must not cover the file
            SyntaxKind::SOURCE_FILE | SyntaxKind::ERROR => continue,
            // on the value of a block, which stands beside its attributes
            SyntaxKind::BLOCK_EXPR => {
                match std::iter::successors(attr.syntax().next_sibling(), SyntaxNode::next_sibling)
                    .find(|node| node.kind() != SyntaxKind::ATTR)
                {
                    Some(value) => value,
                    None => continue,
                }
            }
            _ => parent,
        };
        let range = on.text_range();
        let span = (range.start().into(), range.end().into());
        out.extend(codes(attr.syntax(), errors).into_iter().map(|code| Allow { span, code }));
    }
    out
}

fn span_of(tokens: &[SyntaxToken]) -> Option<Span> {
    let (first, last) = (tokens.first()?, tokens.last()?);
    Some((first.text_range().start().into(), last.text_range().end().into()))
}

/// The codes `#[allow(a, b, reason = "..")]` names.
fn codes(attr: &SyntaxNode, errors: &mut Vec<FileDiagnostic>) -> Vec<Code> {
    let range = attr.text_range();
    let whole = (range.start().into(), range.end().into());
    let tokens: Vec<SyntaxToken> = attr
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .collect();
    // `#`, `[`, then the name (a node), then `( .. )` and `]`
    let inside = match tokens.as_slice() {
        [_, _, open, inside @ .., close, _]
            if open.kind() == SyntaxKind::L_PAREN && close.kind() == SyntaxKind::R_PAREN =>
        {
            inside
        }
        _ => &[],
    };
    let mut out = Vec::new();
    let mut named = false;
    for entry in inside.split(|t| t.kind() == SyntaxKind::COMMA) {
        let Some(span) = span_of(entry) else { continue };
        if entry[0].text() == "reason" {
            if !matches!(entry, [_, eq, text] if eq.kind() == SyntaxKind::EQ && text.kind() == SyntaxKind::STRING)
            {
                errors.push(FileDiagnostic::error(
                    span,
                    "`reason` takes a string: `reason = \"..\"`",
                ));
            }
            continue;
        }
        named = true;
        // words joined by `-`
        let is_code = entry.len() % 2 == 1
            && entry.iter().enumerate().all(|(i, t)| match i % 2 {
                0 => t.text().chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                _ => t.kind() == SyntaxKind::MINUS,
            });
        if !is_code {
            errors.push(FileDiagnostic::error(
                span,
                "expected a warning code, such as `unused-variable`",
            ));
            continue;
        }
        let name: String = entry.iter().map(SyntaxToken::text).collect();
        match Code::warning_named(&name) {
            Ok(code) if code.is_of_doc() => errors.push(FileDiagnostic::error(
                span,
                format!("`#[allow]` cannot cover `{name}`, which `ebe doc` reports: set it in `[lints]` of ebe.toml"),
            )),
            Ok(code) => out.push(code),
            Err(why) => errors.push(FileDiagnostic::error(span, why)),
        }
    }
    if !named {
        errors.push(FileDiagnostic::error(
            whole,
            "`#[allow]` names the warnings it covers: `#[allow(unused-variable)]`",
        ));
    }
    out
}

/// Sets the level of each warning: `#[allow]` around it first, then `[lints]`.
pub(crate) fn apply(
    diagnostics: &mut Vec<FileDiagnostic>,
    allows: &[Allow],
    levels: &BTreeMap<String, LintLevel>,
) {
    diagnostics.retain_mut(|d| {
        let Some(code) = d.code.filter(|_| d.severity == Severity::Warning) else { return true };
        if allows.iter().any(|a| a.code == code && a.span.0 <= d.span.0 && d.span.1 <= a.span.1) {
            return false;
        }
        match levels.get(code.as_str()) {
            Some(LintLevel::Allow) => return false,
            Some(LintLevel::Deny) => d.severity = Severity::Error,
            Some(LintLevel::Warn) | None => {}
        }
        true
    });
}
