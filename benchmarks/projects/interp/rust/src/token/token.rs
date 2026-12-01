/// What a piece of source text is.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Int,
    Str,
    Name,
    Let,
    Fn,
    If,
    Else,
    While,
    Return,
    True,
    False,
    Nil,
    And,
    Or,
    Not,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Assign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Comma,
    Semicolon,
    End,
}

pub struct Token {
    pub kind: Kind,
    /// The source text of the token; for a string, its value with the escapes resolved.
    pub text: String,
    pub line: i32,
}

/// The keyword `text` spells, if it is one.
pub fn keyword(text: &str) -> Option<Kind> {
    if text == "let" {
        return Some(Kind::Let);
    }
    if text == "fn" {
        return Some(Kind::Fn);
    }
    if text == "if" {
        return Some(Kind::If);
    }
    if text == "else" {
        return Some(Kind::Else);
    }
    if text == "while" {
        return Some(Kind::While);
    }
    if text == "return" {
        return Some(Kind::Return);
    }
    if text == "true" {
        return Some(Kind::True);
    }
    if text == "false" {
        return Some(Kind::False);
    }
    if text == "nil" {
        return Some(Kind::Nil);
    }
    if text == "and" {
        return Some(Kind::And);
    }
    if text == "or" {
        return Some(Kind::Or);
    }
    if text == "not" {
        return Some(Kind::Not);
    }
    None
}

/// How a kind of token is called in a message.
pub fn name_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Int => "a number",
        Kind::Str => "a string",
        Kind::Name => "a name",
        Kind::Let => "`let`",
        Kind::Fn => "`fn`",
        Kind::If => "`if`",
        Kind::Else => "`else`",
        Kind::While => "`while`",
        Kind::Return => "`return`",
        Kind::True => "`true`",
        Kind::False => "`false`",
        Kind::Nil => "`nil`",
        Kind::And => "`and`",
        Kind::Or => "`or`",
        Kind::Not => "`not`",
        Kind::Plus => "`+`",
        Kind::Minus => "`-`",
        Kind::Star => "`*`",
        Kind::Slash => "`/`",
        Kind::Percent => "`%`",
        Kind::Assign => "`=`",
        Kind::Equal => "`==`",
        Kind::NotEqual => "`!=`",
        Kind::Less => "`<`",
        Kind::LessEqual => "`<=`",
        Kind::Greater => "`>`",
        Kind::GreaterEqual => "`>=`",
        Kind::LeftParen => "`(`",
        Kind::RightParen => "`)`",
        Kind::LeftBrace => "`{`",
        Kind::RightBrace => "`}`",
        Kind::LeftBracket => "`[`",
        Kind::RightBracket => "`]`",
        Kind::Comma => "`,`",
        Kind::Semicolon => "`;`",
        Kind::End => "the end of the program",
    }
}

/// How tightly a binary operator holds its operands; 0 for a token that is not one.
pub fn binding_power(kind: Kind) -> i32 {
    match kind {
        Kind::Or => 1,
        Kind::And => 2,
        Kind::Equal | Kind::NotEqual => 3,
        Kind::Less | Kind::LessEqual | Kind::Greater | Kind::GreaterEqual => 4,
        Kind::Plus | Kind::Minus => 5,
        Kind::Star | Kind::Slash | Kind::Percent => 6,
        _ => 0,
    }
}
