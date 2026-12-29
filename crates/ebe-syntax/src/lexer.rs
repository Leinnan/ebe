//! Hand-written lexer. Produces every byte of the input as a token (lossless).

use crate::kind::SyntaxKind::{self, *};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: u32,
}

/// The byte order mark, which a UTF-8 file may start with.
pub const BYTE_ORDER_MARK: char = '\u{feff}';

pub fn lex(text: &str) -> Vec<Token> {
    let mut lexer = Lexer { bytes: text.as_bytes(), text, pos: 0, after_dot: false };
    let mut tokens = Vec::with_capacity(text.len() / 4 + 8);
    // The byte order mark (U+FEFF) that some editors, on Windows mostly, start a UTF-8 file
    // with is white space before the first token: it stays in the tree, where every offset
    // is one of the file, and is no part of the program. Read as a token of its own it was
    // "expected an item" at a first line that looked right, the mark being invisible.
    if text.starts_with(BYTE_ORDER_MARK) {
        lexer.pos = BYTE_ORDER_MARK.len_utf8();
        tokens.push(Token { kind: WHITESPACE, len: lexer.pos as u32 });
    }
    while lexer.pos < lexer.bytes.len() {
        let start = lexer.pos;
        let kind = lexer.next_kind();
        debug_assert!(lexer.pos > start, "lexer must make progress");
        if !kind.is_trivia() {
            lexer.after_dot = kind == DOT;
        }
        tokens.push(Token { kind, len: (lexer.pos - start) as u32 });
    }
    tokens
}

struct Lexer<'a> {
    bytes: &'a [u8],
    text: &'a str,
    pos: usize,
    /// The previous token was a `.`: a number here is a tuple field, so `pair.0.1` is two
    /// fields and not the float `0.1`.
    after_dot: bool,
}

impl Lexer<'_> {
    fn peek(&self, n: usize) -> u8 {
        self.bytes.get(self.pos + n).copied().unwrap_or(0)
    }

    fn eat_while(&mut self, f: impl Fn(u8) -> bool) {
        while self.pos < self.bytes.len() && f(self.bytes[self.pos]) {
            self.pos += 1;
        }
    }

    fn next_kind(&mut self) -> SyntaxKind {
        let c = self.peek(0);
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => {
                self.eat_while(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'));
                WHITESPACE
            }
            b'/' if self.peek(1) == b'/' => {
                while self.pos < self.bytes.len()
                    && self.peek(0) != b'\n'
                    && !(self.peek(0) == b'\r' && self.peek(1) == b'\n')
                {
                    self.pos += 1;
                }
                COMMENT
            }
            b'/' if self.peek(1) == b'*' => {
                self.pos += 2;
                let mut depth = 1;
                while self.pos < self.bytes.len() && depth > 0 {
                    if self.peek(0) == b'/' && self.peek(1) == b'*' {
                        depth += 1;
                        self.pos += 2;
                    } else if self.peek(0) == b'*' && self.peek(1) == b'/' {
                        depth -= 1;
                        self.pos += 2;
                    } else {
                        self.pos += 1;
                    }
                }
                COMMENT
            }
            b'c' if self.peek(1) == b'"' => {
                self.pos += 1;
                self.string();
                CSTRING
            }
            // `r"..."`, `b"..."` and their like are no part of the language: each is one token
            // that the parser reports
            b'r' | b'b' if self.foreign_string() => ERROR_TOKEN,
            // `r#name`, a name that the parser reports
            b'r' if self.peek(1) == b'#'
                && (self.peek(2).is_ascii_alphabetic() || self.peek(2) == b'_') =>
            {
                self.pos += 2;
                self.eat_while(|c| c.is_ascii_alphanumeric() || c == b'_');
                IDENT
            }
            b'b' if self.peek(1) == b'\'' => {
                self.pos += 1;
                self.char_lit();
                BYTE
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = self.pos;
                self.eat_while(|c| c.is_ascii_alphanumeric() || c == b'_');
                let word = &self.text[start..self.pos];
                if word == "_" {
                    UNDERSCORE
                } else {
                    SyntaxKind::from_keyword(word).unwrap_or(IDENT)
                }
            }
            b'0'..=b'9' => self.number(),
            b'"' => {
                self.string();
                STRING
            }
            // `'outer`, the label of a loop, when no `'` closes it as a character
            b'\''
                if (self.peek(1).is_ascii_alphabetic() || self.peek(1) == b'_') && {
                    let mut end = self.pos + 1;
                    while end < self.bytes.len()
                        && (self.bytes[end].is_ascii_alphanumeric() || self.bytes[end] == b'_')
                    {
                        end += 1;
                    }
                    self.bytes.get(end) != Some(&b'\'')
                } =>
            {
                self.pos += 1;
                self.eat_while(|c| c.is_ascii_alphanumeric() || c == b'_');
                LABEL
            }
            b'\'' => {
                self.char_lit();
                CHAR
            }
            _ => self.punct(),
        }
    }

    /// Take a raw or byte string, if one starts here.
    fn foreign_string(&mut self) -> bool {
        let mut n = 0;
        let mut raw = false;
        if self.peek(n) == b'b' {
            n += 1;
        }
        if self.peek(n) == b'r' {
            raw = true;
            n += 1;
        }
        let mut hashes = 0;
        while raw && self.peek(n) == b'#' {
            n += 1;
            hashes += 1;
        }
        if self.peek(n) != b'"' {
            return false;
        }
        self.pos += n;
        if !raw {
            self.string();
            return true;
        }
        // to the quote that as many `#` follow, with no escapes
        self.pos += 1;
        while self.pos < self.bytes.len() {
            self.pos += 1;
            if self.bytes[self.pos - 1] == b'"' && (0..hashes).all(|i| self.peek(i) == b'#') {
                self.pos += hashes;
                break;
            }
        }
        true
    }

    fn number(&mut self) -> SyntaxKind {
        if self.after_dot {
            self.eat_while(|c| c.is_ascii_digit());
            return INT;
        }
        let mut kind = INT;
        if self.peek(0) == b'0' && matches!(self.peek(1), b'x' | b'b' | b'o') {
            self.pos += 2;
            self.eat_while(|c| c.is_ascii_hexdigit() || c == b'_');
        } else {
            self.eat_while(|c| c.is_ascii_digit() || c == b'_');
            if self.peek(0) == b'.' && self.peek(1).is_ascii_digit() {
                kind = FLOAT;
                self.pos += 1;
                self.eat_while(|c| c.is_ascii_digit() || c == b'_');
            }
            if matches!(self.peek(0), b'e' | b'E')
                && (self.peek(1).is_ascii_digit()
                    || (matches!(self.peek(1), b'+' | b'-') && self.peek(2).is_ascii_digit()))
            {
                kind = FLOAT;
                self.pos += 2;
                self.eat_while(|c| c.is_ascii_digit());
            }
        }
        // type suffix such as `u8`, `i64`, `f32`
        if self.peek(0).is_ascii_alphabetic() {
            let start = self.pos;
            self.eat_while(|c| c.is_ascii_alphanumeric());
            if matches!(&self.text[start..self.pos], "f32" | "f64") {
                kind = FLOAT;
            }
        }
        kind
    }

    fn string(&mut self) {
        self.pos += 1; // opening quote
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => self.pos = (self.pos + 2).min(self.bytes.len()),
                b'"' => {
                    self.pos += 1;
                    return;
                }
                _ => self.pos += 1,
            }
        }
    }

    fn char_lit(&mut self) {
        self.pos += 1; // opening quote
        let mut seen = 0;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() {
                        let ch_len = self.text[self.pos..].chars().next().map_or(1, char::len_utf8);
                        self.pos += ch_len;
                    }
                    seen += 1;
                }
                b'\'' => {
                    self.pos += 1;
                    return;
                }
                b'\n' => return,
                // An unterminated quote after a few characters is an error token, stop early
                // so that one stray `'` does not swallow the rest of the line.
                _ if seen > 8 => return,
                _ => {
                    // advance by a full UTF-8 character
                    let ch_len = self.text[self.pos..].chars().next().map_or(1, char::len_utf8);
                    self.pos += ch_len;
                    seen += 1;
                }
            }
        }
    }

    fn punct(&mut self) -> SyntaxKind {
        let (a, b, c) = (self.peek(0), self.peek(1), self.peek(2));
        let (kind, len) = match (a, b, c) {
            (b'.', b'.', b'=') => (DOT2EQ, 3),
            (b'<', b'<', b'=') => (SHLEQ, 3),
            (b':', b':', _) => (COLON2, 2),
            (b'.', b'.', _) => (DOT2, 2),
            (b'-', b'>', _) => (ARROW, 2),
            (b'=', b'>', _) => (FAT_ARROW, 2),
            (b'=', b'=', _) => (EQ2, 2),
            (b'!', b'=', _) => (NEQ, 2),
            (b'<', b'=', _) => (LE, 2),
            (b'<', b'<', _) => (SHL, 2),
            (b'&', b'&', _) => (AMP2, 2),
            (b'|', b'|', _) => (PIPE2, 2),
            (b'+', b'=', _) => (PLUSEQ, 2),
            (b'-', b'=', _) => (MINUSEQ, 2),
            (b'*', b'=', _) => (STAREQ, 2),
            (b'/', b'=', _) => (SLASHEQ, 2),
            (b'%', b'=', _) => (PERCENTEQ, 2),
            (b'&', b'=', _) => (AMPEQ, 2),
            (b'|', b'=', _) => (PIPEEQ, 2),
            (b'^', b'=', _) => (CARETEQ, 2),
            (b'(', ..) => (L_PAREN, 1),
            (b')', ..) => (R_PAREN, 1),
            (b'{', ..) => (L_BRACE, 1),
            (b'}', ..) => (R_BRACE, 1),
            (b'[', ..) => (L_BRACK, 1),
            (b']', ..) => (R_BRACK, 1),
            (b',', ..) => (COMMA, 1),
            (b';', ..) => (SEMI, 1),
            (b':', ..) => (COLON, 1),
            (b'.', ..) => (DOT, 1),
            (b'=', ..) => (EQ, 1),
            (b'<', ..) => (LT, 1),
            (b'>', ..) => (GT, 1),
            (b'+', ..) => (PLUS, 1),
            (b'-', ..) => (MINUS, 1),
            (b'*', ..) => (STAR, 1),
            (b'/', ..) => (SLASH, 1),
            (b'%', ..) => (PERCENT, 1),
            (b'&', ..) => (AMP, 1),
            (b'|', ..) => (PIPE, 1),
            (b'^', ..) => (CARET, 1),
            (b'!', ..) => (BANG, 1),
            (b'?', ..) => (QUESTION, 1),
            (b'#', ..) => (HASH, 1),
            _ => {
                let ch_len = self.text[self.pos..].chars().next().map_or(1, char::len_utf8);
                (ERROR_TOKEN, ch_len)
            }
        };
        self.pos += len;
        kind
    }
}
