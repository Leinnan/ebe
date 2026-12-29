//! Syntax kinds for tokens and nodes of the lossless syntax tree.

macro_rules! kinds {
    ($($name:ident),* $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum SyntaxKind { $($name),* }

        const ALL_KINDS: &[SyntaxKind] = &[$(SyntaxKind::$name),*];
    };
}

kinds! {
    // trivia
    WHITESPACE, COMMENT,
    // literals and names
    IDENT, INT, FLOAT, STRING, CSTRING, CHAR, BYTE, LABEL,
    // punctuation
    L_PAREN, R_PAREN, L_BRACE, R_BRACE, L_BRACK, R_BRACK,
    COMMA, SEMI, COLON, COLON2, DOT, DOT2, DOT2EQ, ARROW, FAT_ARROW,
    EQ, EQ2, NEQ, LT, GT, LE, GE,
    PLUS, MINUS, STAR, SLASH, PERCENT, AMP, PIPE, CARET, BANG, AMP2, PIPE2, SHL,
    PLUSEQ, MINUSEQ, STAREQ, SLASHEQ, PERCENTEQ, AMPEQ, PIPEEQ, CARETEQ, SHLEQ,
    QUESTION, HASH, UNDERSCORE,
    // keywords
    FN_KW, LET_KW, MUT_KW, STRUCT_KW, ENUM_KW, IMPL_KW, CONST_KW, USE_KW, PUB_KW,
    EXTERN_KW, UNCHECKED_KW, IF_KW, ELSE_KW, MATCH_KW, WHILE_KW, LOOP_KW, FOR_KW,
    IN_KW, RETURN_KW, BREAK_KW, CONTINUE_KW, DEFER_KW, AS_KW, TRUE_KW, FALSE_KW,
    TRAIT_KW, DYN_KW, WHERE_KW, STATIC_KW, ASYNC_KW, AWAIT_KW, SELF_KW, SELF_TYPE_KW,
    // special tokens
    ERROR_TOKEN, EOF,

    // nodes: items
    SOURCE_FILE, FN, PARAM_LIST, PARAM, SELF_PARAM, VARIADIC_PARAM, RET_TYPE, GENERIC_PARAMS,
    GENERIC_PARAM, GENERIC_ARGS, STRUCT, FIELD_LIST, FIELD, ENUM, VARIANT_LIST, VARIANT,
    TUPLE_FIELD_LIST, TUPLE_FIELD, IMPL, CONST, STATIC, USE, USE_TREE, USE_TREE_LIST,
    EXTERN_BLOCK, ATTR, VISIBILITY, NAME, NAME_REF, PATH, PATH_SEGMENT,
    TRAIT, ASSOC_TYPE, TRAIT_REF, TYPE_BOUND_LIST, TYPE_BOUND, WHERE_CLAUSE, WHERE_PRED,
    ASSOC_TYPE_ARG, TYPE_ALIAS,
    // nodes: schemas and OpenAPI contracts
    SCHEMA_NEWTYPE, SCHEMA_WHERE, SCHEMA_CONSTRAINT, SCHEMA_TAG_CLAUSE,
    API_DECL, API_INFO, API_INFO_FIELD, API_SECURITY, API_ROUTE, API_PARAM_LIST, API_PARAM,
    API_RESPONSE_LIST, API_RESPONSE, OPENAPI_IMPORT,
    // nodes: types
    PATH_TYPE, REF_TYPE, PTR_TYPE, ARRAY_TYPE, SLICE_TYPE, FN_PTR_TYPE, UNIT_TYPE, NEVER_TYPE, INFER_TYPE,
    TUPLE_TYPE, CLOSURE_TYPE, DYN_TYPE, IMPL_TYPE,
    // nodes: statements
    LET_STMT, EXPR_STMT, DEFER_STMT,
    // nodes: expressions
    LITERAL, PATH_EXPR, STRUCT_EXPR, STRUCT_EXPR_FIELD_LIST, STRUCT_EXPR_FIELD, BLOCK_EXPR,
    UNCHECKED_EXPR, CONST_BLOCK_EXPR, IF_EXPR, LET_COND, MATCH_EXPR, MATCH_ARM_LIST, MATCH_ARM, WHILE_EXPR,
    LOOP_EXPR, FOR_EXPR, RETURN_EXPR, BREAK_EXPR, CONTINUE_EXPR, PREFIX_EXPR, BIN_EXPR,
    CALL_EXPR, ARG_LIST, METHOD_CALL_EXPR, FIELD_EXPR, INDEX_EXPR, CAST_EXPR, TRY_EXPR,
    REF_EXPR, PAREN_EXPR, UNIT_EXPR, ARRAY_EXPR, RANGE_EXPR, MATCH_GUARD, TUPLE_EXPR,
    CLOSURE_EXPR, CLOSURE_PARAM, STRUCT_EXPR_BASE,
    // nodes: patterns
    WILDCARD_PAT, LITERAL_PAT, IDENT_PAT, PATH_PAT, TUPLE_STRUCT_PAT, RECORD_PAT,
    RECORD_PAT_FIELD, REST_PAT, OR_PAT, RANGE_PAT, TUPLE_PAT,
    // error node
    ERROR,
}

use SyntaxKind::*;

impl SyntaxKind {
    pub fn from_u16(raw: u16) -> SyntaxKind {
        ALL_KINDS.get(raw as usize).copied().unwrap_or(ERROR)
    }

    pub fn is_trivia(self) -> bool {
        matches!(self, WHITESPACE | COMMENT)
    }

    pub fn is_keyword(self) -> bool {
        (self as u16) >= (FN_KW as u16) && (self as u16) <= (SELF_TYPE_KW as u16)
    }

    pub fn is_literal(self) -> bool {
        matches!(self, INT | FLOAT | STRING | CSTRING | CHAR | BYTE | TRUE_KW | FALSE_KW)
    }

    pub fn from_keyword(text: &str) -> Option<SyntaxKind> {
        Some(match text {
            "fn" => FN_KW,
            "let" => LET_KW,
            "mut" => MUT_KW,
            "struct" => STRUCT_KW,
            "enum" => ENUM_KW,
            "impl" => IMPL_KW,
            "const" => CONST_KW,
            "static" => STATIC_KW,
            // not used yet: kept for functions that wait without holding a thread
            "async" => ASYNC_KW,
            "await" => AWAIT_KW,
            "use" => USE_KW,
            "pub" => PUB_KW,
            "extern" => EXTERN_KW,
            "unchecked" => UNCHECKED_KW,
            "if" => IF_KW,
            "else" => ELSE_KW,
            "match" => MATCH_KW,
            "while" => WHILE_KW,
            "loop" => LOOP_KW,
            "for" => FOR_KW,
            "in" => IN_KW,
            "return" => RETURN_KW,
            "break" => BREAK_KW,
            "continue" => CONTINUE_KW,
            "defer" => DEFER_KW,
            "as" => AS_KW,
            "true" => TRUE_KW,
            "false" => FALSE_KW,
            "trait" => TRAIT_KW,
            "dyn" => DYN_KW,
            "where" => WHERE_KW,
            "self" => SELF_KW,
            "Self" => SELF_TYPE_KW,
            _ => return None,
        })
    }

    /// Human readable description used in "expected ..." messages.
    pub fn describe(self) -> &'static str {
        match self {
            IDENT => "identifier",
            LABEL => "label",
            INT => "integer literal",
            FLOAT => "float literal",
            STRING => "string literal",
            L_PAREN => "`(`",
            R_PAREN => "`)`",
            L_BRACE => "`{`",
            R_BRACE => "`}`",
            L_BRACK => "`[`",
            R_BRACK => "`]`",
            COMMA => "`,`",
            SEMI => "`;`",
            COLON => "`:`",
            COLON2 => "`::`",
            DOT => "`.`",
            ARROW => "`->`",
            FAT_ARROW => "`=>`",
            EQ => "`=`",
            LT => "`<`",
            GT => "`>`",
            IN_KW => "`in`",
            FN_KW => "`fn`",
            EOF => "end of file",
            _ => "token",
        }
    }
}

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        rowan::SyntaxKind(kind as u16)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EbeLanguage {}

impl rowan::Language for EbeLanguage {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::from_u16(raw.0)
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<EbeLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<EbeLanguage>;
pub type SyntaxElement = rowan::SyntaxElement<EbeLanguage>;
