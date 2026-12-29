//! Hand-written recursive-descent parser with error recovery.
//!
//! The parser builds a rowan green tree directly. Trivia (whitespace and comments) is attached
//! lazily: it is flushed right before the next significant token is added or a node is started,
//! so nodes never begin with trivia and trailing trivia ends up in the parent.

use rowan::{GreenNode, GreenNodeBuilder, TextRange, TextSize};

mod foreign;

use self::foreign::Topic;
use crate::SyntaxError;
use crate::kind::SyntaxKind::{self, *};
use crate::lexer::{Token, lex};

pub(crate) fn parse_source(text: &str) -> (GreenNode, Vec<SyntaxError>) {
    let tokens = lex(text);
    crate::with_node_cache(|cache| {
        let mut p = Parser::new(text, &tokens, cache);
        p.builder.start_node(SOURCE_FILE.into());
        p.starts.push(0);
        while !p.at(EOF) {
            p.next_item();
            item(&mut p);
        }
        p.eat_trivia();
        p.builder.finish_node();
        (p.builder.finish(), p.errors)
    })
}

/// How tall a syntax tree may grow, in nodes from the root to the deepest leaf. Everything
/// after the parser (the checker, the lowering, the cache's encoding) walks the tree
/// recursively, and this keeps the walks within the stacks of the compiler's threads. Real
/// code stays far below it.
pub const MAX_DEPTH: usize = 512;

struct Parser<'a> {
    text: &'a str,
    tokens: &'a [Token],
    /// Start offset of each token.
    offsets: Vec<u32>,
    pos: usize,
    /// Index of the first non-trivia token at or after `pos` (or `tokens.len()` if none).
    next_sig: usize,
    builder: GreenNodeBuilder<'a>,
    errors: Vec<SyntaxError>,
    /// The heights of the finished children of the nodes being built, all in one list:
    /// those of the innermost node come last, from `starts.last()` on.
    heights: Vec<u32>,
    /// Where in `heights` the children of each node being built begin.
    starts: Vec<usize>,
    /// The rest of a construct nested more deeply than `MAX_DEPTH`, hidden from the parser
    /// until that construct's node is finished. Meanwhile the parser sees the end of the file.
    deep: Option<Deep>,
    /// How many of the parser's recursive functions are running.
    nesting: usize,
    /// How many types are being parsed, one inside the other.
    types: usize,
    /// The first token of the last construct found too deep. What encloses it is as deep
    /// only because of it, and is not reported again.
    reported: Option<usize>,
    /// The errors of the constructs that are reported once however often they occur.
    reported_once: Vec<(Topic, usize)>,
    /// The names that `macro_rules!` has declared so far.
    macros: Vec<String>,
    /// Inside the type of a parameter, where `impl Trait` is another language's generic.
    in_param: bool,
}

#[derive(Clone, Copy)]
struct Deep {
    /// When the construct that went too deep has been left.
    until: Until,
    /// The first token of the construct that went too deep.
    from: usize,
    /// It is in a type, where `<` and `>` are brackets too.
    angles: bool,
}

#[derive(Clone, Copy)]
enum Until {
    /// Fewer nodes are being built than this, which counted the one that went too deep.
    Nodes(usize),
    /// The parser is nested less deeply than this.
    Nesting(usize),
}

/// A place to wrap what is parsed after it in a node, with `start_at`.
#[derive(Clone, Copy)]
struct Checkpoint {
    tree: rowan::Checkpoint,
    /// The first token after the place.
    pos: usize,
    /// How many children the node being built had at the place.
    children: usize,
}

const ITEM_START: &[SyntaxKind] = &[
    FN_KW, STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW, CONST_KW, STATIC_KW, USE_KW, PUB_KW, EXTERN_KW,
    HASH,
];

/// Tokens at which expression/statement level recovery stops skipping.
const STMT_RECOVERY: &[SyntaxKind] = &[
    R_BRACE, SEMI, R_PAREN, R_BRACK, COMMA, EOF, LET_KW, FN_KW, STRUCT_KW, ENUM_KW, IMPL_KW,
    TRAIT_KW, USE_KW, PUB_KW, EXTERN_KW,
];

impl<'a> Parser<'a> {
    fn new(text: &'a str, tokens: &'a [Token], cache: &'a mut rowan::NodeCache) -> Self {
        let mut offsets = Vec::with_capacity(tokens.len() + 1);
        let mut off = 0;
        for t in tokens {
            offsets.push(off);
            off += t.len;
        }
        offsets.push(off);
        let mut next_sig = 0;
        while next_sig < tokens.len() && tokens[next_sig].kind.is_trivia() {
            next_sig += 1;
        }
        Parser {
            text,
            tokens,
            offsets,
            pos: 0,
            next_sig,
            builder: GreenNodeBuilder::with_cache(cache),
            errors: Vec::new(),
            heights: Vec::with_capacity(64),
            starts: Vec::with_capacity(32),
            deep: None,
            nesting: 0,
            types: 0,
            reported: None,
            reported_once: Vec::new(),
            macros: Vec::new(),
            in_param: false,
        }
    }

    // --- token inspection -------------------------------------------------------------------

    /// Index of the n-th significant token at or after `pos`.
    fn nth_index(&self, mut n: usize) -> Option<usize> {
        if self.deep.is_some() || self.next_sig >= self.tokens.len() {
            return None;
        }
        if n == 0 {
            return Some(self.next_sig);
        }
        let mut i = self.next_sig + 1;
        n -= 1;
        while i < self.tokens.len() {
            if !self.tokens[i].kind.is_trivia() {
                if n == 0 {
                    return Some(i);
                }
                n -= 1;
            }
            i += 1;
        }
        None
    }

    fn nth(&self, n: usize) -> SyntaxKind {
        self.nth_index(n).map_or(EOF, |i| self.tokens[i].kind)
    }

    #[inline]
    fn current(&self) -> SyntaxKind {
        if self.deep.is_some() || self.next_sig >= self.tokens.len() {
            EOF
        } else {
            self.tokens[self.next_sig].kind
        }
    }

    #[inline]
    fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    fn at_any(&self, kinds: &[SyntaxKind]) -> bool {
        kinds.contains(&self.current())
    }

    /// True when the current token and the next one are adjacent `>` `>` (a shift operator).
    fn at_shr(&self) -> bool {
        if self.deep.is_some() || self.next_sig + 1 >= self.tokens.len() {
            return false;
        }
        let a = self.next_sig;
        self.tokens[a].kind == GT && self.tokens[a + 1].kind == GT
    }

    /// True at `>>=`: three adjacent tokens, for the reason given at `at_ge`.
    fn at_shr_assign(&self) -> bool {
        if self.deep.is_some() || self.next_sig + 2 >= self.tokens.len() {
            return false;
        }
        let a = self.next_sig;
        self.tokens[a].kind == GT && self.tokens[a + 1].kind == GT && self.tokens[a + 2].kind == EQ
    }

    /// True when the current token is `>` directly followed by `=`. The lexer never joins
    /// them so that `Vec<i32>=` still closes the generic argument list.
    fn at_ge(&self) -> bool {
        if self.deep.is_some() || self.next_sig + 1 >= self.tokens.len() {
            return false;
        }
        let a = self.next_sig;
        self.tokens[a].kind == GT && self.tokens[a + 1].kind == EQ
    }

    /// True at an identifier spelled `text`: a word that is only a keyword in one place.
    fn at_word(&self, text: &str) -> bool {
        self.nth_index(0).is_some_and(|i| {
            let start = self.offsets[i] as usize;
            self.tokens[i].kind == IDENT
                && &self.text[start..start + self.tokens[i].len as usize] == text
        })
    }

    fn current_range(&self) -> TextRange {
        match self.nth_index(0) {
            Some(i) => TextRange::new(
                TextSize::from(self.offsets[i]),
                TextSize::from(self.offsets[i] + self.tokens[i].len),
            ),
            None => {
                // Point at the end of the last significant token.
                for i in (0..self.tokens.len()).rev() {
                    if !self.tokens[i].kind.is_trivia() {
                        return TextRange::empty(TextSize::from(
                            self.offsets[i] + self.tokens[i].len,
                        ));
                    }
                }
                TextRange::empty(TextSize::from(0))
            }
        }
    }

    /// True when the significant token before the current one is `kind`.
    fn after(&self, kind: SyntaxKind) -> bool {
        self.tokens[..self.pos]
            .iter()
            .rev()
            .find(|t| !t.kind.is_trivia())
            .is_some_and(|t| t.kind == kind)
    }

    /// Range right after the previous significant token (for "expected `;`" style errors).
    fn prev_end_range(&self) -> TextRange {
        let mut i = self.pos;
        while i > 0 {
            i -= 1;
            if !self.tokens[i].kind.is_trivia() {
                let end = self.offsets[i] + self.tokens[i].len;
                return TextRange::empty(TextSize::from(end));
            }
        }
        TextRange::empty(TextSize::from(0))
    }

    // --- tree building ----------------------------------------------------------------------

    fn eat_trivia(&mut self) {
        if self.deep.is_some() {
            return;
        }
        while self.pos < self.next_sig {
            self.push_token();
        }
    }

    fn push_token(&mut self) {
        let t = self.tokens[self.pos];
        let start = self.offsets[self.pos] as usize;
        self.builder.token(t.kind.into(), &self.text[start..start + t.len as usize]);
        self.advance();
    }

    fn advance(&mut self) {
        self.pos += 1;
        if self.pos > self.next_sig {
            self.next_sig = self.pos;
            while self.next_sig < self.tokens.len() && self.tokens[self.next_sig].kind.is_trivia() {
                self.next_sig += 1;
            }
        }
    }

    fn bump(&mut self) {
        self.eat_trivia();
        if self.pos < self.tokens.len() && self.deep.is_none() {
            self.push_token();
        }
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: SyntaxKind) -> bool {
        if self.eat(kind) {
            return true;
        }
        if self.deep.is_some() {
            return false;
        }
        let range = if matches!(kind, SEMI | COMMA | R_PAREN | R_BRACE | R_BRACK) {
            self.prev_end_range()
        } else {
            self.current_range()
        };
        self.error_at(range, format!("expected {}", kind.describe()));
        false
    }

    fn start(&mut self, kind: SyntaxKind) {
        self.eat_trivia();
        self.builder.start_node(kind.into());
        self.starts.push(self.heights.len());
        if self.starts.len() > MAX_DEPTH {
            self.too_deep(self.pos, Until::Nodes(self.starts.len()));
        }
    }

    fn finish(&mut self) {
        self.builder.finish_node();
        let start = self.starts.pop().expect("a node to finish");
        let height = self.heights[start..].iter().max().map_or(1, |h| h + 1);
        self.heights.truncate(start);
        self.heights.push(height);
        if let Some(deep @ Deep { until: Until::Nodes(depth), .. }) = self.deep
            && self.starts.len() < depth
        {
            self.deep = None;
            self.skip_deep(deep);
        }
    }

    /// Enter one of the functions that call themselves through others, for as deep as the
    /// source nests: some of them wrap what they parsed in a node only afterwards.
    fn enter(&mut self) {
        self.nesting += 1;
        if self.nesting > MAX_DEPTH {
            self.too_deep(self.pos, Until::Nesting(self.nesting));
        }
    }

    fn leave(&mut self) {
        self.nesting -= 1;
        if let Some(deep @ Deep { until: Until::Nesting(nesting), .. }) = self.deep
            && self.nesting < nesting
        {
            self.deep = None;
            self.skip_deep(deep);
        }
    }

    fn checkpoint(&mut self) -> Checkpoint {
        self.eat_trivia();
        Checkpoint { tree: self.builder.checkpoint(), pos: self.pos, children: self.heights.len() }
    }

    /// Start a node here, or one that holds what was parsed since `cp` when there is one.
    fn start_after(&mut self, cp: Option<Checkpoint>, kind: SyntaxKind) {
        match cp {
            Some(cp) => self.start_at(cp, kind),
            None => self.start(kind),
        }
    }

    /// Start a node that holds what was parsed since `cp`.
    fn start_at(&mut self, cp: Checkpoint, kind: SyntaxKind) {
        self.builder.start_node_at(cp.tree, kind.into());
        let tallest = self.heights[cp.children..].iter().max().copied().unwrap_or(0) as usize;
        self.starts.push(cp.children);
        // a chain such as `a + b + c` or `x.f().g()` grows taller at every link without
        // nesting any deeper in the parser
        if self.starts.len() + tallest > MAX_DEPTH {
            self.too_deep(cp.pos, Until::Nodes(self.starts.len()));
        }
    }

    /// The construct that starts at token `from` is nested too deeply: say so once, and hide
    /// the rest of it until its node is finished.
    fn too_deep(&mut self, from: usize, until: Until) {
        if self.deep.is_some() || self.reported.is_some_and(|inner| from <= inner) {
            return;
        }
        self.reported = Some(from);
        let range = self.current_range();
        self.errors.push(SyntaxError {
            message: format!(
                "this is nested too deeply for the compiler (more than {MAX_DEPTH} levels); split it into smaller parts"
            ),
            range,
            foreign: None,
        });
        self.deep = Some(Deep { until, from, angles: self.types > 0 });
    }

    /// Put the tokens hidden after a construct that went too deep into one error node: up to
    /// where the brackets it opened are closed, or else up to the end of the expression.
    fn skip_deep(&mut self, Deep { from, angles, .. }: Deep) {
        let opens = |k: SyntaxKind| matches!(k, L_PAREN | L_BRACK | L_BRACE) || (angles && k == LT);
        let closes =
            |k: SyntaxKind| matches!(k, R_PAREN | R_BRACK | R_BRACE) || (angles && k == GT);
        let mut level: i64 = self.tokens[from..self.pos]
            .iter()
            .map(|t| {
                if opens(t.kind) {
                    1
                } else if closes(t.kind) {
                    -1
                } else {
                    0
                }
            })
            .sum::<i64>()
            .max(0);
        let inside = level > 0;
        let mut started = false;
        loop {
            let kind = self.current();
            let stop = kind == EOF
                || (!inside && level == 0 && (closes(kind) || matches!(kind, SEMI | COMMA)));
            if stop {
                break;
            }
            if !started {
                // not `start`, which counts the node against the limit it is recovering from
                self.eat_trivia();
                self.builder.start_node(ERROR.into());
                started = true;
            }
            if opens(kind) {
                level += 1;
            } else if closes(kind) {
                level -= 1;
            }
            self.bump();
            if inside && level == 0 {
                break;
            }
        }
        if started {
            self.builder.finish_node();
            self.heights.push(1);
        }
    }

    fn error(&mut self, message: impl Into<String>) {
        if self.deep.is_some() {
            return;
        }
        let range = self.current_range();
        self.error_at(range, message);
    }

    /// Report something the language does not have, once in a file: every later use of it
    /// is the same mistake.
    fn error_once(&mut self, message: &str) {
        if !self.errors.iter().any(|e| e.message == message) {
            self.error(message);
        }
    }

    fn error_at(&mut self, range: TextRange, message: impl Into<String>) {
        if self.deep.is_some() {
            return;
        }
        // Avoid cascades: at most one error per position.
        if self.errors.last().is_some_and(|e| e.range == range) {
            return;
        }
        self.errors.push(SyntaxError { message: message.into(), range, foreign: None });
    }

    /// Report an error and, unless the current token is a recovery point, skip it.
    fn error_recover(&mut self, message: impl Into<String>, recovery: &[SyntaxKind]) {
        self.error(message);
        if !self.at_any(recovery) && !self.at(EOF) {
            self.start(ERROR);
            self.bump();
            self.finish();
        }
    }

    /// `async` or `await` where a name is wanted: said once, and the word is passed over so
    /// that what follows is read as if a name stood there.
    fn reserved_word(&mut self) {
        self.error_once("`async` and `await` are reserved for a later version of the language and cannot be names");
        self.start(ERROR);
        self.bump();
        self.finish();
    }

    /// Pass over the brackets that open here and what they hold, as one error node.
    fn skip_brackets(&mut self) {
        let mut level = 0usize;
        self.start(ERROR);
        while !self.at(EOF) {
            match self.current() {
                L_PAREN | L_BRACK | L_BRACE => level += 1,
                R_PAREN | R_BRACK | R_BRACE => level = level.saturating_sub(1),
                _ => {}
            }
            self.bump();
            if level == 0 {
                break;
            }
        }
        self.finish();
    }

    /// Pass over a statement that cannot be one, up to and with its `;`, as one error node.
    fn skip_statement(&mut self) {
        let mut level = 0usize;
        self.start(ERROR);
        while !self.at(EOF) {
            match self.current() {
                L_PAREN | L_BRACK | L_BRACE => level += 1,
                R_BRACE if level == 0 => break,
                R_PAREN | R_BRACK | R_BRACE => level -= 1,
                SEMI if level == 0 => {
                    self.bump();
                    break;
                }
                _ => {}
            }
            self.bump();
        }
        self.finish();
    }

    fn name(&mut self) -> bool {
        if self.at(IDENT) {
            self.raw_name();
            self.start(NAME);
            self.bump();
            self.finish();
            true
        } else if self.at(ASYNC_KW) || self.at(AWAIT_KW) {
            self.reserved_word();
            false
        } else {
            self.error("expected a name");
            false
        }
    }

    fn name_ref(&mut self) -> bool {
        if self.at(IDENT) {
            self.start(NAME_REF);
            self.bump();
            self.finish();
            true
        } else {
            self.error("expected a name");
            false
        }
    }
}

// --- items ----------------------------------------------------------------------------------

fn item(p: &mut Parser) {
    p.enter();
    item_nested(p);
    p.leave();
}

fn item_nested(p: &mut Parser) {
    let cp = p.checkpoint();
    let mut has_prefix = false;
    while p.at(HASH) && !p.at_inner_attr() {
        attr(p);
        has_prefix = true;
    }
    if p.at(PUB_KW) {
        visibility(p);
        has_prefix = true;
    }
    if p.foreign_item() {
        if has_prefix {
            p.start_at(cp, ERROR);
            p.finish();
        }
        return;
    }
    p.foreign_qualifiers();
    match p.current() {
        FN_KW => fn_(p, cp, true),
        UNCHECKED_KW if p.nth(1) == FN_KW => fn_(p, cp, true),
        CONST_KW if p.nth(1) == FN_KW || (p.nth(1) == UNCHECKED_KW && p.nth(2) == FN_KW) => {
            fn_(p, cp, true)
        }
        STRUCT_KW => struct_(p, cp),
        ENUM_KW => enum_(p, cp),
        IMPL_KW => impl_(p, cp),
        UNCHECKED_KW if p.nth(1) == IMPL_KW => impl_(p, cp),
        TRAIT_KW => trait_(p, cp),
        CONST_KW => const_(p, cp),
        STATIC_KW => static_(p, cp),
        USE_KW => use_(p, cp),
        EXTERN_KW => extern_block(p, cp),
        IDENT if p.at_word("type") && p.nth(1) == IDENT => type_alias(p, cp),
        IDENT if p.at_word("schema") && p.nth(1) == STRUCT_KW => struct_(p, cp),
        IDENT if p.at_word("schema") && p.nth(1) == ENUM_KW => enum_(p, cp),
        IDENT if p.at_word("schema") && p.nth(1) == IDENT => schema_newtype(p, cp),
        IDENT if p.at_word("api") && p.nth(1) == IDENT => api_decl(p, cp),
        IDENT if p.at_word("openapi") && p.nth(1) == IDENT => openapi_import(p, cp),
        IDENT if p.at_word("union") && p.nth(1) == IDENT => {
            p.union_word();
            struct_(p, cp);
        }
        _ => {
            p.error(
                "expected an item (`fn`, `struct`, `enum`, `trait`, `impl`, `type`, `const`, `static`, `use` or `extern`)",
            );
            if has_prefix {
                p.start_at(cp, ERROR);
                p.finish();
            }
            if !p.at(EOF) && !p.at_any(ITEM_START) {
                p.start(ERROR);
                p.bump();
                p.finish();
            }
        }
    }
}

/// `pub`, and what Rust writes after it.
fn visibility(p: &mut Parser) {
    p.start(VISIBILITY);
    p.bump();
    p.visibility_scope();
    p.finish();
}

/// The place of the token after the attributes that start at the `from`th token, counted
/// like the argument of `nth`. `None` when what is there is not a whole attribute.
fn after_attrs(p: &Parser, from: usize) -> Option<usize> {
    let mut i = from;
    while p.nth(i) == HASH {
        if p.nth(i + 1) != L_BRACK {
            return None;
        }
        i += 2;
        let mut depth = 1;
        while depth > 0 {
            match p.nth(i) {
                L_BRACK => depth += 1,
                R_BRACK => depth -= 1,
                EOF | L_BRACE | R_BRACE => return None,
                _ => {}
            }
            i += 1;
        }
    }
    Some(i)
}

/// Whether the attributes here, inside a body, are those of an item: the block they are in
/// was never closed. Otherwise they are on a statement or on a match arm.
fn attrs_of_item(p: &Parser) -> bool {
    debug_assert!(p.at(HASH));
    let Some(i) = after_attrs(p, 0) else { return true };
    matches!(
        p.nth(i),
        FN_KW
            | STRUCT_KW
            | ENUM_KW
            | IMPL_KW
            | TRAIT_KW
            | CONST_KW
            | STATIC_KW
            | USE_KW
            | PUB_KW
            | EXTERN_KW
            | EOF
    ) || (p.nth(i) == UNCHECKED_KW && matches!(p.nth(i + 1), FN_KW | IMPL_KW))
}

/// Parses an attribute; returns whether it is `#[allow(..)]`.
fn attr(p: &mut Parser) -> bool {
    let mut allow = false;
    p.start(ATTR);
    p.bump(); // #
    if p.expect(L_BRACK) {
        allow = p.at_word("allow");
        p.name_ref();
        if p.at(L_PAREN) {
            let mut depth = 0;
            loop {
                match p.current() {
                    L_PAREN => depth += 1,
                    R_PAREN => {
                        depth -= 1;
                        if depth == 0 {
                            p.bump();
                            break;
                        }
                    }
                    EOF | R_BRACK | L_BRACE | R_BRACE => break,
                    _ => {}
                }
                p.bump();
            }
        }
        p.expect(R_BRACK);
    }
    p.finish();
    allow
}

fn generic_params(p: &mut Parser) {
    if !p.at(LT) || p.lifetime_list() {
        return;
    }
    p.start(GENERIC_PARAMS);
    p.bump();
    while !p.at(GT) && !p.at(EOF) {
        if p.lifetime_entry() {
            continue;
        }
        if p.const_generic() {
        } else if p.at(IDENT) {
            p.start(GENERIC_PARAM);
            p.name();
            if p.eat(COLON) {
                bounds(p);
            }
            p.finish();
        } else {
            p.error("expected a type parameter name");
            break;
        }
        if !p.eat(COMMA) {
            break;
        }
    }
    p.expect(GT);
    p.finish();
}

/// `A + B<X, Item = Y>`: what a type has to implement.
fn bounds(p: &mut Parser) {
    p.start(TYPE_BOUND_LIST);
    loop {
        if !bound(p) {
            break;
        }
        if !p.eat(PLUS) {
            break;
        }
    }
    p.finish();
}

/// One trait of a bound. `?Sized` lifts the rule that a type parameter has a known size.
fn bound(p: &mut Parser) -> bool {
    if p.lifetime_bound() {
        return true;
    }
    p.higher_ranked();
    if p.closure_bound() {
        return true;
    }
    if !p.at(IDENT) && !p.at(QUESTION) {
        p.error("expected a trait");
        return false;
    }
    p.start(TYPE_BOUND);
    p.eat(QUESTION);
    if p.at(IDENT) {
        path(p, PathMode::Type);
    } else {
        p.error("expected a trait");
    }
    p.finish();
    true
}

/// `where T: A, U: B`
fn where_clause(p: &mut Parser) {
    if !p.at(WHERE_KW) {
        return;
    }
    p.start(WHERE_CLAUSE);
    p.bump();
    while !p.at(L_BRACE) && !p.at(SEMI) && !p.at(EOF) {
        if p.lifetime_predicate() {
            if !p.eat(COMMA) {
                break;
            }
            continue;
        }
        p.start(WHERE_PRED);
        p.higher_ranked();
        let ok = type_(p);
        if ok && p.expect(COLON) {
            bounds(p);
        }
        p.finish();
        if !ok || !p.eat(COMMA) {
            break;
        }
    }
    p.finish();
}

/// `type Item;` in a trait, `type Item = i32;` in an impl. `type` is a keyword only here.
fn assoc_type(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, ASSOC_TYPE);
    p.bump(); // type
    p.name();
    // `type Target: ?Sized;`
    if p.eat(COLON) {
        bounds(p);
    }
    if p.eat(EQ) {
        type_(p);
    }
    p.expect(SEMI);
    p.finish();
}

/// `type Name<T> = Type;`: another name for a type.
fn type_alias(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, TYPE_ALIAS);
    p.bump(); // type
    p.name();
    generic_params(p);
    if p.expect(EQ) {
        type_(p);
    }
    p.expect(SEMI);
    p.finish();
}

/// `schema Name = Base where { min: 1, max: 100 };`: nominal constrained schema newtype.
fn schema_newtype(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, SCHEMA_NEWTYPE);
    p.bump(); // schema
    p.name();
    generic_params(p);
    if p.expect(EQ) {
        type_(p);
    }
    if p.at(WHERE_KW) && p.nth(1) == L_BRACE {
        schema_where(p);
    }
    p.expect(SEMI);
    p.finish();
}

/// `where { min: 1, max: 100, pattern: "^[a-z]+$" }`
fn schema_where(p: &mut Parser) {
    p.start(SCHEMA_WHERE);
    p.bump(); // where
    p.expect(L_BRACE);
    while !p.at(R_BRACE) && !p.at(EOF) {
        if p.at(IDENT) {
            p.start(SCHEMA_CONSTRAINT);
            p.name();
            if p.expect(COLON) {
                expr(p);
            }
            p.finish();
        } else {
            p.error_recover(
                "expected a schema constraint such as `min: 1` or `format: \"email\"`",
                &[R_BRACE, COMMA],
            );
        }
        if !p.eat(COMMA) && !p.at(R_BRACE) {
            p.error_at(p.prev_end_range(), "expected `,` or `}`");
            break;
        }
    }
    p.expect(R_BRACE);
    p.finish();
}

/// `by "kind"`, `by "type" content "payload"`, or `untagged`.
fn schema_tag_clause(p: &mut Parser) {
    p.start(SCHEMA_TAG_CLAUSE);
    if p.at_word("untagged") {
        p.bump();
    } else if p.at_word("by") {
        p.bump();
        p.expect(STRING);
        if p.at_word("content") {
            p.bump();
            p.expect(STRING);
        }
    }
    p.finish();
}

/// `openapi alias from "../specs/petstore.openapi.yaml";`
fn openapi_import(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, OPENAPI_IMPORT);
    p.bump(); // openapi
    p.name();
    if p.at_word("from") {
        p.bump();
    } else {
        p.error("expected `from` followed by an OpenAPI specification path");
    }
    p.expect(STRING);
    p.expect(SEMI);
    p.finish();
}

/// `api PetStore { info { ... } security ...; GET "/pets/{id}" as get_pet(...) -> { 200: Pet }; }`
fn api_decl(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, API_DECL);
    p.bump(); // api
    p.name();
    if !p.expect(L_BRACE) {
        p.finish();
        return;
    }
    while !p.at(R_BRACE) && !p.at(EOF) {
        let member_cp = p.checkpoint();
        while p.at(HASH) {
            attr(p);
        }
        if p.at_word("info") && p.nth(1) == L_BRACE {
            api_info(p, member_cp);
        } else if p.at_word("security") && p.nth(1) == IDENT {
            api_security(p, member_cp);
        } else if p.at(IDENT) && p.nth(1) == STRING {
            api_route(p, member_cp);
        } else {
            p.error_recover(
                "expected `info { .. }`, `security ..;`, or an HTTP route (`GET \"/path\" as name(..) -> { .. };`)",
                &[R_BRACE, SEMI],
            );
            p.eat(SEMI);
        }
    }
    p.expect(R_BRACE);
    p.finish();
}

fn api_info(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, API_INFO);
    p.bump(); // info
    p.expect(L_BRACE);
    while !p.at(R_BRACE) && !p.at(EOF) {
        if p.at(IDENT) {
            p.start(API_INFO_FIELD);
            p.name();
            if p.expect(COLON) {
                p.expect(STRING);
            }
            p.finish();
        } else {
            p.error_recover("expected an info field such as `title: \"...\"`", &[R_BRACE, COMMA]);
        }
        if !p.eat(COMMA) && !p.at(R_BRACE) {
            p.error_at(p.prev_end_range(), "expected `,` or `}`");
            break;
        }
    }
    p.expect(R_BRACE);
    p.finish();
}

/// `security BearerAuth: http(bearer, format: "JWT");`
/// `security ApiKey: api_key(header: "X-API-Key");`
fn api_security(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, API_SECURITY);
    p.bump(); // security
    p.name();
    if p.expect(COLON) {
        p.expect(IDENT); // http | api_key
        if p.expect(L_PAREN) {
            while !p.at(R_PAREN) && !p.at(EOF) {
                if p.at(IDENT) {
                    p.bump();
                    if p.eat(COLON) {
                        p.expect(STRING);
                    }
                } else {
                    p.error_recover("expected security option", &[R_PAREN, COMMA]);
                }
                if !p.eat(COMMA) && !p.at(R_PAREN) {
                    break;
                }
            }
            p.expect(R_PAREN);
        }
    }
    p.expect(SEMI);
    p.finish();
}

/// `GET "/pets/{id}" as get_pet(path id: PetId, query limit: Option<u16>, body: NewPet) -> { 200: Pet, 404: ApiError };`
fn api_route(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, API_ROUTE);
    p.bump(); // HTTP method (GET, POST, ...)
    p.expect(STRING); // path template
    if p.expect(AS_KW) {
        p.name(); // operation id
    }
    if p.at(L_PAREN) {
        p.start(API_PARAM_LIST);
        p.bump(); // (
        while !p.at(R_PAREN) && !p.at(EOF) {
            if p.at(IDENT) {
                p.start(API_PARAM);
                // `body: Type` OR `path|query|header|cookie ["Wire-Name"] name: Type`
                let is_body = p.at_word("body") && p.nth(1) == COLON;
                p.bump(); // kind (`path`, `query`, `header`, `cookie`, `body`)
                if !is_body {
                    if p.at(STRING) {
                        p.bump(); // optional explicit wire name, e.g. header "X-Request-Id" req_id: ...
                    }
                    p.name();
                }
                if p.expect(COLON) {
                    type_(p);
                    if p.at(WHERE_KW) && p.nth(1) == L_BRACE {
                        schema_where(p);
                    }
                }
                p.finish();
            } else {
                p.error_recover(
                    "expected route parameter (`path`, `query`, `header`, `cookie`, or `body`)",
                    &[R_PAREN, COMMA],
                );
            }
            if !p.eat(COMMA) && !p.at(R_PAREN) {
                p.error_at(p.prev_end_range(), "expected `,` or `)`");
                break;
            }
        }
        p.expect(R_PAREN);
        p.finish();
    }
    if p.expect(ARROW) {
        p.start(API_RESPONSE_LIST);
        if p.expect(L_BRACE) {
            while !p.at(R_BRACE) && !p.at(EOF) {
                if p.at(INT) || p.at(IDENT) {
                    p.start(API_RESPONSE);
                    p.bump(); // status code (`200`) or `default`
                    if p.expect(COLON) {
                        type_(p);
                    }
                    p.finish();
                } else {
                    p.error_recover(
                        "expected HTTP status code (e.g. `200: Pet`) or `default: ApiError`",
                        &[R_BRACE, COMMA],
                    );
                }
                if !p.eat(COMMA) && !p.at(R_BRACE) {
                    p.error_at(p.prev_end_range(), "expected `,` or `}`");
                    break;
                }
            }
            p.expect(R_BRACE);
        }
        p.finish();
    }
    p.expect(SEMI);
    p.finish();
}

/// The members between the braces of a trait or an impl.
fn members(p: &mut Parser, what: &str) {
    while !p.at(R_BRACE) && !p.at(EOF) {
        let cp = p.checkpoint();
        while p.at(HASH) {
            attr(p);
        }
        if p.at(PUB_KW) {
            visibility(p);
        }
        p.foreign_qualifiers();
        if p.at(FN_KW)
            || (p.at(UNCHECKED_KW) && p.nth(1) == FN_KW)
            || (p.at(CONST_KW)
                && (p.nth(1) == FN_KW || (p.nth(1) == UNCHECKED_KW && p.nth(2) == FN_KW)))
        {
            fn_(p, cp, true);
        } else if p.at_word("type") && p.nth(1) == IDENT {
            assoc_type(p, cp);
        } else if p.at(CONST_KW) {
            const_(p, cp);
        } else {
            if p.at_any(&[STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW, USE_KW, EXTERN_KW]) {
                break;
            }
            p.error_recover(what, &[R_BRACE]);
        }
    }
}

fn trait_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, TRAIT);
    p.bump();
    p.name();
    generic_params(p);
    if p.eat(COLON) {
        bounds(p);
    }
    where_clause(p);
    if p.eat(L_BRACE) {
        members(p, "expected a method (`fn`) or an associated type (`type`)");
        p.expect(R_BRACE);
    } else {
        p.error("expected `{`");
    }
    p.finish();
}

fn fn_(p: &mut Parser, cp: Checkpoint, allow_body: bool) {
    p.start_at(cp, FN);
    p.eat(CONST_KW);
    if p.at_word("unsafe") {
        p.foreign_qualifiers();
    }
    p.eat(UNCHECKED_KW);
    p.bump(); // fn
    p.name();
    generic_params(p);
    if p.at(L_PAREN) {
        param_list(p);
    } else {
        p.error("expected a parameter list");
    }
    if p.at(ARROW) {
        p.start(RET_TYPE);
        p.bump();
        type_(p);
        p.finish();
    }
    where_clause(p);
    if p.at(L_BRACE) {
        if !allow_body {
            p.error("functions in `extern` blocks cannot have a body");
        }
        block(p);
    } else if !p.eat(SEMI) {
        p.error_at(p.prev_end_range(), "expected a function body");
    }
    p.finish();
}

fn param_list(p: &mut Parser) {
    p.start(PARAM_LIST);
    p.bump(); // (
    while !p.at(R_PAREN) && !p.at(EOF) {
        // `&'a self`, `&'a mut self`
        let lifetime = usize::from(p.nth(1) == LABEL);
        let is_self = p.at(SELF_KW)
            || (p.at(AMP)
                && (p.nth(1 + lifetime) == SELF_KW
                    || (p.nth(1 + lifetime) == MUT_KW && p.nth(2 + lifetime) == SELF_KW)))
            || (p.at(MUT_KW) && p.nth(1) == SELF_KW);
        if is_self {
            p.start(SELF_PARAM);
            p.eat(AMP);
            p.lifetime_of_self();
            p.eat(MUT_KW);
            p.bump(); // self
            p.finish();
        } else if p.at(DOT2) && p.nth(1) == DOT {
            // `...`: a C function that takes more arguments than it names
            p.start(VARIADIC_PARAM);
            p.bump();
            p.bump();
            p.finish();
        } else if p.at(IDENT) || p.at(MUT_KW) {
            p.start(PARAM);
            p.eat(MUT_KW);
            p.name();
            if p.expect(COLON) {
                p.in_param = true;
                type_(p);
                p.in_param = false;
            }
            p.finish();
        } else {
            p.error("expected a parameter");
            if p.at_any(&[L_BRACE, ARROW, SEMI]) || p.at_any(ITEM_START) {
                break;
            }
            p.start(ERROR);
            p.bump();
            p.finish();
            continue;
        }
        if !p.eat(COMMA) && !p.at(R_PAREN) {
            p.error_at(p.prev_end_range(), "expected `,` or `)`");
            if !p.at(IDENT) && !p.at(MUT_KW) {
                break;
            }
        }
    }
    p.expect(R_PAREN);
    p.finish();
}

fn struct_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, STRUCT);
    if p.at_word("schema") {
        p.bump(); // contextual `schema`
    }
    p.bump(); // struct
    p.name();
    generic_params(p);
    if p.at(L_BRACE) {
        field_list(p);
    } else if p.at(L_PAREN) {
        // `struct Id(u32);`
        tuple_field_list(p);
        p.expect(SEMI);
    } else if !p.eat(SEMI) {
        p.error("expected `{`");
    }
    p.finish();
}

/// The fields of a tuple struct or of a tuple variant: types, each with its attributes and
/// visibility.
fn tuple_field_list(p: &mut Parser) {
    p.start(TUPLE_FIELD_LIST);
    p.bump(); // (
    while !p.at(R_PAREN) && !p.at(EOF) {
        p.start(TUPLE_FIELD);
        while p.at(HASH) {
            attr(p);
        }
        if p.at(PUB_KW) {
            visibility(p);
        }
        let ok = type_(p);
        p.finish();
        if !ok || (!p.eat(COMMA) && !p.at(R_PAREN)) {
            break;
        }
    }
    p.expect(R_PAREN);
    p.finish();
}

fn field_list(p: &mut Parser) {
    p.start(FIELD_LIST);
    p.bump(); // {
    while !p.at(R_BRACE) && !p.at(EOF) {
        if p.at(HASH) || p.at(IDENT) || (p.at(PUB_KW) && matches!(p.nth(1), IDENT | L_PAREN)) {
            p.start(FIELD);
            while p.at(HASH) {
                attr(p);
            }
            if p.at(PUB_KW) {
                visibility(p);
            }
            p.name();
            if p.expect(COLON) {
                type_(p);
                if p.at(WHERE_KW) && p.nth(1) == L_BRACE {
                    schema_where(p);
                }
            }
            p.finish();
        } else {
            if p.at_any(ITEM_START) && !p.at(PUB_KW) {
                break;
            }
            p.error_recover(
                "expected a field",
                &[R_BRACE, FN_KW, STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW],
            );
            if p.at_any(&[FN_KW, STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW]) {
                break;
            }
            continue;
        }
        if !p.eat(COMMA) && !p.at(R_BRACE) {
            p.error_at(p.prev_end_range(), "expected `,`");
        }
    }
    p.expect(R_BRACE);
    p.finish();
}

fn enum_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, ENUM);
    if p.at_word("schema") {
        p.bump(); // contextual `schema`
    }
    p.bump(); // enum
    p.name();
    generic_params(p);
    if p.at_word("by") || p.at_word("untagged") {
        schema_tag_clause(p);
    }
    if p.at(L_BRACE) {
        p.start(VARIANT_LIST);
        p.bump();
        while !p.at(R_BRACE) && !p.at(EOF) {
            if p.at(IDENT) || p.at(HASH) {
                p.start(VARIANT);
                while p.at(HASH) {
                    attr(p);
                }
                p.name();
                if p.at(L_PAREN) {
                    tuple_field_list(p);
                } else if p.at(L_BRACE) {
                    field_list(p);
                }
                if p.eat(EQ) {
                    expr(p);
                }
                p.finish();
            } else {
                if p.at_any(ITEM_START) {
                    break;
                }
                p.error_recover("expected a variant", &[R_BRACE]);
                continue;
            }
            if !p.eat(COMMA) && !p.at(R_BRACE) {
                p.error_at(p.prev_end_range(), "expected `,`");
            }
        }
        p.expect(R_BRACE);
        p.finish();
    } else {
        p.error("expected `{`");
    }
    p.finish();
}

fn impl_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, IMPL);
    // `unchecked impl Send for Type {}`: a promise the compiler takes on trust
    p.eat(UNCHECKED_KW);
    p.bump();
    generic_params(p);
    // `impl !Sync for Type {}`: the type is not what its fields would make it. Read here,
    // since a `!` where a type starts is the type of what never returns.
    if p.at(BANG) && p.nth(1) != FOR_KW && p.nth(1) != L_BRACE {
        p.bump();
    }
    // `impl Trait for Type`: what was read as the type turns out to be the trait
    let first = p.checkpoint();
    type_(p);
    if p.at(FOR_KW) {
        p.start_at(first, TRAIT_REF);
        p.finish();
        p.bump();
        type_(p);
    }
    where_clause(p);
    if p.eat(L_BRACE) {
        members(p, "expected a method (`fn`) or a constant (`const`)");
        p.expect(R_BRACE);
    } else {
        p.error("expected `{`");
    }
    p.finish();
}

/// `static NAME: Type = value;`: a value that lives as long as the program does.
fn static_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, STATIC);
    p.bump();
    p.static_mut();
    p.name();
    if p.expect(COLON) {
        type_(p);
    }
    if p.expect(EQ) {
        expr(p);
    }
    p.expect(SEMI);
    p.finish();
}

fn const_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, CONST);
    p.bump();
    p.name();
    if p.expect(COLON) {
        type_(p);
    }
    // a constant a trait only names, `const SIDES: i32;`, is for the checker to turn down
    if !p.at(SEMI) && p.expect(EQ) {
        expr(p);
    }
    p.expect(SEMI);
    p.finish();
}

fn use_(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, USE);
    p.bump();
    if !p.foreign_use() {
        use_tree(p);
    }
    p.expect(SEMI);
    p.finish();
}

fn use_tree(p: &mut Parser) {
    p.enter();
    use_tree_nested(p);
    p.leave();
}

fn use_tree_nested(p: &mut Parser) {
    p.start(USE_TREE);
    if p.at(IDENT) {
        path(p, PathMode::Plain);
        if p.at(COLON2) && p.nth(1) == L_BRACE {
            p.bump();
            p.start(USE_TREE_LIST);
            p.bump();
            while !p.at(R_BRACE) && !p.at(EOF) {
                if p.self_in_use_list() {
                    p.eat(COMMA);
                    continue;
                }
                if !p.at(IDENT) {
                    p.error_recover("expected a name", &[R_BRACE, SEMI]);
                    if p.at(SEMI) {
                        break;
                    }
                    continue;
                }
                use_tree(p);
                if !p.eat(COMMA) && !p.at(R_BRACE) {
                    p.error_at(p.prev_end_range(), "expected `,`");
                    break;
                }
            }
            p.expect(R_BRACE);
            p.finish();
        } else if p.eat(AS_KW) {
            p.name();
        }
    } else {
        p.error("expected a path");
    }
    p.finish();
}

fn extern_block(p: &mut Parser, cp: Checkpoint) {
    p.start_at(cp, EXTERN_BLOCK);
    p.bump();
    if !p.eat(STRING) {
        p.error("expected an ABI string such as \"C\"");
    }
    if p.eat(L_BRACE) {
        while !p.at(R_BRACE) && !p.at(EOF) {
            let cp = p.checkpoint();
            while p.at(HASH) {
                attr(p);
            }
            if p.at(PUB_KW) {
                p.start(VISIBILITY);
                p.bump();
                p.finish();
            }
            if p.at(FN_KW) {
                fn_(p, cp, false);
            } else {
                if p.at_any(&[STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW, USE_KW, EXTERN_KW]) {
                    break;
                }
                p.error_recover("expected a function declaration", &[R_BRACE]);
            }
        }
        p.expect(R_BRACE);
    } else {
        p.error("expected `{`");
    }
    p.finish();
}

// --- paths and types ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum PathMode {
    /// `a::b::C`, no generic arguments (use declarations).
    Plain,
    /// `Vec<T>`: generic arguments directly after a segment.
    Type,
    /// `Vec::<T>::new`: generic arguments need the turbofish.
    Expr,
}

fn path(p: &mut Parser, mode: PathMode) {
    p.start(PATH);
    if mode != PathMode::Plain {
        p.path_prefix();
    }
    loop {
        p.start(PATH_SEGMENT);
        match p.current() {
            IDENT => {
                p.name_ref();
            }
            SELF_KW | SELF_TYPE_KW => p.bump(),
            _ => p.error("expected a name"),
        }
        match mode {
            PathMode::Type if p.at(LT) => generic_args(p),
            // `Vec<<Type as Trait>::Name>`, where the two `<` are read as one `<<`
            PathMode::Type if p.at(SHL) && at_qualified_type(p) => {
                p.start(GENERIC_ARGS);
                qualified_type(p, 1);
                p.expect(GT);
                p.finish();
            }
            PathMode::Expr if p.at(COLON2) && p.nth(1) == LT => {
                p.bump();
                generic_args(p);
            }
            PathMode::Expr => {
                p.missing_turbofish();
            }
            _ => {}
        }
        p.finish();
        if p.at(COLON2) && matches!(p.nth(1), IDENT | SELF_KW | SELF_TYPE_KW) {
            p.bump();
        } else {
            break;
        }
    }
    p.finish();
}

fn generic_args(p: &mut Parser) {
    if p.lifetime_list() {
        return;
    }
    p.start(GENERIC_ARGS);
    p.bump(); // <
    while !p.at(GT) && !p.at(EOF) {
        if p.lifetime_entry() {
            continue;
        }
        if p.at(IDENT) && p.nth(1) == EQ {
            // `Item = i32`: what an associated type of the trait has to be
            p.start(ASSOC_TYPE_ARG);
            p.name_ref();
            p.bump();
            let ok = type_(p);
            p.finish();
            if !ok {
                break;
            }
        } else if !type_(p) {
            break;
        }
        if !p.eat(COMMA) {
            break;
        }
    }
    p.expect(GT);
    p.finish();
}

/// How many words stand before the bar of the closure type that starts here, or `None` when
/// no closure type starts here.
fn closure_words(p: &Parser) -> Option<usize> {
    let mut words = 0;
    while words < 2
        && p.nth(words) == IDENT
        && matches!(p.nth_text(words), "send" | "sync" | "once")
    {
        words += 1;
    }
    matches!(p.nth(words), PIPE | PIPE2).then_some(words)
}

fn type_(p: &mut Parser) -> bool {
    p.enter();
    p.types += 1;
    let result = type_nested(p);
    p.types -= 1;
    p.leave();
    result
}

fn type_nested(p: &mut Parser) -> bool {
    if p.foreign_type() {
        return true;
    }
    match p.current() {
        AMP => {
            p.start(REF_TYPE);
            p.bump();
            p.eat(MUT_KW);
            type_(p);
            p.finish();
        }
        // `&&T`, which the lexer reads as one token: a reference to a reference
        AMP2 => {
            p.start(REF_TYPE);
            p.start(REF_TYPE);
            p.bump();
            p.eat(MUT_KW);
            type_(p);
            p.finish();
            p.finish();
        }
        STAR => {
            p.start(PTR_TYPE);
            p.bump();
            type_(p);
            p.finish();
        }
        L_BRACK => {
            let cp = p.checkpoint();
            p.bump();
            // `[mut T]`: a view that can be written through
            p.eat(MUT_KW);
            type_(p);
            if p.eat(SEMI) {
                expr(p);
                p.expect(R_BRACK);
                p.start_at(cp, ARRAY_TYPE);
            } else {
                p.expect(R_BRACK);
                p.start_at(cp, SLICE_TYPE);
            }
            p.finish();
        }
        FN_KW => {
            p.start(FN_PTR_TYPE);
            p.bump();
            if p.expect(L_PAREN) {
                while !p.at(R_PAREN) && !p.at(EOF) {
                    if !type_(p) {
                        break;
                    }
                    if !p.eat(COMMA) {
                        break;
                    }
                }
                p.expect(R_PAREN);
            }
            if p.at(ARROW) {
                p.start(RET_TYPE);
                p.bump();
                type_(p);
                p.finish();
            }
            p.finish();
        }
        L_PAREN if p.nth(1) == R_PAREN => {
            p.start(UNIT_TYPE);
            p.bump();
            p.bump();
            p.finish();
        }
        L_PAREN => {
            p.start(TUPLE_TYPE);
            p.bump();
            while !p.at(R_PAREN) && !p.at(EOF) {
                if !type_(p) {
                    break;
                }
                if !p.eat(COMMA) {
                    break;
                }
            }
            p.expect(R_PAREN);
            p.finish();
        }
        // `|A, B| -> R`: a closure taking an `A` and a `B`; `send |A| -> R` and
        // `sync |A| -> R` are closures that can cross between threads, `once |A| -> R` one
        // that is called at most once, and `send once |A| -> R` both. The words are names
        // like any other everywhere else.
        PIPE | PIPE2 | IDENT if closure_words(p).is_some() => {
            let words = closure_words(p).unwrap_or(0);
            // of the pairs only `send once` is a type: said once, and read as it is
            if words == 2 && !(p.at_word("send") && p.nth_text(1) == "once") {
                p.error(match (p.nth_text(0), p.nth_text(1)) {
                    ("once", "send") => "write `send once`, not `once send`",
                    _ => "of `send`, `sync` and `once`, only `send` and `once` go together, as `send once`",
                });
            }
            p.start(CLOSURE_TYPE);
            for _ in 0..words {
                p.bump();
            }
            if !p.eat(PIPE2) {
                p.bump();
                while !p.at(PIPE) && !p.at(EOF) {
                    if !type_(p) {
                        break;
                    }
                    if !p.eat(COMMA) {
                        break;
                    }
                }
                p.expect(PIPE);
            }
            if p.at(ARROW) {
                p.start(RET_TYPE);
                p.bump();
                type_(p);
                p.finish();
            }
            p.finish();
        }
        BANG => {
            p.start(NEVER_TYPE);
            p.bump();
            p.finish();
        }
        // `_`: a type to be worked out, as in `let v: Vec<_> = ..`
        UNDERSCORE => {
            p.start(INFER_TYPE);
            p.bump();
            p.finish();
        }
        // `impl A + B`: a type the function hides behind the traits it has
        IMPL_KW if matches!(p.nth(1), IDENT | QUESTION | LABEL) => {
            p.start(IMPL_TYPE);
            p.bump();
            bounds(p);
            p.finish();
        }
        DYN_KW => {
            p.start(DYN_TYPE);
            p.bump();
            bound(p);
            p.dyn_bounds();
            p.finish();
        }
        IDENT | SELF_TYPE_KW => {
            p.start(PATH_TYPE);
            path(p, PathMode::Type);
            p.finish();
        }
        LT => qualified_type(p, 0),
        _ => {
            p.error("expected a type");
            return false;
        }
    }
    true
}

/// Whether the `<<` here opens generic arguments that begin with `<Type as Trait>::`. After
/// a cast it is a shift, as in `x as u32 << 2`.
fn at_qualified_type(p: &Parser) -> bool {
    let mut open = 0i32;
    let mut cast = false;
    for n in 0..64 {
        match p.nth(n) {
            LT => open += 1,
            SHL => open += 2,
            GT => open -= 1,
            AS_KW => cast = true,
            SEMI | L_BRACE | R_BRACE | EOF => break,
            _ => {}
        }
        if open <= 1 {
            return cast && p.nth(n + 1) == COLON2;
        }
    }
    false
}

/// `<Type as Trait>::Name`, which Ebe has no spelling for. It is read over as a whole, so
/// that one error says so. `outer` is 1 when the first token is a `<<` that also opens the
/// generic arguments around it.
fn qualified_type(p: &mut Parser, outer: i32) {
    let start = p.current_range();
    p.start(PATH_TYPE);
    let mut open = 0i32;
    let mut end = start;
    loop {
        match p.current() {
            LT => open += 1,
            SHL => open += 2,
            GT => open -= 1,
            SEMI | L_BRACE | R_BRACE | EOF => break,
            _ => {}
        }
        end = p.current_range();
        p.bump();
        if open <= outer {
            break;
        }
    }
    let mut name = "Name".to_string();
    if p.at(COLON2) && p.nth(1) == IDENT {
        p.bump();
        name = p.nth_text(0).to_string();
        end = p.current_range();
        p.bump();
    }
    p.finish();
    p.error_at(
        TextRange::new(start.start(), end.end()),
        format!(
            "there is no `<Type as Trait>::{name}` in Ebe: an associated type is named through a type \
             parameter, as in `I::{name}`; write the type that the impl gives for `{name}`"
        ),
    );
}

// --- statements and blocks ------------------------------------------------------------------

fn block(p: &mut Parser) {
    p.enter();
    block_nested(p);
    p.leave();
}

fn block_nested(p: &mut Parser) {
    debug_assert!(p.at(L_BRACE));
    p.start(BLOCK_EXPR);
    p.bump();
    while !p.at(R_BRACE) && !p.at(EOF) {
        // An item keyword at statement level means the block was never closed.
        if p.at_any(&[FN_KW, STRUCT_KW, ENUM_KW, IMPL_KW, TRAIT_KW, USE_KW, PUB_KW, EXTERN_KW])
            || (p.at(UNCHECKED_KW) && p.nth(1) == FN_KW)
            || (p.at(HASH) && attrs_of_item(p))
        {
            break;
        }
        stmt(p);
    }
    p.expect(R_BRACE);
    p.finish();
}

fn is_block_like(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        BLOCK_EXPR
            | UNCHECKED_EXPR
            | CONST_BLOCK_EXPR
            | IF_EXPR
            | MATCH_EXPR
            | WHILE_EXPR
            | LOOP_EXPR
            | FOR_EXPR
    )
}

fn stmt(p: &mut Parser) {
    // `#[cfg(..)]` on a statement: the attributes are the first children of its node
    let mut only_allow = true;
    let attrs = if p.at(HASH) {
        let cp = p.checkpoint();
        while p.at(HASH) {
            only_allow &= attr(p);
        }
        Some(cp)
    } else {
        None
    };
    match p.current() {
        SEMI => {
            // stray semicolon: keep it as an empty expression statement
            p.start_after(attrs, EXPR_STMT);
            p.bump();
            p.finish();
        }
        LET_KW => {
            p.start_after(attrs, LET_STMT);
            p.bump();
            pattern(p);
            if p.eat(COLON) {
                type_(p);
            }
            if p.eat(EQ) {
                expr(p);
                // `let pattern = value else { .. };`
                if p.eat(ELSE_KW) {
                    block_or_error(p);
                }
            }
            p.expect(SEMI);
            p.finish();
        }
        CONST_KW if p.nth(1) != L_BRACE => {
            let cp = attrs.unwrap_or_else(|| p.checkpoint());
            const_(p, cp);
        }
        STATIC_KW => {
            p.error("a static cannot be declared inside a function; declare it in the file");
            p.skip_statement();
            if let Some(cp) = attrs {
                p.start_at(cp, ERROR);
                p.finish();
            }
        }
        DEFER_KW => {
            p.start_after(attrs, DEFER_STMT);
            p.bump();
            let kind = expr(p);
            if !kind.is_some_and(is_block_like) || p.at(SEMI) {
                p.expect(SEMI);
            }
            p.finish();
        }
        _ => {
            let cp = match attrs {
                Some(cp) => cp,
                None => p.checkpoint(),
            };
            let starts_block_like =
                matches!(p.current(), L_BRACE | IF_KW | MATCH_KW | WHILE_KW | LOOP_KW | FOR_KW)
                    || (matches!(p.current(), UNCHECKED_KW | CONST_KW) && p.nth(1) == L_BRACE)
                    || (p.at(LABEL) && p.nth(1) == COLON);
            let kind = if starts_block_like {
                // A block-like expression at statement level ends the statement; it does not
                // continue into a binary expression on the next line.
                atom(p, Restrictions::default())
            } else {
                expr(p)
            };
            let Some(kind) = kind else {
                // No expression could be parsed. Skip the offending token unless the block
                // loop knows how to continue from it, so that we always make progress.
                let resumable = p.at_any(STMT_RECOVERY) && !p.at_any(&[R_PAREN, R_BRACK, COMMA]);
                if !resumable {
                    p.start(ERROR);
                    p.bump();
                    p.finish();
                }
                if attrs.is_some() {
                    p.start_at(cp, ERROR);
                    p.finish();
                }
                return;
            };
            if p.at(R_BRACE) {
                // A tail expression stays a bare expression child of the block. `#[allow]`
                // never changes what code means, so it stays one under it too, with the
                // attributes as the children of the block before it.
                if attrs.is_none() || only_allow {
                    return;
                }
                if !is_block_like(kind) {
                    // left out, it would leave the block without its value
                    p.error_at(
                        p.prev_end_range(),
                        "an expression under an attribute cannot be the value of its block: end the statement with `;`",
                    );
                    p.start_at(cp, EXPR_STMT);
                    p.finish();
                    return;
                }
            }
            p.start_at(cp, EXPR_STMT);
            if is_block_like(kind) {
                p.eat(SEMI);
            } else {
                p.expect(SEMI);
            }
            p.finish();
        }
    }
}

// --- expressions ----------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Restrictions {
    /// Struct literals are not allowed (condition of `if`, `while`, `match`, `for`).
    no_struct: bool,
}

fn expr(p: &mut Parser) -> Option<SyntaxKind> {
    expr_bp(p, 0, Restrictions::default())
}

fn expr_no_struct(p: &mut Parser) -> Option<SyntaxKind> {
    expr_bp(p, 0, Restrictions { no_struct: true })
}

/// The binding powers of `&&`.
const LOGIC_AND_BP: (u8, u8) = (7, 8);

/// Returns (left binding power, right binding power, number of tokens in the operator).
fn binary_op(p: &Parser) -> Option<(u8, u8, usize)> {
    Some(match p.current() {
        EQ | PLUSEQ | MINUSEQ | STAREQ | SLASHEQ | PERCENTEQ | AMPEQ | PIPEEQ | CARETEQ | SHLEQ => {
            (2, 1, 1)
        }
        GT if p.at_shr_assign() => (2, 1, 3),
        PIPE2 => (5, 6, 1),
        AMP2 => (LOGIC_AND_BP.0, LOGIC_AND_BP.1, 1),
        EQ2 | NEQ | LT | LE | GE => (9, 10, 1),
        GT if p.at_shr() => (17, 18, 2),
        GT if p.at_ge() => (9, 10, 2),
        GT => (9, 10, 1),
        PIPE => (11, 12, 1),
        CARET => (13, 14, 1),
        AMP => (15, 16, 1),
        SHL => (17, 18, 1),
        PLUS | MINUS => (19, 20, 1),
        STAR | SLASH | PERCENT => (21, 22, 1),
        _ => return None,
    })
}

const RANGE_BP: (u8, u8) = (3, 4);
const CAST_BP: u8 = 23;
const PREFIX_BP: u8 = 25;

fn expr_bp(p: &mut Parser, min_bp: u8, r: Restrictions) -> Option<SyntaxKind> {
    p.enter();
    let result = expr_bp_nested(p, min_bp, r);
    p.leave();
    result
}

fn expr_bp_nested(p: &mut Parser, min_bp: u8, r: Restrictions) -> Option<SyntaxKind> {
    let cp = p.checkpoint();
    let mut kind = unary(p, r)?;
    loop {
        if p.at(AS_KW) {
            if CAST_BP < min_bp {
                break;
            }
            p.start_at(cp, CAST_EXPR);
            p.bump();
            type_(p);
            p.finish();
            kind = CAST_EXPR;
            continue;
        }
        if p.at(DOT2) || p.at(DOT2EQ) {
            if RANGE_BP.0 < min_bp {
                break;
            }
            p.start_at(cp, RANGE_EXPR);
            p.bump();
            // `a[n..]` has no end
            if !p.at(R_BRACK) {
                expr_bp(p, RANGE_BP.1, r);
            }
            p.finish();
            kind = RANGE_EXPR;
            continue;
        }
        let Some((l_bp, r_bp, n_tokens)) = binary_op(p) else { break };
        if l_bp < min_bp {
            break;
        }
        p.start_at(cp, BIN_EXPR);
        for _ in 0..n_tokens {
            p.bump();
        }
        if expr_bp(p, r_bp, r).is_none() {
            // error already reported by `atom`
        }
        p.finish();
        kind = BIN_EXPR;
    }
    Some(kind)
}

fn unary(p: &mut Parser, r: Restrictions) -> Option<SyntaxKind> {
    match p.current() {
        MINUS | BANG | STAR => {
            p.start(PREFIX_EXPR);
            p.bump();
            expr_bp(p, PREFIX_BP, r);
            p.finish();
            Some(PREFIX_EXPR)
        }
        AMP => {
            p.start(REF_EXPR);
            p.bump();
            p.eat(MUT_KW);
            expr_bp(p, PREFIX_BP, r);
            p.finish();
            Some(REF_EXPR)
        }
        // `&&x`, which the lexer reads as one token: a reference to a reference
        AMP2 => {
            p.start(REF_EXPR);
            p.start(REF_EXPR);
            p.bump();
            p.eat(MUT_KW);
            expr_bp(p, PREFIX_BP, r);
            p.finish();
            p.finish();
            Some(REF_EXPR)
        }
        _ => postfix(p, r),
    }
}

fn postfix(p: &mut Parser, r: Restrictions) -> Option<SyntaxKind> {
    let cp = p.checkpoint();
    let mut kind = atom(p, r)?;
    loop {
        match p.current() {
            L_PAREN => {
                p.start_at(cp, CALL_EXPR);
                arg_list(p);
                p.finish();
                kind = CALL_EXPR;
            }
            DOT if p.nth(1) == AWAIT_KW => p.await_suffix(),
            DOT => {
                let is_method = p.nth(1) == IDENT
                    && (p.nth(2) == L_PAREN || (p.nth(2) == COLON2 && p.nth(3) == LT));
                if is_method {
                    p.start_at(cp, METHOD_CALL_EXPR);
                    p.bump();
                    p.name_ref();
                    if p.at(COLON2) {
                        p.bump();
                        generic_args(p);
                    }
                    if p.at(L_PAREN) {
                        arg_list(p);
                    } else {
                        p.error("expected an argument list");
                    }
                    p.finish();
                    kind = METHOD_CALL_EXPR;
                } else {
                    p.start_at(cp, FIELD_EXPR);
                    p.bump();
                    if p.at(IDENT) {
                        p.name_ref();
                    } else if p.at(INT) {
                        // `pair.0`
                        p.start(NAME_REF);
                        p.bump();
                        p.finish();
                    } else {
                        p.error("expected a field or method name");
                    }
                    p.finish();
                    kind = FIELD_EXPR;
                }
            }
            L_BRACK => {
                p.start_at(cp, INDEX_EXPR);
                p.bump();
                if p.at(DOT2) || p.at(DOT2EQ) {
                    // `a[..n]` has no start
                    p.start(RANGE_EXPR);
                    p.bump();
                    if !p.at(R_BRACK) {
                        expr_bp(p, RANGE_BP.1, Restrictions::default());
                    }
                    p.finish();
                } else {
                    expr(p);
                }
                p.expect(R_BRACK);
                p.finish();
                kind = INDEX_EXPR;
            }
            QUESTION => {
                p.start_at(cp, TRY_EXPR);
                p.bump();
                p.finish();
                kind = TRY_EXPR;
            }
            _ => break,
        }
    }
    Some(kind)
}

fn arg_list(p: &mut Parser) {
    p.start(ARG_LIST);
    p.bump(); // (
    while !p.at(R_PAREN) && !p.at(EOF) {
        if expr(p).is_none() {
            break;
        }
        if !p.eat(COMMA) && !p.at(R_PAREN) {
            p.error_at(p.prev_end_range(), "expected `,` or `)`");
            break;
        }
    }
    p.expect(R_PAREN);
    p.finish();
}

fn looks_like_struct_literal(p: &Parser) -> bool {
    debug_assert!(p.at(L_BRACE));
    // the first field may be under attributes: `Config { #[cfg(..)] port: 80, .. }`
    let first = if p.nth(1) == HASH {
        match after_attrs(p, 1) {
            Some(i) => i,
            None => return false,
        }
    } else {
        1
    };
    matches!(p.nth(first), R_BRACE | DOT2)
        || (p.nth(first) == IDENT && matches!(p.nth(first + 1), COLON | COMMA | R_BRACE))
}

fn atom(p: &mut Parser, r: Restrictions) -> Option<SyntaxKind> {
    let kind = match p.current() {
        IDENT if matches!(p.nth_text(0), "unsafe" | "move" | "try" | "yield" | "box") => {
            match p.foreign_expression(r) {
                Some(kind) => kind,
                None => name_expr(p, r),
            }
        }
        IDENT | SELF_KW | SELF_TYPE_KW => name_expr(p, r),
        ERROR_TOKEN => match p.foreign_string() {
            Some(kind) => kind,
            None => {
                p.error("expected an expression");
                return None;
            }
        },
        LT => match p.qualified_path() {
            Some(kind) => kind,
            None => {
                p.error("expected an expression");
                return None;
            }
        },
        ASYNC_KW if let Some(kind) = p.async_expression(r) => kind,
        INT | FLOAT | STRING | CSTRING | CHAR | BYTE | TRUE_KW | FALSE_KW => {
            p.start(LITERAL);
            p.bump();
            p.finish();
            LITERAL
        }
        L_PAREN => {
            if p.nth(1) == R_PAREN {
                p.start(UNIT_EXPR);
                p.bump();
                p.bump();
                p.finish();
                UNIT_EXPR
            } else {
                let cp = p.checkpoint();
                p.bump();
                expr(p);
                let mut kind = PAREN_EXPR;
                // a comma makes it a tuple: `(a, b)`
                while p.eat(COMMA) {
                    kind = TUPLE_EXPR;
                    if p.at(R_PAREN) {
                        break;
                    }
                    if expr(p).is_none() {
                        break;
                    }
                }
                p.expect(R_PAREN);
                p.start_at(cp, kind);
                p.finish();
                kind
            }
        }
        // `|a, b| a + b`
        PIPE | PIPE2 => {
            p.start(CLOSURE_EXPR);
            if !p.eat(PIPE2) {
                p.bump();
                while !p.at(PIPE) && !p.at(EOF) {
                    if p.closure_pattern() {
                        if !p.eat(COMMA) {
                            break;
                        }
                        continue;
                    }
                    p.start(CLOSURE_PARAM);
                    p.eat(MUT_KW);
                    let named = p.name();
                    if p.eat(COLON) {
                        type_(p);
                    }
                    p.finish();
                    if !named || !p.eat(COMMA) {
                        break;
                    }
                }
                p.expect(PIPE);
            }
            if p.at(ARROW) {
                // a stated result type needs a block for the body
                p.start(RET_TYPE);
                p.bump();
                type_(p);
                p.finish();
                block_or_error(p);
            } else {
                expr_bp(p, 0, r);
            }
            p.finish();
            CLOSURE_EXPR
        }
        L_BRACK => {
            p.start(ARRAY_EXPR);
            p.bump();
            while !p.at(R_BRACK) && !p.at(EOF) {
                if expr(p).is_none() {
                    break;
                }
                if p.eat(SEMI) {
                    expr(p);
                    break;
                }
                if !p.eat(COMMA) && !p.at(R_BRACK) {
                    p.error_at(p.prev_end_range(), "expected `,` or `]`");
                    break;
                }
            }
            p.expect(R_BRACK);
            p.finish();
            ARRAY_EXPR
        }
        L_BRACE => {
            block(p);
            BLOCK_EXPR
        }
        UNCHECKED_KW if p.nth(1) == L_BRACE => {
            p.start(UNCHECKED_EXPR);
            p.bump();
            block(p);
            p.finish();
            UNCHECKED_EXPR
        }
        CONST_KW if p.nth(1) == L_BRACE => {
            p.start(CONST_BLOCK_EXPR);
            p.bump();
            block(p);
            p.finish();
            CONST_BLOCK_EXPR
        }
        IF_KW => {
            if_expr(p);
            IF_EXPR
        }
        MATCH_KW => {
            match_expr(p);
            MATCH_EXPR
        }
        WHILE_KW | LOOP_KW | FOR_KW => loop_expr(p),
        LABEL if p.nth(1) == COLON && matches!(p.nth(2), WHILE_KW | LOOP_KW | FOR_KW) => {
            loop_expr(p)
        }
        LABEL => {
            p.error("a label goes before `loop`, `while` or `for`: `'outer: loop { .. }`");
            p.start(ERROR);
            p.bump();
            p.eat(COLON);
            p.finish();
            return None;
        }
        RETURN_KW => {
            p.start(RETURN_EXPR);
            p.bump();
            if !p.at_any(&[SEMI, R_BRACE, R_PAREN, R_BRACK, COMMA, EOF]) {
                expr_bp(p, 0, r);
            }
            p.finish();
            RETURN_EXPR
        }
        BREAK_KW => {
            p.start(BREAK_EXPR);
            p.bump();
            p.eat(LABEL);
            // `break value`, out of a `loop`
            if !p.at_any(&[SEMI, R_BRACE, R_PAREN, R_BRACK, COMMA, FAT_ARROW, EOF]) {
                expr_bp(p, 0, r);
            }
            p.finish();
            BREAK_EXPR
        }
        CONTINUE_KW => {
            p.start(CONTINUE_EXPR);
            p.bump();
            p.eat(LABEL);
            p.finish();
            CONTINUE_EXPR
        }
        ASYNC_KW | AWAIT_KW => {
            p.reserved_word();
            ERROR
        }
        // `a && let P = b`: the whole `let` is passed over, so that this is the only error
        LET_KW if p.after(AMP2) => {
            p.chained_let(crate::LET_CHAIN, r);
            ERROR
        }
        LET_KW if p.after(PIPE2) => {
            p.chained_let(crate::LET_ALTERNATIVE, r);
            ERROR
        }
        _ => {
            p.error("expected an expression");
            return None;
        }
    };
    Some(kind)
}

/// A path, or a struct literal that starts with one.
fn name_expr(p: &mut Parser, r: Restrictions) -> SyntaxKind {
    let cp = p.checkpoint();
    p.start(PATH_EXPR);
    path(p, PathMode::Expr);
    p.finish();
    if p.at(BANG)
        && let Some(kind) = p.macro_call(cp)
    {
        return kind;
    }
    // `for i in 0..Range { lo: 1, hi: 4 }.count() {`: no block starts with `name:`
    let literal_in_head = r.no_struct && p.at(L_BRACE) && p.nth(1) == IDENT && p.nth(2) == COLON;
    if literal_in_head {
        p.error(
            "a struct literal cannot stand here, before the `{` of a block; put it in parentheses: `(Point { x: 1 })`",
        );
    }
    if p.at(L_BRACE) && (!r.no_struct || literal_in_head) && looks_like_struct_literal(p) {
        p.start_at(cp, STRUCT_EXPR);
        struct_expr_fields(p);
        p.finish();
        STRUCT_EXPR
    } else {
        PATH_EXPR
    }
}

/// `loop`, `while` and `for`, each with a label in front if it has one: `'outer: loop { .. }`.
fn loop_expr(p: &mut Parser) -> SyntaxKind {
    let keyword = if p.at(LABEL) { p.nth(2) } else { p.current() };
    let kind = match keyword {
        WHILE_KW => WHILE_EXPR,
        FOR_KW => FOR_EXPR,
        _ => LOOP_EXPR,
    };
    p.start(kind);
    if p.eat(LABEL) {
        p.expect(COLON);
    }
    p.bump();
    match kind {
        WHILE_EXPR => {
            if p.at(LET_KW) {
                p.start(LET_COND);
                p.bump();
                pattern(p);
                if p.expect(EQ) {
                    expr_no_struct(p);
                }
                p.finish();
            } else {
                expr_no_struct(p);
            }
        }
        FOR_EXPR => {
            pattern(p);
            if p.expect(IN_KW) {
                expr_no_struct(p);
            }
        }
        _ => {}
    }
    block_or_error(p);
    p.finish();
    kind
}

fn block_or_error(p: &mut Parser) {
    if p.at(L_BRACE) {
        block(p);
    } else {
        p.error("expected `{`");
    }
}

fn if_expr(p: &mut Parser) {
    p.start(IF_EXPR);
    p.bump(); // if
    if p.at(LET_KW) {
        p.start(LET_COND);
        p.bump();
        pattern(p);
        if p.expect(EQ) {
            expr_no_struct(p);
        }
        p.finish();
    } else {
        expr_no_struct(p);
    }
    block_or_error(p);
    if p.eat(ELSE_KW) {
        if p.at(IF_KW) {
            if_expr(p);
        } else {
            block_or_error(p);
        }
    }
    p.finish();
}

fn match_expr(p: &mut Parser) {
    p.start(MATCH_EXPR);
    p.bump(); // match
    expr_no_struct(p);
    if p.at(L_BRACE) {
        p.start(MATCH_ARM_LIST);
        p.bump();
        while !p.at(R_BRACE) && !p.at(EOF) {
            if p.at(LET_KW) || if p.at(HASH) { attrs_of_item(p) } else { p.at_any(ITEM_START) } {
                break;
            }
            p.start(MATCH_ARM);
            // `#[cfg(..)]` on an arm
            while p.at(HASH) {
                attr(p);
            }
            let pat_ok = pattern(p);
            if !pat_ok && !p.at(FAT_ARROW) {
                p.finish();
                if !p.at_any(STMT_RECOVERY) {
                    p.start(ERROR);
                    p.bump();
                    p.finish();
                    continue;
                }
                if p.at(COMMA) || p.at(SEMI) {
                    p.start(ERROR);
                    p.bump();
                    p.finish();
                    continue;
                }
                break;
            }
            if !p.let_guard() && p.at(IF_KW) {
                p.start(MATCH_GUARD);
                p.bump();
                expr(p);
                p.finish();
            }
            let mut body = None;
            if p.expect(FAT_ARROW) {
                body = expr(p);
            }
            let has_comma = p.eat(COMMA);
            p.finish();
            if !has_comma && !p.at(R_BRACE) && !body.is_some_and(is_block_like) {
                p.error_at(p.prev_end_range(), "expected `,`");
                if body.is_none() {
                    break;
                }
            }
        }
        p.expect(R_BRACE);
        p.finish();
    } else {
        p.error("expected `{`");
    }
    p.finish();
}

fn struct_expr_fields(p: &mut Parser) {
    p.start(STRUCT_EXPR_FIELD_LIST);
    p.bump(); // {
    while !p.at(R_BRACE) && !p.at(EOF) {
        if p.at(DOT2) {
            // `..base` takes the fields not named from another value; nothing may follow it
            p.start(STRUCT_EXPR_BASE);
            p.bump();
            expr(p);
            p.finish();
            if p.at(COMMA) {
                p.error("`..base` must come last, without a comma after it");
                p.bump();
            }
            break;
        }
        if !p.at(IDENT) && !(p.at(HASH) && after_attrs(p, 0).is_some_and(|i| p.nth(i) == IDENT)) {
            p.error_recover("expected a field name", STMT_RECOVERY);
            break;
        }
        p.start(STRUCT_EXPR_FIELD);
        // `#[cfg(..)]` on a field
        while p.at(HASH) {
            attr(p);
        }
        p.name_ref();
        if p.eat(COLON) {
            expr(p);
        }
        p.finish();
        if !p.eat(COMMA) && !p.at(R_BRACE) {
            p.error_at(p.prev_end_range(), "expected `,` or `}`");
            break;
        }
    }
    p.expect(R_BRACE);
    p.finish();
}

// --- patterns -------------------------------------------------------------------------------

/// A pattern, or several alternatives separated by `|`.
fn pattern(p: &mut Parser) -> bool {
    let cp = p.checkpoint();
    if !single_pattern(p) {
        return false;
    }
    if p.at(PIPE) {
        while p.eat(PIPE) {
            if !single_pattern(p) {
                break;
            }
        }
        p.start_at(cp, OR_PAT);
        p.finish();
    }
    true
}

/// A literal in a pattern, with its sign. Returns false when there is none here.
fn literal_pattern(p: &mut Parser) -> bool {
    match p.current() {
        INT | FLOAT | STRING | CHAR | BYTE | TRUE_KW | FALSE_KW => {
            p.start(LITERAL_PAT);
            p.bump();
            p.finish();
            true
        }
        MINUS if matches!(p.nth(1), INT | FLOAT) => {
            p.start(LITERAL_PAT);
            p.bump();
            p.bump();
            p.finish();
            true
        }
        _ => false,
    }
}

/// Parse a constant name or path as the end of a range pattern (`0..=LIMIT`, `0..=Foo::MAX`).
fn range_const_end(p: &mut Parser) {
    if p.at(IDENT) && p.nth(1) != COLON2 {
        p.start(IDENT_PAT);
        p.name();
        p.finish();
    } else {
        p.start(PATH_PAT);
        path(p, PathMode::Plain);
        p.finish();
    }
}

/// Whether a literal pattern can start with a token of this kind.
fn literal_start(kind: SyntaxKind) -> bool {
    matches!(kind, INT | FLOAT | STRING | CHAR | BYTE | TRUE_KW | FALSE_KW | MINUS)
}

/// The patterns of a tuple or of a variant, from the `(` to the `)`, and the kind of the
/// node they are: `kind`, or a pattern that matches anything if `..` leaves some of them out,
/// which would otherwise be one with too few values.
fn parenthesized_patterns(p: &mut Parser, kind: SyntaxKind) -> SyntaxKind {
    let mut rest = false;
    p.bump();
    while !p.at(R_PAREN) && !p.at(EOF) {
        rest |= p.at(DOT2) && matches!(p.nth(1), COMMA | R_PAREN);
        if !pattern(p) {
            break;
        }
        if !p.eat(COMMA) && !p.at(R_PAREN) {
            p.error_at(p.prev_end_range(), "expected `,` or `)`");
            break;
        }
    }
    p.expect(R_PAREN);
    if rest { WILDCARD_PAT } else { kind }
}

fn single_pattern(p: &mut Parser) -> bool {
    p.enter();
    let result = single_pattern_nested(p);
    p.leave();
    result
}

fn single_pattern_nested(p: &mut Parser) -> bool {
    if p.foreign_pattern() {
        return true;
    }
    match p.current() {
        UNDERSCORE => {
            p.start(WILDCARD_PAT);
            p.bump();
            p.finish();
        }
        L_PAREN => {
            let cp = p.checkpoint();
            let kind = parenthesized_patterns(p, TUPLE_PAT);
            p.start_at(cp, kind);
            p.finish();
        }
        INT | FLOAT | STRING | CHAR | BYTE | TRUE_KW | FALSE_KW | MINUS => {
            let cp = p.checkpoint();
            if !literal_pattern(p) {
                p.error("expected a pattern");
                return false;
            }
            // `1..=9`, `'a'..'z'`, `0..=LIMIT`
            if p.at(DOT2) || p.at(DOT2EQ) {
                p.bump();
                if matches!(p.current(), IDENT | SELF_TYPE_KW) {
                    range_const_end(p);
                } else if !literal_pattern(p) {
                    p.error("expected the end of the range");
                }
                p.start_at(cp, RANGE_PAT);
                p.finish();
            }
        }
        L_BRACK => {
            p.error_once("array patterns are not supported; index the array (`a[0]`) or compare it with `==`");
            p.skip_brackets();
        }
        ASYNC_KW | AWAIT_KW => p.reserved_word(),
        MUT_KW => {
            p.start(IDENT_PAT);
            p.bump();
            p.name();
            p.finish();
        }
        IDENT | SELF_TYPE_KW => {
            let simple = p.at(IDENT) && !matches!(p.nth(1), COLON2 | L_PAREN | L_BRACE);
            let cp = p.checkpoint();
            if simple {
                p.start(IDENT_PAT);
                p.name();
                p.finish();
            } else {
                path(p, PathMode::Plain);
                // `Some::<i32>(v)`, `Option::<i32>::Some(v)`
                if p.at(COLON2) && p.nth(1) == LT {
                    p.error_once("type arguments cannot be written in a pattern; the type of the matched value gives them");
                    p.start(ERROR);
                    p.bump();
                    generic_args(p);
                    while p.at(COLON2) && p.nth(1) == IDENT {
                        p.bump();
                        p.bump();
                    }
                    p.finish();
                }
            }
            // `LOW..=9`, `LOW..=HIGH`
            if (p.at(DOT2) || p.at(DOT2EQ))
                && (literal_start(p.nth(1)) || matches!(p.nth(1), IDENT | SELF_TYPE_KW))
            {
                if !simple {
                    p.start_at(cp, PATH_PAT);
                    p.finish();
                }
                p.bump();
                if matches!(p.current(), IDENT | SELF_TYPE_KW) {
                    range_const_end(p);
                } else if !literal_pattern(p) {
                    p.error("expected the end of the range");
                }
                p.start_at(cp, RANGE_PAT);
                p.finish();
                return true;
            }
            if simple {
                return true;
            }
            if p.at(L_PAREN) {
                let kind = parenthesized_patterns(p, TUPLE_STRUCT_PAT);
                p.start_at(cp, kind);
                p.finish();
            } else if p.at(L_BRACE) {
                p.start_at(cp, RECORD_PAT);
                p.bump();
                while !p.at(R_BRACE) && !p.at(EOF) {
                    if p.at(DOT2) {
                        p.start(REST_PAT);
                        p.bump();
                        p.finish();
                    } else if p.at(IDENT) || p.at(MUT_KW) {
                        p.field_binding_word();
                        p.start(RECORD_PAT_FIELD);
                        p.name_ref();
                        if p.eat(COLON) {
                            pattern(p);
                        }
                        p.finish();
                    } else {
                        p.error("expected a field pattern");
                        break;
                    }
                    if !p.eat(COMMA) && !p.at(R_BRACE) {
                        p.error_at(p.prev_end_range(), "expected `,` or `}`");
                        break;
                    }
                }
                p.expect(R_BRACE);
                p.finish();
            } else {
                p.start_at(cp, PATH_PAT);
                p.finish();
            }
        }
        _ => {
            p.error("expected a pattern");
            return false;
        }
    }
    true
}
