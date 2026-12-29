//! `#[cfg(..)]`: whether an item, a field or a variant is part of the program.
//!
//! A predicate asks about the target (`os`, `family`, `arch`, and `unix` and `windows` for
//! the family) and about the features of the package's `ebe.toml` (`feature = "name"`), and
//! combines answers with `not(..)`, `any(..)` and `all(..)`. Several predicates side by
//! side must all hold: `#[cfg(os = "linux", arch = "x86_64")]`.
//!
//! `threads` holds where a program can start threads: every system, and the browser only in a
//! build with threads.
//!
//! Two more words name systems that share what is underneath: `apple` is macOS and iOS
//! (Darwin's C library, frameworks), `linux_like` is Linux, Android and the browser (the
//! Linux kernel's numbers and layouts). `os = "linux"` is Linux alone and the browser.

use std::collections::BTreeSet;

use ebe_syntax::ast::AstNode;
use ebe_syntax::{SyntaxKind, SyntaxToken, ast};
use serde::{Deserialize, Serialize};

use crate::item_tree::{target_arch, target_family, target_os};

/// The features of the package whose files are read: those its manifest declares and those
/// the build turned on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Features {
    pub enabled: BTreeSet<String>,
    pub declared: BTreeSet<String>,
}

impl Features {
    /// No features: a package whose manifest has no `[features]`.
    pub fn none() -> &'static Features {
        static NONE: std::sync::OnceLock<Features> = std::sync::OnceLock::new();
        NONE.get_or_init(Features::default)
    }
}

/// What a `#[cfg(..)]` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pred {
    Os(String),
    Family(String),
    Arch(String),
    Feature(String),
    /// `apple`: macOS or iOS.
    Apple,
    /// `linux_like`: Linux, Android or the browser.
    LinuxLike,
    /// `threads`: the program can start threads.
    Threads,
    Not(Box<Pred>),
    Any(Vec<Pred>),
    All(Vec<Pred>),
}

const OSES: &[&str] = &["macos", "linux", "windows", "ios", "android"];
const FAMILIES: &[&str] = &["unix", "windows"];
const ARCHES: &[&str] = &["aarch64", "x86_64", "wasm32"];

/// The text of a `#[cfg(..)]` between its parentheses, spaced as `ebe fmt` spaces it:
/// `not(feature = "editor")`.
pub fn text(attr: &ast::Attr) -> String {
    let toks = inner(attr).unwrap_or_default();
    let mut out = String::new();
    for t in &toks {
        match t.kind() {
            SyntaxKind::COMMA => out.push_str(", "),
            SyntaxKind::EQ => out.push_str(" = "),
            _ => out.push_str(t.text()),
        }
    }
    out
}

/// The tokens between the parentheses of the attribute.
fn inner(attr: &ast::Attr) -> Option<Vec<SyntaxToken>> {
    let toks: Vec<SyntaxToken> = attr
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .collect();
    let open = toks.iter().position(|t| t.kind() == SyntaxKind::L_PAREN)?;
    let close = toks.iter().rposition(|t| t.kind() == SyntaxKind::R_PAREN)?;
    (open < close).then(|| toks[open + 1..close].to_vec())
}

/// What a `#[cfg(..)]` attribute asks, or why it cannot be read. Unknown answers and
/// features the manifest does not declare are errors: a misspelt one would otherwise leave
/// code out without a word.
pub fn parse(attr: &ast::Attr, features: &Features) -> Result<Pred, String> {
    let toks = inner(attr).ok_or_else(|| usage().to_string())?;
    let mut p = PredParser { toks: &toks, pos: 0, features };
    let list = p.list()?;
    if p.pos < toks.len() {
        return Err(usage().to_string());
    }
    match list.len() {
        0 => Err(usage().to_string()),
        1 => Ok(list.into_iter().next().expect("one predicate")),
        _ => Ok(Pred::All(list)),
    }
}

fn usage() -> &'static str {
    "expected what to ask, as in `#[cfg(os = \"linux\")]`, `#[cfg(family = \"unix\")]`, \
     `#[cfg(arch = \"aarch64\")]`, `#[cfg(feature = \"name\")]`, `#[cfg(apple)]`, \
     `#[cfg(linux_like)]`, `#[cfg(threads)]`, combined with `not(..)`, `any(..)` and `all(..)`"
}

struct PredParser<'a> {
    toks: &'a [SyntaxToken],
    pos: usize,
    features: &'a Features,
}

impl PredParser<'_> {
    fn peek(&self, ahead: usize) -> Option<&SyntaxToken> {
        self.toks.get(self.pos + ahead)
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.peek(0).is_some_and(|t| t.kind() == kind)
    }

    /// Predicates separated by commas, up to a `)` or the end.
    fn list(&mut self) -> Result<Vec<Pred>, String> {
        let mut out = Vec::new();
        while self.pos < self.toks.len() && !self.at(SyntaxKind::R_PAREN) {
            out.push(self.pred()?);
            if self.at(SyntaxKind::COMMA) {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(out)
    }

    fn pred(&mut self) -> Result<Pred, String> {
        let Some(name) =
            self.peek(0).filter(|t| t.kind() == SyntaxKind::IDENT).map(|t| t.text().to_string())
        else {
            return Err(usage().to_string());
        };
        self.pos += 1;
        if self.at(SyntaxKind::L_PAREN) {
            self.pos += 1;
            let inner = self.list()?;
            if !self.at(SyntaxKind::R_PAREN) {
                return Err(usage().to_string());
            }
            self.pos += 1;
            return match name.as_str() {
                "not" => match <[Pred; 1]>::try_from(inner) {
                    Ok([one]) => Ok(Pred::Not(Box::new(one))),
                    Err(_) => Err("`not(..)` takes one predicate".to_string()),
                },
                "any" => Ok(Pred::Any(inner)),
                "all" => Ok(Pred::All(inner)),
                other => Err(format!(
                    "unknown `#[cfg]` combinator `{other}(..)`; the combinators are `not`, `any` and `all`"
                )),
            };
        }
        if self.at(SyntaxKind::EQ) {
            self.pos += 1;
            let value = self
                .peek(0)
                .filter(|t| t.kind() == SyntaxKind::STRING)
                .and_then(|t| ebe_syntax::unescape_string(t.text()).ok())
                .ok_or_else(|| {
                    format!("expected a string after `{name} =`, as in `{name} = \"..\"`")
                })?;
            self.pos += 1;
            let check = |allowed: &[&str]| {
                if allowed.contains(&value.as_str()) {
                    Ok(())
                } else {
                    let list =
                        allowed.iter().map(|a| format!("`\"{a}\"`")).collect::<Vec<_>>().join(", ");
                    Err(format!("unknown `{name}` `\"{value}\"`; it is one of {list}"))
                }
            };
            return match name.as_str() {
                "os" => check(OSES).map(|()| Pred::Os(value)),
                "family" => check(FAMILIES).map(|()| Pred::Family(value)),
                "arch" => check(ARCHES).map(|()| Pred::Arch(value)),
                "feature" => {
                    if self.features.declared.contains(&value) {
                        Ok(Pred::Feature(value))
                    } else if self.features.declared.is_empty() {
                        Err(format!(
                            "unknown feature `{value}`: this package's ebe.toml has no `[features]`; declare it \
                             there, as in `[features]` then `{value} = []`"
                        ))
                    } else {
                        let known = self.features.declared.iter().map(String::as_str);
                        Err(format!(
                            "unknown feature `{value}`: `[features]` of ebe.toml does not declare it{}",
                            crate::ty::did_you_mean(&value, known)
                        ))
                    }
                }
                other => Err(format!(
                    "unknown `#[cfg]` key `{other}`; the keys are `os`, `family`, `arch` and `feature`"
                )),
            };
        }
        match name.as_str() {
            "unix" | "windows" => Ok(Pred::Family(name)),
            "apple" => Ok(Pred::Apple),
            "linux_like" => Ok(Pred::LinuxLike),
            "threads" => Ok(Pred::Threads),
            "debug_assertions" => Err(
                "`debug_assertions` is not known before code is generated, so it cannot leave items out; \
                 inside a function, `if debug_assertions() { .. }` runs code in development builds only"
                    .to_string(),
            ),
            "test" => Err("tests live in `_test.ebe` files and `#[test]` functions, not behind `#[cfg(test)]`".to_string()),
            other => Err(format!("unknown `#[cfg]` predicate `{other}`; {}", usage())),
        }
    }
}

/// Whether the predicate holds for the target being built and the features turned on.
pub fn eval(pred: &Pred, features: &Features) -> bool {
    match pred {
        Pred::Os(os) => os == target_os(),
        Pred::Family(family) => family == target_family(),
        Pred::Arch(arch) => arch == target_arch(),
        Pred::Feature(name) => features.enabled.contains(name),
        Pred::Apple => crate::target::current().is_apple(),
        Pred::LinuxLike => crate::target::current().is_linux_like(),
        Pred::Threads => crate::target::current().has_threads(),
        Pred::Not(inner) => !eval(inner, features),
        Pred::Any(all) => all.iter().any(|p| eval(p, features)),
        Pred::All(all) => all.iter().all(|p| eval(p, features)),
    }
}

/// Whether a node is part of the program: every `#[cfg(..)]` on it holds. One that cannot
/// be read keeps the node, and is reported where the attributes are checked.
pub fn enabled(node: &ebe_syntax::SyntaxNode, features: &Features) -> bool {
    ast::attrs(node)
        .filter(|a| a.name().as_deref() == Some("cfg"))
        .all(|a| parse(&a, features).map_or(true, |pred| eval(&pred, features)))
}
