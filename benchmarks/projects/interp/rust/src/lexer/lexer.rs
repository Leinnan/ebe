use std::mem::replace;
use crate::diag::Error;
use crate::token::{Kind, Token, keyword};

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: i32,
    tokens: Vec<Token>,
}

fn is_digit(b: u8) -> bool {
    b >= 48 && b <= 57
}

fn is_name_start(b: u8) -> bool {
    (b >= 97 && b <= 122) || (b >= 65 && b <= 90) || b == 95
}

fn is_name_part(b: u8) -> bool {
    is_name_start(b) || is_digit(b)
}

impl Lexer<'_> {
    fn peek(&self) -> u8 {
        if self.pos < self.bytes.len() { self.bytes[self.pos] } else { 0 }
    }

    fn peek_next(&self) -> u8 {
        if self.pos + 1 < self.bytes.len() { self.bytes[self.pos + 1] } else { 0 }
    }

    fn fail(&self, message: String) -> Error {
        Error::new("lex", self.line, message)
    }

    fn push(&mut self, kind: Kind, start: usize) {
        let text = self.source[start..self.pos].to_string();
        self.tokens.push(Token { kind: kind, text: text, line: self.line });
    }

    /// Skip spaces, line ends and `#` comments.
    fn skip_blank(&mut self) {
        loop {
            let b = self.peek();
            if b == 10 {
                self.line += 1;
                self.pos += 1;
            } else if b == 32 || b == 9 || b == 13 {
                self.pos += 1;
            } else if b == 35 {
                while self.peek() != 10 && self.peek() != 0 {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn number(&mut self) {
        let start = self.pos;
        while is_digit(self.peek()) {
            self.pos += 1;
        }
        self.push(Kind::Int, start);
    }

    fn name(&mut self) {
        let start = self.pos;
        while is_name_part(self.peek()) {
            self.pos += 1;
        }
        let kind = match keyword(&self.source[start..self.pos]) {
            Some(kind) => kind,
            None => Kind::Name,
        };
        self.push(kind, start);
    }

    fn string(&mut self) -> Result<(), Error> {
        self.pos += 1;
        let mut text = String::new();
        loop {
            let b = self.peek();
            if b == 0 || b == 10 {
                return Err(self.fail(String::from("the string does not end on its line")));
            }
            self.pos += 1;
            if b == 34 {
                break;
            }
            if b == 92 {
                let escaped = self.peek();
                self.pos += 1;
                match escaped as char {
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    '"' => text.push('"'),
                    '\\' => text.push('\\'),
                    _ => return Err(self.fail(format!("unknown escape `\\{}`", escaped as char))),
                }
            } else {
                text.push(b as char);
            }
        }
        self.tokens.push(Token { kind: Kind::Str, text: text, line: self.line });
        Ok(())
    }

    /// One or two characters of punctuation.
    fn symbol(&mut self) -> Result<(), Error> {
        let start = self.pos;
        let first = self.peek() as char;
        let followed_by_equal = self.peek_next() == 61;
        self.pos += 1;
        let kind = match first {
            '+' => Kind::Plus,
            '-' => Kind::Minus,
            '*' => Kind::Star,
            '/' => Kind::Slash,
            '%' => Kind::Percent,
            '(' => Kind::LeftParen,
            ')' => Kind::RightParen,
            '{' => Kind::LeftBrace,
            '}' => Kind::RightBrace,
            '[' => Kind::LeftBracket,
            ']' => Kind::RightBracket,
            ',' => Kind::Comma,
            ';' => Kind::Semicolon,
            '=' | '!' | '<' | '>' => {
                if followed_by_equal {
                    self.pos += 1;
                }
                match first {
                    '=' => if followed_by_equal { Kind::Equal } else { Kind::Assign },
                    '<' => if followed_by_equal { Kind::LessEqual } else { Kind::Less },
                    '>' => if followed_by_equal { Kind::GreaterEqual } else { Kind::Greater },
                    _ => {
                        if !followed_by_equal {
                            return Err(self.fail(String::from("`!` must be followed by `=`")));
                        }
                        Kind::NotEqual
                    }
                }
            }
            _ => return Err(self.fail(format!("unexpected character `{}`", first))),
        };
        self.push(kind, start);
        Ok(())
    }

    fn run(&mut self) -> Result<(), Error> {
        loop {
            self.skip_blank();
            let b = self.peek();
            if b == 0 {
                break;
            }
            if is_digit(b) {
                self.number();
            } else if is_name_start(b) {
                self.name();
            } else if b == 34 {
                self.string()?;
            } else {
                self.symbol()?;
            }
        }
        let end = self.pos;
        self.push(Kind::End, end);
        Ok(())
    }
}

/// Split a program into tokens, the last of which is `Kind::End`.
pub fn tokenize(source: &str) -> Result<Vec<Token>, Error> {
    let mut lexer = Lexer { source: source, bytes: source.as_bytes(), pos: 0, line: 1, tokens: Vec::new() };
    lexer.run()?;
    Ok(replace(&mut lexer.tokens, Vec::new()))
}
