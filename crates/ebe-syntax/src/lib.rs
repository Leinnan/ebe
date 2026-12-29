//! Lexer, parser, lossless syntax tree and typed AST for the Ebe language.

pub mod ast;
mod encode;
mod kind;
mod lexer;
mod parser;

pub use rowan::{
    GreenNode, GreenNodeData, NodeOrToken, TextRange, TextSize, TokenAtOffset, WalkEvent,
};

pub use crate::ast::AstNode;
pub use crate::encode::{decode_green, encode_green};
pub use crate::kind::{EbeLanguage, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use crate::lexer::{BYTE_ORDER_MARK, Token, lex};

/// The error for a `let` condition that is joined to something else with `&&`, which the parser
/// finds where the `let` comes second and the checker where it comes first.
pub const LET_CHAIN: &str = "a `let` cannot be combined with `&&`; test the rest in a nested `if`, \
                             or use a `match` with a guard";

/// The same for `||`.
pub const LET_ALTERNATIVE: &str = "a `let` cannot be combined with `||`; use a `match`, or test each case \
                                   in an `if` of its own";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub range: TextRange,
    /// What is known of an error about a construct that Ebe does not have.
    pub foreign: Option<Box<Foreign>>,
}

/// A construct of another language, mostly Rust, that the parser recognized and passed over.
/// The tree holds what was to be written in its place as far as it can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Foreign {
    /// The replacements that write it in Ebe, when that is mechanical.
    pub edits: Vec<(TextRange, String)>,
    /// Parts of the checker's messages that would only follow from this error.
    pub hides: Vec<String>,
    /// Like `hides`, but only within the function or the item that the error is in.
    pub local: Vec<String>,
    /// The tree does not mean what was written, so the rest of the function cannot be
    /// checked.
    pub partial: bool,
}

/// Result of parsing one source file: an immutable green tree plus syntax errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parse {
    pub green: GreenNode,
    pub errors: Vec<SyntaxError>,
}

impl Parse {
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    pub fn tree(&self) -> ast::SourceFile {
        ast::SourceFile::cast(self.syntax()).expect("root is always a SOURCE_FILE")
    }

    /// Indented dump of the tree, used by tests and `ebe dump-cst`.
    pub fn debug_tree(&self) -> String {
        let mut out = String::new();
        let mut depth = 0usize;
        for event in self.syntax().preorder_with_tokens() {
            match event {
                WalkEvent::Enter(el) => {
                    let indent = "  ".repeat(depth);
                    match el {
                        NodeOrToken::Node(n) => {
                            out.push_str(&format!("{indent}{:?}@{:?}\n", n.kind(), n.text_range()));
                            depth += 1;
                        }
                        NodeOrToken::Token(t) => {
                            if t.kind() != SyntaxKind::WHITESPACE {
                                out.push_str(&format!("{indent}{:?} {:?}\n", t.kind(), t.text()));
                            }
                        }
                    }
                }
                WalkEvent::Leave(NodeOrToken::Node(_)) => depth -= 1,
                WalkEvent::Leave(_) => {}
            }
        }
        for e in &self.errors {
            out.push_str(&format!("error {:?}: {}\n", e.range, e.message));
        }
        out
    }
}

/// Whether there is a token of `kind` anywhere below `node`. It looks at the green tree,
/// which costs a small part of what walking the nodes does.
pub fn contains_token(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    fn go(node: &GreenNodeData, kind: rowan::SyntaxKind) -> bool {
        node.children().any(|child| match child {
            NodeOrToken::Node(node) => go(node, kind),
            NodeOrToken::Token(token) => token.kind() == kind,
        })
    }
    go(node.green(), kind.into())
}

pub fn parse(text: &str) -> Parse {
    let (green, errors) = parser::parse_source(text);
    Parse { green, errors }
}

/// Runs `f` with a thread-local `rowan::NodeCache` so repeated tokens and small green nodes are
/// interned across files. Resets periodically to keep long-lived daemon memory bounded.
pub(crate) fn with_node_cache<R>(f: impl FnOnce(&mut rowan::NodeCache) -> R) -> R {
    use std::cell::{Cell, RefCell};
    thread_local! {
        static CACHE: RefCell<rowan::NodeCache> = RefCell::new(rowan::NodeCache::default());
        static USES: Cell<usize> = const { Cell::new(0) };
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let n = USES.with(|u| {
            let next = u.get() + 1;
            if next >= 2048 {
                u.set(0);
                next
            } else {
                u.set(next);
                next
            }
        });
        if n >= 2048 {
            *cache = rowan::NodeCache::default();
        }
        f(&mut cache)
    })
}

/// Unescape the contents between quotes (no surrounding quotes) into bytes.
///
/// `\x80` to `\xff` are not characters. A C string takes them as raw bytes (`raw_bytes`);
/// anywhere else the result has to stay valid UTF-8 and they are an error.
pub fn unescape_bytes(inner: &str, raw_bytes: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            // Normalize CRLF line endings in multiline source literals to LF, so checking out a
            // file with Windows line endings does not change the string's value.
            continue;
        }
        if c != '\\' {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('r') => out.push(b'\r'),
            Some('t') => out.push(b'\t'),
            Some('0') => out.push(0),
            Some('\\') => out.push(b'\\'),
            Some('"') => out.push(b'"'),
            Some('\'') => out.push(b'\''),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                let byte = match u8::from_str_radix(&hex, 16) {
                    Ok(byte) if hex.len() == 2 => byte,
                    _ => return Err("`\\x` must be followed by two hexadecimal digits".into()),
                };
                if byte > 0x7f && !raw_bytes {
                    return Err(format!(
                        "`\\x{hex}` is not a valid character; only `\\x00` to `\\x7f` are allowed here"
                    ));
                }
                out.push(byte);
            }
            Some(other) => return Err(format!("unknown escape `\\{other}`")),
            None => return Err("unfinished escape at the end of the literal".into()),
        }
    }
    Ok(out)
}

/// Unescape the contents between quotes (no surrounding quotes).
pub fn unescape(inner: &str) -> Result<String, String> {
    let bytes = unescape_bytes(inner, false)?;
    Ok(String::from_utf8(bytes).expect("escapes below 0x80 keep the text valid UTF-8"))
}

/// The text between the quotes of a string literal token. Tolerates a missing closing quote.
fn string_body(token_text: &str) -> &str {
    let inner = token_text.strip_prefix('"').unwrap_or(token_text);
    inner.strip_suffix('"').unwrap_or(inner)
}

/// Unescape a string literal token including its quotes.
pub fn unescape_string(token_text: &str) -> Result<String, String> {
    unescape(string_body(token_text))
}

/// Unescape the quoted part of a C string literal token (without its `c` prefix).
pub fn unescape_c_string(token_text: &str) -> Result<Vec<u8>, String> {
    unescape_bytes(string_body(token_text), true)
}

#[cfg(test)]
mod tests;
