//! Constructs of other languages, mostly Rust, that Ebe does not have. Each is recognized
//! where it stands, reported once with what to write instead, and passed over so that the
//! rest of the file parses as if the Ebe form had been written.
//!
//! Everything here applies only to text that is not Ebe, so a word such as `mod` or `move`
//! is still a name wherever a name can stand. The tokens of a construct stay in the tree,
//! in `ERROR` nodes, which the checker does not read.

use rowan::{TextRange, TextSize};

use super::{LOGIC_AND_BP, Restrictions};
use super::{Parser, PathMode, expr_bp, generic_args, path, pattern, type_};
use crate::kind::SyntaxKind::{self, *};
use crate::{Foreign, SyntaxError};

/// A construct that is reported once although it can occur many times.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Topic {
    /// Once in each item: the lifetimes of an item are one mistake.
    Lifetime,
    /// Once in each item: `pub(..)`.
    Visibility,
    /// Once in the file, as are the two below.
    Async,
    Await,
    RawName,
}

/// How far a lookahead goes. Each step counts the tokens from the current one, and some run at
/// every token of a broken file.
const LOOKAHEAD: usize = 64;

/// The functions Ebe has under the names of Rust's macros.
const MACRO_FUNCTIONS: &[&str] = &[
    "println",
    "print",
    "eprintln",
    "eprint",
    "format",
    "panic",
    "assert",
    "assert_eq",
    "assert_ne",
    "todo",
    "unreachable",
    "const_assert",
    "include_str",
    "include_bytes",
];

/// What the checker says of a name that a construct passed over would have brought in.
fn missing_name(name: &str) -> Vec<String> {
    let mut out: Vec<String> = ["", "type ", "type or package ", "trait "]
        .map(|what| format!("cannot find {what}`{name}`"))
        .into();
    out.extend([format!("unknown package `{name}`"), format!("`{name}::")]);
    out
}

/// What the checker says of the names that only skipped text used.
fn unused() -> [String; 2] {
    ["unused ".into(), "does not need to be `mut`".into()]
}

impl Parser<'_> {
    // --- reporting ----------------------------------------------------------------------------

    /// Report a construct over `range`. The returned index takes the edits and the rest with
    /// `edit`, `hides` and `partial`; there is none in code that is nested too deeply.
    pub(super) fn foreign(
        &mut self,
        range: TextRange,
        message: impl Into<String>,
    ) -> Option<usize> {
        if self.deep.is_some() {
            return None;
        }
        self.errors.push(SyntaxError {
            message: message.into(),
            range,
            foreign: Some(Box::default()),
        });
        Some(self.errors.len() - 1)
    }

    /// Like `foreign`, for a construct reported once: later ones get the first one's index,
    /// so that its fix covers them all.
    pub(super) fn foreign_once(
        &mut self,
        topic: Topic,
        range: TextRange,
        message: &str,
    ) -> Option<usize> {
        if let Some((_, index)) = self.reported_once.iter().find(|(t, _)| *t == topic) {
            return Some(*index);
        }
        let index = self.foreign(range, message)?;
        self.reported_once.push((topic, index));
        Some(index)
    }

    /// The topics that are reported once in each item are new at the next one.
    pub(super) fn next_item(&mut self) {
        self.reported_once.retain(|(t, _)| !matches!(t, Topic::Lifetime | Topic::Visibility));
    }

    fn detail(&mut self, index: Option<usize>) -> Option<&mut Foreign> {
        self.errors.get_mut(index?)?.foreign.as_deref_mut()
    }

    /// One replacement of the fix.
    pub(super) fn edit(&mut self, index: Option<usize>, range: TextRange, text: impl Into<String>) {
        if let Some(detail) = self.detail(index) {
            detail.edits.push((range, text.into()));
        }
    }

    /// The checker's messages that would only follow from this construct.
    fn hides(&mut self, index: Option<usize>, messages: impl IntoIterator<Item = String>) {
        if let Some(detail) = self.detail(index) {
            detail.hides.extend(messages);
        }
    }

    /// Like `hides`, for messages that name nothing: only the item of the error is quiet.
    fn hides_here(&mut self, index: Option<usize>, messages: impl IntoIterator<Item = String>) {
        if let Some(detail) = self.detail(index) {
            detail.local.extend(messages);
        }
    }

    /// The tree does not mean what was written, so what the checker says of the rest of the
    /// function cannot be trusted.
    fn partial(&mut self, index: Option<usize>) {
        if let Some(detail) = self.detail(index) {
            detail.partial = true;
        }
    }

    // --- tokens -------------------------------------------------------------------------------

    fn nth_range(&self, n: usize) -> TextRange {
        match self.nth_index(n) {
            Some(i) => self.token_range(i),
            None => self.current_range(),
        }
    }

    pub(super) fn token_range(&self, i: usize) -> TextRange {
        TextRange::new(TextSize::from(self.offsets[i]), TextSize::from(self.offsets[i + 1]))
    }

    pub(super) fn token_text(&self, i: usize) -> &str {
        &self.text[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }

    /// The text of the n-th significant token from here.
    pub(super) fn nth_text(&self, n: usize) -> &str {
        self.nth_index(n).map_or("", |i| self.token_text(i))
    }

    fn nth_word(&self, n: usize, word: &str) -> bool {
        self.nth(n) == IDENT && self.nth_text(n) == word
    }

    /// The end of the last significant token that was taken.
    pub(super) fn last_end(&self) -> TextSize {
        self.prev_end_range().start()
    }

    fn since(&self, start: TextSize) -> TextRange {
        TextRange::new(start, self.last_end().max(start))
    }

    fn slice(&self, range: TextRange) -> &str {
        &self.text[range]
    }

    /// A range with the white space that follows it.
    fn with_space(&self, range: TextRange) -> TextRange {
        let rest = &self.text[usize::from(range.end())..];
        let space = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        TextRange::new(range.start(), range.end() + TextSize::from(space as u32))
    }

    /// What to delete to take `range` out of a list separated by commas.
    fn list_entry(&self, range: TextRange) -> TextRange {
        let after = &self.text[usize::from(range.end())..];
        if let Some(rest) = after.trim_start().strip_prefix(',') {
            let end = self.text.len() - rest.trim_start_matches([' ', '\t']).len();
            return TextRange::new(range.start(), TextSize::from(end as u32));
        }
        match self.text[..usize::from(range.start())].trim_end().strip_suffix(',') {
            Some(before) => TextRange::new(TextSize::from(before.len() as u32), range.end()),
            None => range,
        }
    }

    /// Take the current token as one of another kind: `unsafe` as `unchecked`.
    fn bump_as(&mut self, kind: SyntaxKind) {
        self.eat_trivia();
        if self.pos < self.tokens.len() && self.deep.is_none() {
            let text =
                &self.text[self.offsets[self.pos] as usize..self.offsets[self.pos + 1] as usize];
            self.builder.token(kind.into(), text);
            self.advance();
        }
    }

    /// Put the next `n` tokens into an error node.
    pub(super) fn skip(&mut self, n: usize) {
        if self.at(EOF) {
            return;
        }
        self.start(ERROR);
        for _ in 0..n {
            self.bump();
        }
        self.finish();
    }

    /// Whether the word is used as a name somewhere in the file, which makes it one here.
    fn is_a_name(&self, word: &str) -> bool {
        let mut before = EOF;
        let mut found = false;
        for (i, t) in self.tokens.iter().enumerate() {
            if t.kind.is_trivia() {
                continue;
            }
            if found && t.kind == COLON {
                return true;
            }
            found = t.kind == IDENT && self.token_text(i) == word;
            if found && matches!(before, LET_KW | MUT_KW | FN_KW | STRUCT_KW) {
                return true;
            }
            before = t.kind;
        }
        false
    }

    /// Pass over `<..>`, counting the angle brackets.
    fn skip_angles(&mut self) {
        let mut level = 0i32;
        self.start(ERROR);
        while !self.at(EOF) && !self.at_any(&[L_BRACE, SEMI]) {
            match self.current() {
                LT => level += 1,
                SHL => level += 2,
                GT => level -= 1,
                _ => {}
            }
            self.bump();
            if level <= 0 {
                break;
            }
        }
        self.finish();
    }

    /// Pass over what an item of an unknown shape holds: up to its `;`, or through its braces.
    fn skip_item(&mut self) {
        let mut level = 0usize;
        self.start(ERROR);
        while !self.at(EOF) {
            let kind = self.current();
            match kind {
                L_PAREN | L_BRACK | L_BRACE => level += 1,
                R_PAREN | R_BRACK | R_BRACE => level = level.saturating_sub(1),
                _ => {}
            }
            self.bump();
            if level == 0 && matches!(kind, SEMI | R_BRACE) {
                break;
            }
        }
        self.finish();
    }

    /// Pass over one trait of a bound, with its arguments: `Iterator<Item = T>`, `'a`,
    /// `Fn(i32) -> i32`.
    fn skip_bound(&mut self) {
        self.eat(QUESTION);
        if self.at(FOR_KW) && self.nth(1) == LT {
            self.bump();
            self.skip_angles();
        }
        if self.eat(LABEL) {
            return;
        }
        while self.at(IDENT) || self.at(COLON2) {
            self.bump();
        }
        if self.at(LT) {
            self.skip_angles();
        } else if self.at(L_PAREN) {
            self.skip_brackets();
            if self.at(ARROW) {
                self.bump();
                self.start(ERROR);
                type_(self);
                self.finish();
            }
        }
    }

    // --- lifetimes ----------------------------------------------------------------------------

    fn lifetime_error(&mut self, range: TextRange) -> Option<usize> {
        self.foreign_once(
            Topic::Lifetime,
            range,
            "Ebe has no lifetimes; leave them out and write `&T`, `str` or `[T]`",
        )
    }

    /// `<'a, 'b: 'a>`, a list that holds nothing but lifetimes: all of it is passed over, so
    /// that the tree is the one of the item without it.
    pub(super) fn lifetime_list(&mut self) -> bool {
        if !self.at(LT) || self.nth(1) != LABEL {
            return false;
        }
        let mut n = 1;
        while n < LOOKAHEAD && matches!(self.nth(n), LABEL | COLON | PLUS | COMMA) {
            n += 1;
        }
        if self.nth(n) != GT {
            return false;
        }
        let range = TextRange::new(self.current_range().start(), self.nth_range(n).end());
        let index = self.lifetime_error(self.nth_range(1));
        self.edit(index, range, "");
        self.skip(n + 1);
        true
    }

    /// `'a` or `'a: 'b` among other generic parameters or arguments.
    pub(super) fn lifetime_entry(&mut self) -> bool {
        if !self.at(LABEL) {
            return false;
        }
        let start = self.current_range().start();
        let index = self.lifetime_error(self.current_range());
        self.start(ERROR);
        self.bump();
        if self.eat(COLON) {
            while self.eat(LABEL) && self.eat(PLUS) {}
        }
        let range = self.list_entry(self.since(start));
        self.eat(COMMA);
        self.finish();
        self.edit(index, range, "");
        true
    }

    /// `&'a T`, `&'a str`, `&'a [T]`. A `str` and a slice are references already, so the `&`
    /// goes with the lifetime.
    pub(super) fn lifetime_reference(&mut self) -> bool {
        if !self.at(AMP) || self.nth(1) != LABEL {
            return false;
        }
        let index = self.lifetime_error(self.nth_range(1));
        if self.nth(2) == L_BRACK || self.nth_word(2, "str") {
            let range = TextRange::new(self.current_range().start(), self.nth_range(2).start());
            self.edit(index, range, "");
            self.skip(2);
            type_(self);
        } else {
            let range = self.with_space(self.nth_range(1));
            self.edit(index, range, "");
            self.start(super::REF_TYPE);
            self.bump();
            self.skip(1);
            self.eat(MUT_KW);
            type_(self);
            self.finish();
        }
        true
    }

    /// `&'a self` and `&'a mut self`.
    pub(super) fn lifetime_of_self(&mut self) {
        if self.at(LABEL) {
            let range = self.current_range();
            let index = self.lifetime_error(range);
            let range = self.with_space(range);
            self.edit(index, range, "");
            self.skip(1);
        }
    }

    /// `+ 'a` after a bound, or a bound that is only a lifetime, `T: 'static`.
    pub(super) fn lifetime_bound(&mut self) -> bool {
        if !self.at(LABEL) {
            return false;
        }
        let range = self.current_range();
        let index = self.lifetime_error(range);
        // with its `+` when it has one, else with the `:` of the bound
        let before = self.text[..usize::from(range.start())].trim_end();
        let after = self.text[usize::from(range.end())..].trim_start().starts_with('+');
        let mut removed = self.with_space(range);
        if !after && let Some(before) = before.strip_suffix(['+', ':']) {
            removed = TextRange::new(TextSize::from(before.trim_end().len() as u32), range.end());
        }
        self.edit(index, removed, "");
        self.skip(1);
        true
    }

    /// `T: 'a` and `'a: 'b` in a `where` clause, predicates that say nothing but lifetimes:
    /// the whole of one is left out, and the `where` with the only one.
    pub(super) fn lifetime_predicate(&mut self) -> bool {
        if !matches!(self.current(), IDENT | LABEL) || self.nth(1) != COLON || self.nth(2) != LABEL
        {
            return false;
        }
        let mut n = 2;
        while n < LOOKAHEAD && matches!(self.nth(n), LABEL | PLUS) {
            n += 1;
        }
        if !matches!(self.nth(n), COMMA | L_BRACE | SEMI) {
            return false;
        }
        let only = self.after(WHERE_KW)
            && (self.nth(n) != COMMA || matches!(self.nth(n + 1), L_BRACE | SEMI));
        let range = TextRange::new(self.current_range().start(), self.nth_range(n - 1).end());
        let index = self.lifetime_error(self.nth_range(2));
        let removed = if only {
            let before = self.text[..usize::from(range.start())].trim_end();
            let before = before.strip_suffix("where").unwrap_or(before).trim_end();
            let end = if self.nth(n) == COMMA { self.nth_range(n).end() } else { range.end() };
            TextRange::new(TextSize::from(before.len() as u32), end)
        } else {
            self.list_entry(range)
        };
        self.edit(index, removed, "");
        self.skip(n);
        true
    }

    /// `for<'a>` before a bound.
    pub(super) fn higher_ranked(&mut self) {
        if self.at(FOR_KW) && self.nth(1) == LT {
            let start = self.current_range().start();
            let index = self.lifetime_error(self.current_range());
            self.skip(1);
            self.skip_angles();
            let range = self.with_space(self.since(start));
            self.edit(index, range, "");
        }
    }

    // --- closure traits and `impl Trait` ------------------------------------------------------

    fn at_fn_trait(&self, n: usize) -> bool {
        self.nth(n) == IDENT
            && matches!(self.nth_text(n), "Fn" | "FnMut" | "FnOnce")
            && self.nth(n + 1) == L_PAREN
    }

    /// `Fn(A) -> R`, with `dyn` or `impl` before it: read as the closure type `|A| -> R`,
    /// which has the same shape.
    fn closure_trait(&mut self, bound: bool) -> bool {
        let words = usize::from(
            matches!(self.current(), DYN_KW) || self.at_word("impl") || self.at(IMPL_KW),
        );
        if !self.at_fn_trait(words) {
            return false;
        }
        let once = self.nth_text(words) == "FnOnce";
        let start = self.current_range().start();
        let index = self.foreign(self.current_range(), "");
        self.skip(words);
        self.start(super::CLOSURE_TYPE);
        self.bump_as(IDENT);
        self.bump(); // (
        let mut params = Vec::new();
        while !self.at(R_PAREN) && !self.at(EOF) {
            let from = self.current_range().start();
            if !type_(self) {
                break;
            }
            params.push(self.slice(self.since(from)).to_string());
            if !self.eat(COMMA) {
                break;
            }
        }
        self.expect(R_PAREN);
        let mut closure = format!("|{}|", params.join(", "));
        if self.at(ARROW) {
            self.start(super::RET_TYPE);
            self.bump();
            let from = self.current_range().start();
            type_(self);
            closure = format!("{closure} -> {}", self.slice(self.since(from)));
            self.finish();
        }
        self.finish();
        // `+ Send + 'static`: the words `send` and `sync` of a closure type say the first
        let mut word = "";
        while self.at(PLUS) {
            self.start(ERROR);
            self.bump();
            match self.nth_text(0) {
                "Send" if word.is_empty() => word = "send ",
                "Sync" => word = "sync ",
                _ => {}
            }
            self.skip_bound();
            self.finish();
        }
        if once {
            // `once` goes with `send` only
            word = if word.is_empty() { "once " } else { "send once " };
        }
        let closure = format!("{word}{closure}");
        let range = self.since(start);
        let old = self.slice(range).to_string();
        let message = if bound {
            self.hides_here(
                index,
                ["cannot infer the type of".into(), "expected a function, found `".into()],
            );
            format!(
                "Ebe has no `Fn` traits: a closure has a type of its own, `{closure}`; write that type instead \
                 of a type parameter bounded by `{old}`"
            )
        } else {
            self.edit(index, range, closure.clone());
            format!("Ebe has no `Fn` traits: write the closure type `{closure}` instead of `{old}`")
        };
        if let Some(e) = index.and_then(|i| self.errors.get_mut(i)) {
            e.message = message;
            e.range = range;
        }
        true
    }

    pub(super) fn closure_bound(&mut self) -> bool {
        if !self.at_fn_trait(0) {
            return false;
        }
        self.start(super::TYPE_BOUND);
        self.closure_trait(true);
        self.finish();
        true
    }

    /// A type that no type can stand for here: the checker takes it as one it knows nothing of.
    fn unknown_type(&mut self, skip: impl FnOnce(&mut Self)) {
        self.start(super::PATH_TYPE);
        self.start(ERROR);
        skip(self);
        self.finish();
        self.finish();
    }

    /// `impl Display` in the parameters of a function.
    fn impl_argument(&mut self) {
        let start = self.current_range().start();
        let index = self.foreign(self.current_range(), "");
        self.unknown_type(|p| {
            p.bump();
            p.skip_bound();
            while p.eat(PLUS) {
                p.skip_bound();
            }
        });
        let range = self.since(start);
        let bound = self.slice(range).strip_prefix("impl").unwrap_or("").trim().to_string();
        if let Some(e) = index.and_then(|i| self.errors.get_mut(i)) {
            e.range = range;
            e.message = format!(
                "`impl Trait` is not supported: declare a type parameter, `<T: {bound}>`, and write `T` here"
            );
        }
    }

    /// The types only other languages have. Returns whether one stood here.
    pub(super) fn foreign_type(&mut self) -> bool {
        match self.current() {
            AMP => self.lifetime_reference(),
            DYN_KW => self.closure_trait(false),
            IMPL_KW if matches!(self.nth(1), IDENT | QUESTION | LABEL) => {
                if self.closure_trait(false) {
                    return true;
                }
                // elsewhere the checker says where `impl Trait` may be written
                if self.in_param {
                    self.impl_argument();
                    return true;
                }
                false
            }
            IDENT => match self.nth_text(0) {
                "Fn" | "FnMut" | "FnOnce" => self.closure_trait(false),
                "Box" if self.nth(1) == LT && self.nth(2) == DYN_KW && self.at_fn_trait(3) => {
                    self.boxed_closure();
                    true
                }
                "unsafe" if self.nth(1) == FN_KW => {
                    self.wrapper_of_fn_pointer(1);
                    true
                }
                "unsafe" if self.nth(1) == EXTERN_KW && self.nth(3) == FN_KW => {
                    self.wrapper_of_fn_pointer(3);
                    true
                }
                _ => false,
            },
            EXTERN_KW if self.nth(1) == STRING && self.nth(2) == FN_KW => {
                self.wrapper_of_fn_pointer(2);
                true
            }
            _ => false,
        }
    }

    /// `Box<dyn Fn(A)>`: a closure type holds what it captured by itself. The `Box` stays in
    /// the tree, so that `Box::new(..)` still fits it.
    fn boxed_closure(&mut self) {
        let start = self.current_range().start();
        let index = self.errors.len();
        self.start(super::PATH_TYPE);
        path(self, PathMode::Type);
        self.finish();
        let range = self.since(start);
        let old = self.slice(range).to_string();
        let Some(new) = self
            .errors
            .get(index)
            .and_then(|e| e.foreign.as_ref()?.edits.first())
            .map(|e| e.1.clone())
        else {
            return;
        };
        let e = &mut self.errors[index];
        e.range = range;
        e.message = format!(
            "Ebe has no `Fn` traits: write the closure type `{new}` instead of `{old}`, and pass a closure without \
             `Box::new`"
        );
        if let Some(detail) = e.foreign.as_deref_mut() {
            detail.edits = vec![(range, new)];
            detail.hides.push(format!("expected a function, found `Box<{}>`", detail.edits[0].1));
        }
    }

    /// `unsafe fn(A)` and `extern "C" fn(A)` as types.
    fn wrapper_of_fn_pointer(&mut self, words: usize) {
        let range = TextRange::new(self.current_range().start(), self.nth_range(words).start());
        let index = self.foreign(
            range,
            "a function pointer type is written `fn(..)` in Ebe, also for C functions",
        );
        self.edit(index, range, "");
        self.skip(words);
        type_(self);
    }

    /// `+ B` after the trait of a `dyn` type.
    pub(super) fn dyn_bounds(&mut self) {
        let mut traits = Vec::new();
        while self.at(PLUS) && self.deep.is_none() {
            self.start(ERROR);
            let from = self.current_range().start();
            self.bump();
            if self.at(LABEL) {
                // `+ 'a` alone is a lifetime
                let index = self.lifetime_error(self.current_range());
                let from = self.text[..usize::from(from)].trim_end().len();
                self.bump();
                let range = self.since(TextSize::from(from as u32));
                self.edit(index, range, "");
            } else {
                let name = self.current_range().start();
                self.skip_bound();
                traits.push((self.since(name), self.since(from)));
            }
            self.finish();
        }
        let Some(&(first, _)) = traits.first() else { return };
        let markers = traits.iter().all(|(name, _)| matches!(self.slice(*name), "Send" | "Sync"));
        let index = self.foreign(
            first,
            if markers {
                "`dyn` takes one trait in Ebe: leave out `+ Send` and `+ Sync`"
            } else {
                "`dyn` takes one trait in Ebe: declare a trait that has both as supertraits, \
                 `trait Both: A + B {}`, and write `dyn Both`"
            },
        );
        if markers {
            for (_, with_plus) in traits {
                let text = &self.text[..usize::from(with_plus.start())];
                let start = TextSize::from(text.trim_end().len() as u32);
                self.edit(index, TextRange::new(start, with_plus.end()), "");
            }
        } else {
            self.partial(index);
        }
    }

    // --- items --------------------------------------------------------------------------------

    /// `#![..]`.
    pub(super) fn at_inner_attr(&self) -> bool {
        self.at(HASH) && self.nth(1) == BANG && self.nth(2) == L_BRACK
    }

    /// `#![..]`, `mod`, `extern crate`, `macro_rules!` and other macros where an item stands.
    /// Returns whether one did, and was all of the item.
    pub(super) fn foreign_item(&mut self) -> bool {
        if self.at_inner_attr() {
            let start = self.current_range().start();
            let index = self.foreign(
                self.current_range(),
                "Ebe has no `#![..]` attributes: write `#[..]` on an item, or set the levels of warnings \
                 in `[lints]` in ebe.toml",
            );
            self.skip(2);
            self.skip_brackets();
            let range = self.since(start);
            self.edit(index, range, "");
            return true;
        }
        if self.at(EXTERN_KW) && self.nth_word(1, "crate") {
            let start = self.current_range().start();
            let name = self.nth_text(2).to_string();
            let index = self.foreign(
                self.current_range(),
                "Ebe has no `extern crate`: add the package to `[dependencies]` in ebe.toml and import it with `use`",
            );
            self.skip_item();
            let range = self.since(start);
            self.edit(index, range, "");
            self.hides(index, missing_name(&name));
            return true;
        }
        if !self.at(IDENT) {
            return false;
        }
        if self.nth_text(0) == "mod"
            && self.nth(1) == IDENT
            && matches!(self.nth(2), SEMI | L_BRACE)
        {
            let start = self.current_range().start();
            let name = self.nth_text(1).to_string();
            let block = self.nth(2) == L_BRACE;
            let message = if block {
                format!(
                    "Ebe has no `mod` blocks, and what is in this one is not checked: move the items into this \
                     file or into a directory `{name}/`; tests go in a `_test.ebe` file"
                )
            } else {
                format!(
                    "Ebe has no `mod`: the files of a directory are one package, and a directory `{name}/` is a \
                     package that `use {name};` imports"
                )
            };
            let index = self.foreign(self.current_range(), message);
            self.skip_item();
            if !block {
                let range = self.since(start);
                self.edit(index, range, "");
            }
            self.hides(index, missing_name(&name));
            self.hides(index, unused());
            return true;
        }
        // `name!`, `path::name!`
        let mut n = 1;
        while n < LOOKAHEAD && self.nth(n) == COLON2 && self.nth(n + 1) == IDENT {
            n += 2;
        }
        if self.nth(n) != BANG {
            return false;
        }
        let name = self.nth_text(n - 1).to_string();
        let message = if name == "macro_rules" {
            "Ebe has no macros: write a function, generic if it has to take several types"
                .to_string()
        } else {
            format!("Ebe has no macros: `{name}!` cannot be used; write the items it stands for")
        };
        let range = TextRange::new(self.current_range().start(), self.nth_range(n).end());
        let index = self.foreign(range, message);
        self.hides(index, unused());
        if name == "macro_rules" {
            self.declare_macro(index, 1);
        }
        self.skip_item();
        self.eat(SEMI);
        true
    }

    /// Note the name of the macro that the n-th token from here gives.
    fn declare_macro(&mut self, index: Option<usize>, n: usize) {
        // `macro_rules ! name` or `! name`
        let n = n + usize::from(self.nth(n) == BANG);
        let name = self.nth_text(n).to_string();
        self.hides(index, missing_name(&name));
        self.macros.push(name);
    }

    /// The words that may stand before an item: `unsafe`, `async`, `extern "C"`.
    pub(super) fn foreign_qualifiers(&mut self) {
        loop {
            if self.at(ASYNC_KW) && (self.nth(1) == FN_KW || self.nth_word(1, "unsafe")) {
                self.async_fn();
            } else if self.at_word("unsafe") && matches!(self.nth(1), FN_KW | IMPL_KW) {
                self.unsafe_word();
            } else if self.at_word("unsafe")
                && matches!(self.nth(1), TRAIT_KW | EXTERN_KW | ASYNC_KW)
            {
                let range = self.current_range();
                let index =
                    self.foreign(range, "`unsafe` cannot stand here in Ebe: leave it out, as the declaration says enough");
                let range = self.with_space(range);
                self.edit(index, range, "");
                self.skip(1);
            } else if self.at(CONST_KW) && self.nth_word(1, "unsafe") && self.nth(2) == FN_KW {
                self.bump();
                self.unsafe_word();
            } else if self.at(EXTERN_KW) && self.nth(1) == STRING && self.nth(2) == FN_KW {
                let range = TextRange::new(self.current_range().start(), self.nth_range(2).start());
                let index = self.foreign(
                    range,
                    "Ebe has no `extern \"C\" fn`: write `#[export]` on an ordinary `fn` to call it from C",
                );
                self.edit(index, range, "");
                self.skip(2);
            } else {
                break;
            }
        }
    }

    fn unsafe_word(&mut self) {
        let range = self.current_range();
        let index = self.foreign(range, "Ebe writes `unchecked` where Rust writes `unsafe`");
        self.edit(index, range, "unchecked");
        self.bump_as(UNCHECKED_KW);
    }

    fn async_fn(&mut self) {
        let range = self.current_range();
        let index = self.foreign_once(
            Topic::Async,
            range,
            "Ebe has no `async`: write an ordinary `fn`, whose calls wait, and use threads for work that goes on \
             meanwhile",
        );
        let range = self.with_space(range);
        self.edit(index, range, "");
        self.skip(1);
    }

    /// `pub(crate)`, `pub(super)`, `pub(in a::b)`, with `pub` already read.
    pub(super) fn visibility_scope(&mut self) {
        if self.at(L_PAREN)
            && (matches!(self.nth(1), SELF_KW | IN_KW)
                || matches!(self.nth_text(1), "crate" | "super"))
        {
            let start = self.current_range().start();
            let index = self.foreign_once(
                Topic::Visibility,
                self.current_range(),
                "Ebe has no `pub(..)`: write `pub` for what other packages use, and nothing for what stays in this one",
            );
            self.skip_brackets();
            let range = self.since(start);
            self.edit(index, range, "");
        }
    }

    /// `static mut`, with `static` already read.
    pub(super) fn static_mut(&mut self) {
        if self.at(MUT_KW) {
            let name = self.nth_text(1).to_string();
            let index = self.foreign(
                self.current_range(),
                "a `static` cannot be `mut` in Ebe: give it a type that changes through `&`, such as an `Atomic` \
                 or a `Mutex`",
            );
            self.hides(
                index,
                [format!("cannot assign to `{name}`"), format!("cannot borrow `{name}`")],
            );
            self.skip(1);
        }
    }

    /// `union Name { .. }`, read as a struct.
    pub(super) fn union_word(&mut self) {
        let index = self.foreign(
            self.current_range(),
            "Ebe has no `union`: use an `enum`, which knows what it holds",
        );
        let name = self.nth_text(1).to_string();
        self.hides(index, [format!("`{name}`"), "missing field".into()]);
    }

    /// `const N: usize` among generic parameters: `N` stays, as a parameter for a type.
    pub(super) fn const_generic(&mut self) -> bool {
        if !self.at(CONST_KW) || self.nth(1) != IDENT {
            return false;
        }
        let name = self.nth_text(1).to_string();
        let index = self.foreign(self.current_range(), "Ebe has no `const` generic parameters");
        self.hides(index, missing_name(&name));
        self.hides(index, ["an impl must use exactly the type's own generic parameters".into()]);
        self.partial(index);
        self.start(super::GENERIC_PARAM);
        self.skip(1);
        self.name();
        if self.at(COLON) {
            self.start(ERROR);
            self.bump();
            type_(self);
            self.finish();
        }
        self.finish();
        true
    }

    // --- `use` and paths ----------------------------------------------------------------------

    fn path_word(&self, n: usize) -> bool {
        self.nth(n) == SELF_KW
            || (self.nth(n) == IDENT && matches!(self.nth_text(n), "crate" | "super"))
    }

    fn path_error(&mut self) -> Option<usize> {
        let range = self.current_range();
        self.foreign(
            range,
            format!(
                "Ebe has no `{}::` paths: name a package from the top of `src/`, as in `use shapes::Circle;`, and \
                 an item of this package by its name",
                self.nth_text(0)
            ),
        )
    }

    /// The tree of a `use` that names something Ebe has no path for. Returns whether it did.
    pub(super) fn foreign_use(&mut self) -> bool {
        // the segments that follow, and whether a `*` or a list ends them
        let mut n = 0;
        let mut names = Vec::new();
        while n < LOOKAHEAD && matches!(self.nth(n), IDENT | SELF_KW) && self.nth(n + 1) == COLON2 {
            n += 2;
        }
        let glob = self.nth(n) == STAR
            || (self.nth(n) == L_BRACE && self.nth(n + 1) == STAR && self.nth(n + 2) == R_BRACE);
        if self.path_word(0) {
            // `crate::a::B` is `a::B`
            if self.nth_word(0, "crate") && self.nth(1) == COLON2 && n >= 4 && !glob {
                let index = self.path_error();
                let range = TextRange::new(self.current_range().start(), self.nth_range(2).start());
                self.edit(index, range, "");
                self.skip(2);
                return false;
            }
            let index = self.path_error();
            let mut i = 0;
            while i < LOOKAHEAD
                && !matches!(self.nth(i), SEMI | EOF | FN_KW | STRUCT_KW | IMPL_KW | USE_KW)
            {
                if self.nth(i) == IDENT {
                    names.push(self.nth_text(i).to_string());
                }
                i += 1;
            }
            self.skip_use(index);
            if glob {
                self.hides(index, ["cannot find".into()]);
            }
            for name in names {
                self.hides(index, missing_name(&name));
            }
            return true;
        }
        if glob {
            let index = self.foreign(
                self.nth_range(n),
                "Ebe has no glob imports: name what is used, as in `use a::{B, C};`, or `use a;` and write `a::B`",
            );
            self.skip_use(index);
            self.hides(index, ["cannot find".into()]);
            return true;
        }
        false
    }

    fn skip_use(&mut self, index: Option<usize>) {
        self.start(ERROR);
        while !matches!(self.current(), SEMI | EOF | FN_KW | STRUCT_KW | IMPL_KW | USE_KW) {
            self.bump();
        }
        self.finish();
        self.hides(index, unused());
    }

    /// `self` in the list of a `use`.
    pub(super) fn self_in_use_list(&mut self) -> bool {
        if !self.at(SELF_KW) {
            return false;
        }
        let range = self.list_entry(self.current_range());
        let index = self.foreign(
            self.current_range(),
            "`self` cannot be in a `use` list: import the package with a `use` of its own, `use a;`",
        );
        self.edit(index, range, "");
        let before = self.tokens[..self.next_sig]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, t)| !t.kind.is_trivia());
        let package = before.skip_while(|(_, t)| t.kind != L_BRACE).nth(2);
        if let Some(name) = package.map(|(i, _)| self.token_text(i).to_string()) {
            self.hides(index, missing_name(&name));
        }
        self.skip(1);
        true
    }

    /// `crate::a`, `super::a` or `self::a` at the start of a path in code.
    pub(super) fn path_prefix(&mut self) {
        while self.path_word(0) && self.nth(1) == COLON2 && self.nth(2) == IDENT {
            let index = self.path_error();
            let range = TextRange::new(self.current_range().start(), self.nth_range(2).start());
            self.edit(index, range, "");
            let mut n = 2;
            while n < LOOKAHEAD && self.nth(n) == IDENT && self.nth(n + 1) == COLON2 {
                n += 2;
            }
            let name = self.nth_text(n).to_string();
            self.hides(index, missing_name(&name));
            self.skip(2);
        }
    }

    /// `Vec<i32>::new`, the type arguments without their `::`. No expression that parses as a
    /// comparison has a `::` after its `>`.
    pub(super) fn missing_turbofish(&mut self) -> bool {
        if !self.at(LT) {
            return false;
        }
        let Some(mut i) = self.nth_index(0) else { return false };
        let (mut level, mut seen) = (0i32, 0);
        while i < self.tokens.len() && seen < 64 {
            let kind = self.tokens[i].kind;
            match kind {
                LT => level += 1,
                GT => level -= 1,
                IDENT | COLON2 | COMMA | AMP | L_BRACK | R_BRACK | L_PAREN | R_PAREN
                | UNDERSCORE | MUT_KW | DYN_KW | SELF_TYPE_KW | WHITESPACE | COMMENT => {}
                _ => return false,
            }
            i += 1;
            seen += usize::from(!kind.is_trivia());
            if level == 0 {
                break;
            }
        }
        let next = |i: &mut usize| {
            while self.tokens.get(*i).is_some_and(|t| t.kind.is_trivia()) {
                *i += 1;
            }
            let kind = self.tokens.get(*i).map_or(EOF, |t| t.kind);
            *i += 1;
            kind
        };
        if level != 0 || next(&mut i) != COLON2 || next(&mut i) != IDENT {
            return false;
        }
        let at = TextRange::empty(self.last_end());
        let index = self.foreign(
            self.current_range(),
            "type arguments in an expression follow `::`: write `::<`",
        );
        self.edit(index, at, "::");
        generic_args(self);
        true
    }

    // --- statements and expressions -----------------------------------------------------------

    /// A macro after its path, which `cp` starts: `name!(..)`, `name![..]`, `name!{..}`.
    /// Returns what the expression is then.
    pub(super) fn macro_call(&mut self, cp: super::Checkpoint) -> Option<SyntaxKind> {
        if !self.at(BANG) || self.next_sig == 0 || self.tokens[self.next_sig - 1].kind != IDENT {
            return None;
        }
        let name = self.token_text(self.next_sig - 1).to_string();
        let open = self.nth(1);
        if name == "macro_rules" && open == IDENT && self.nth(2) == L_BRACE {
            let index = self.foreign(
                self.current_range(),
                "Ebe has no macros: write a function, generic if it has to take several types",
            );
            self.hides(index, unused());
            self.declare_macro(index, 1);
            self.start_at(cp, ERROR);
            self.skip(2);
            self.skip_brackets();
            self.finish();
            self.start_at(cp, super::PATH_EXPR);
            self.finish();
            return Some(super::BLOCK_EXPR);
        }
        if !matches!(open, L_PAREN | L_BRACK | L_BRACE) {
            return None;
        }
        let range = TextRange::new(self.prev_significant_start(), self.current_range().end());
        let bang = self.current_range();
        if open == L_PAREN && MACRO_FUNCTIONS.contains(&name.as_str()) {
            let index = self.foreign(
                range,
                format!("Ebe has no macros: `{name}` is a function, so write `{name}(..)`"),
            );
            self.edit(index, bang, "");
            self.skip(1);
            return Some(super::PATH_EXPR);
        }
        let start = range.start();
        let empty = self.nth(2) == R_BRACK || self.nth(2) == R_PAREN;
        let instead = match name.as_str() {
            "vec" => {
                "write `Vec::new()` and `push` each value, or use an array, `[a, b, c]`".into()
            }
            "matches" => "write `match value { pattern => true, _ => false }`".into(),
            "write" => "write `text.push_str(format(..).as_str())`".into(),
            "writeln" => {
                "write `text.push_str(format(..).as_str())`, with `\\n` at the end of the format"
                    .into()
            }
            "dbg" => "write `println(\"{:?}\", value)`".into(),
            "debug_assert" | "debug_assert_eq" | "debug_assert_ne" => {
                format!("write `if debug_assertions() {{ {}(..) }}`", &name["debug_".len()..])
            }
            "unimplemented" => "write `todo()`".into(),
            "cfg" => "write `#[cfg(..)]` on the statement or the item".into(),
            _ if MACRO_FUNCTIONS.contains(&name.as_str()) => {
                format!("`{name}` is a function, so write `{name}(..)`")
            }
            _ => "write a call of a function, or the code itself".into(),
        };
        // a use of a macro that the file declares follows from the declaration, reported there
        let index = if self.macros.contains(&name) {
            None
        } else {
            self.foreign(range, format!("Ebe has no macros: instead of `{name}!`, {instead}"))
        };
        self.hides(index, unused());
        if name == "dbg" && open == L_PAREN {
            // the value it shows is still the value
            self.start_at(cp, ERROR);
            self.bump();
            self.finish();
            return Some(super::PAREN_EXPR);
        }
        self.start_at(cp, ERROR);
        self.bump(); // !
        self.skip_brackets();
        self.finish();
        if name == "vec" && empty {
            let range = self.since(start);
            self.edit(index, range, "Vec::new()");
        }
        // a hole: an expression of a type the checker knows nothing of
        self.start_at(cp, super::PATH_EXPR);
        self.finish();
        Some(if open == L_BRACE { super::BLOCK_EXPR } else { super::PATH_EXPR })
    }

    fn prev_significant_start(&self) -> TextSize {
        let i = self.tokens[..self.pos].iter().rposition(|t| !t.kind.is_trivia());
        TextSize::from(i.map_or(0, |i| self.offsets[i]))
    }

    /// Whether the expression can start here, where nothing but an operator or an end could
    /// follow a name.
    fn value_follows(&self) -> bool {
        matches!(self.nth(1), IDENT | INT | FLOAT | STRING | CHAR | TRUE_KW | FALSE_KW | SELF_KW)
    }

    /// Rust's words that are names in Ebe, where they cannot be names.
    pub(super) fn foreign_expression(&mut self, r: Restrictions) -> Option<SyntaxKind> {
        let word = self.nth_text(0);
        match word {
            "unsafe" if self.nth(1) == L_BRACE && !self.is_a_name("unsafe") => {
                self.start(super::UNCHECKED_EXPR);
                self.unsafe_word();
                super::block(self);
                self.finish();
                Some(super::UNCHECKED_EXPR)
            }
            "move"
                if matches!(self.nth(1), PIPE | PIPE2)
                    && self.starts_a_value()
                    && !self.is_a_name("move") =>
            {
                self.move_word();
                super::atom(self, r)
            }
            "try" if self.nth(1) == L_BRACE && !self.is_a_name("try") => {
                let index = self.foreign(
                    self.current_range(),
                    "Ebe has no `try` blocks: move the code into a function that returns a `Result`",
                );
                self.partial(index);
                self.skip(1);
                super::block(self);
                Some(super::BLOCK_EXPR)
            }
            "yield" if self.value_follows() && !self.is_a_name("yield") => {
                let index = self.foreign(
                    self.current_range(),
                    "Ebe has no generators, and no `yield`: implement `Iterator` for a struct that holds the state",
                );
                self.partial(index);
                self.skip(1);
                expr_bp(self, 0, r);
                Some(super::PAREN_EXPR)
            }
            "box" if self.value_follows() && !self.is_a_name("box") => {
                let start = self.current_range().start();
                let index =
                    self.foreign(self.current_range(), "Ebe has no `box`: write `Box::new(..)`");
                let range = self.with_space(self.current_range());
                self.edit(index, TextRange::new(start, range.end()), "Box::new(");
                self.partial(index);
                self.skip(1);
                expr_bp(self, super::PREFIX_BP, r);
                let end = TextRange::empty(self.last_end());
                self.edit(index, end, ")");
                Some(super::PAREN_EXPR)
            }
            _ => None,
        }
    }

    /// Whether a value starts here, so that `move` cannot be the end of one.
    fn starts_a_value(&self) -> bool {
        let before = self.tokens[..self.pos].iter().rev().find(|t| !t.kind.is_trivia());
        before.is_none_or(|t| {
            matches!(t.kind, L_PAREN | COMMA | EQ | L_BRACE | SEMI | FAT_ARROW | RETURN_KW)
        })
    }

    fn move_word(&mut self) {
        let range = self.current_range();
        let index =
            self.foreign(range, "a closure captures by value in Ebe already: leave out `move`");
        let range = self.with_space(range);
        self.edit(index, range, "");
        self.skip(1);
    }

    /// `async { .. }`, `async move { .. }` and `async move || ..`.
    pub(super) fn async_expression(&mut self, r: Restrictions) -> Option<SyntaxKind> {
        let words = 1 + usize::from(self.nth_word(1, "move"));
        if !matches!(self.nth(words), L_BRACE | PIPE | PIPE2) {
            return None;
        }
        let range = TextRange::new(self.current_range().start(), self.nth_range(words).start());
        let index = self.foreign_once(
            Topic::Async,
            self.current_range(),
            "Ebe has no `async`: write the block or closure without it, and use `thread::spawn` for work that goes \
             on meanwhile",
        );
        self.edit(index, range, "");
        self.skip(words);
        super::atom(self, r)
    }

    /// `.await` after a value, which keeps its meaning without it.
    pub(super) fn await_suffix(&mut self) {
        let range = TextRange::new(self.current_range().start(), self.nth_range(1).end());
        let index = self.foreign_once(
            Topic::Await,
            range,
            "Ebe has no `.await`: a call waits until it is done, so write the call alone",
        );
        self.edit(index, range, "");
        self.skip(2);
    }

    /// `<T as Trait>::name`.
    pub(super) fn qualified_path(&mut self) -> Option<SyntaxKind> {
        if !(self.at(LT) && self.nth(1) == IDENT && self.nth(2) == AS_KW) {
            return None;
        }
        let start = self.current_range().start();
        let name = self.nth_text(1).to_string();
        let index = self.foreign(self.current_range(), "");
        self.start(super::PATH_EXPR);
        self.start(super::PATH);
        self.start(super::PATH_SEGMENT);
        self.skip(1);
        self.name_ref();
        self.start(ERROR);
        while !matches!(self.current(), GT | SEMI | EOF | L_BRACE) {
            if self.at(LT) {
                self.skip_angles();
            } else {
                self.bump();
            }
        }
        self.eat(GT);
        self.finish();
        self.finish();
        let range = self.since(start);
        self.edit(index, range, name.clone());
        if let Some(e) = index.and_then(|i| self.errors.get_mut(i)) {
            e.range = range;
            e.message = format!("Ebe has no `<T as Trait>::` paths: write `{name}::..`");
        }
        while self.at(COLON2) && self.nth(1) == IDENT {
            self.bump();
            self.start(super::PATH_SEGMENT);
            self.name_ref();
            self.finish();
        }
        self.finish();
        self.finish();
        Some(super::PATH_EXPR)
    }

    /// `r"..."`, `b"..."` and their like, which the lexer reads as one token that is no part
    /// of the language.
    pub(super) fn foreign_string(&mut self) -> Option<SyntaxKind> {
        let token = self.nth_text(0);
        let prefix = token.len() - token.trim_start_matches(['b', 'r']).len();
        let body = token[prefix..].trim_start_matches('#');
        if prefix == 0 || !body.starts_with('"') {
            return None;
        }
        let raw = token[..prefix].contains('r');
        let bytes = token[..prefix].contains('b');
        let hashes = token.len() - prefix - body.len();
        let inner = body[1..].get(..body.len().saturating_sub(2 + hashes)).unwrap_or("");
        let quoted = if raw {
            format!("\"{}\"", inner.replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            body.to_string()
        };
        let (message, fixed) = if bytes {
            ("Ebe has no byte strings: write `\"..\".bytes()`", format!("{quoted}.bytes()"))
        } else {
            (
                "Ebe has no raw strings: write an ordinary string, with `\\\\` for `\\` and `\\\"` for `\"`",
                quoted,
            )
        };
        let range = self.current_range();
        let index = self.foreign(range, message);
        self.edit(index, range, fixed);
        if bytes {
            self.partial(index);
        }
        // a hole for bytes, whose type is not a string's, and a string for a raw one
        if bytes {
            self.start(super::PATH_EXPR);
            self.skip(1);
            self.finish();
            Some(super::PATH_EXPR)
        } else {
            self.start(super::LITERAL);
            self.skip(1);
            self.finish();
            self.partial(index);
            Some(super::LITERAL)
        }
    }

    /// `r#name`, which the lexer reads as a name.
    pub(super) fn raw_name(&mut self) {
        if self.nth_text(0).starts_with("r#") {
            let range = self.current_range();
            self.foreign_once(
                Topic::RawName,
                range,
                "Ebe has no raw names (`r#..`): choose a name that is not a keyword",
            );
        }
    }

    /// `a || let P = b`, and `a && let P = b`: the whole `let` is passed over.
    pub(super) fn chained_let(&mut self, message: &str, r: Restrictions) {
        self.error(message);
        self.start(ERROR);
        self.bump();
        pattern(self);
        if self.eat(EQ) {
            expr_bp(self, LOGIC_AND_BP.1, r);
        }
        self.finish();
    }

    /// `x if let P = value =>` in a match.
    pub(super) fn let_guard(&mut self) -> bool {
        if !(self.at(IF_KW) && self.nth(1) == LET_KW) {
            return false;
        }
        let index = self.foreign(
            self.nth_range(1),
            "a match guard cannot hold a `let`: match that value again inside the arm",
        );
        self.partial(index);
        self.start(ERROR);
        self.bump(); // if
        self.bump(); // let
        pattern(self);
        if self.eat(EQ) {
            super::expr(self);
        }
        self.finish();
        true
    }

    // --- patterns and closure parameters ------------------------------------------------------

    /// `ref x`, `&x`, `x @ p` and `..` among the values of a tuple. `pattern` reads the rest
    /// of the pattern.
    pub(super) fn foreign_pattern(&mut self) -> bool {
        match self.current() {
            AMP | AMP2 => {
                let index = self.foreign(
                    self.current_range(),
                    "Ebe has no `&` patterns: bind the reference and read through it with `*x`",
                );
                self.partial(index);
                self.skip(1 + usize::from(self.nth(1) == MUT_KW));
                pattern(self)
            }
            IDENT if self.nth_word(0, "ref") && matches!(self.nth(1), IDENT | MUT_KW) => {
                let index = self.foreign(
                    self.current_range(),
                    "Ebe patterns have no `ref`: match a reference, `match &value`, to bind references",
                );
                self.partial(index);
                self.skip(1);
                pattern(self)
            }
            IDENT if self.nth_word(0, "box") && self.nth(1) == IDENT => {
                let index = self.foreign(
                    self.current_range(),
                    "Ebe has no `box` patterns: bind the `Box` itself",
                );
                self.partial(index);
                self.skip(1);
                pattern(self)
            }
            IDENT | MUT_KW if self.at_binding() => {
                let index = self.foreign(
                    self.nth_range(if self.at(MUT_KW) { 2 } else { 1 }),
                    "Ebe has no `@` bindings: match the value first, and bind or test it inside the arm",
                );
                self.partial(index);
                let n = if self.at(MUT_KW) { 3 } else { 2 };
                self.skip(n);
                pattern(self)
            }
            DOT2 if matches!(self.nth(1), COMMA | R_PAREN) => {
                let index = self.foreign(
                    self.current_range(),
                    "`..` cannot stand for values of a tuple or a variant: write `_` for each",
                );
                self.partial(index);
                self.start(super::WILDCARD_PAT);
                self.bump();
                self.finish();
                true
            }
            _ => false,
        }
    }

    fn at_binding(&self) -> bool {
        let n = usize::from(self.at(MUT_KW));
        self.nth(n) == IDENT && self.nth(n + 1) == ERROR_TOKEN && self.nth_text(n + 1) == "@"
    }

    /// `ref x` and `mut x` among the fields of a record pattern.
    pub(super) fn field_binding_word(&mut self) {
        if (self.at_word("ref") || self.at(MUT_KW)) && self.nth(1) == IDENT {
            let message = if self.at(MUT_KW) {
                "a field pattern cannot be `mut`: bind the field, and write `let mut x = x;`"
            } else {
                "Ebe patterns have no `ref`: match a reference, `match &value`, to bind references"
            };
            let index = self.foreign(self.current_range(), message);
            self.partial(index);
            self.skip(1);
        }
    }

    /// `|&x|`, `|(a, b)|`: what a closure parameter cannot be. It stays a parameter, without
    /// a name, so that the closure takes as many as it was written with. Returns whether one
    /// stood here.
    pub(super) fn closure_pattern(&mut self) -> bool {
        if !matches!(self.current(), AMP | AMP2 | L_PAREN) {
            return false;
        }
        let index = self.foreign(
            self.current_range(),
            "a closure parameter is a name in Ebe: name the value, and take it apart inside the closure",
        );
        self.partial(index);
        self.start(super::CLOSURE_PARAM);
        self.start(ERROR);
        while matches!(self.current(), AMP | AMP2 | MUT_KW) {
            self.bump();
        }
        // not `pattern`, to which the `|` that ends the parameters would start an alternative
        if self.at(L_PAREN) {
            self.skip_brackets();
        } else if matches!(self.current(), IDENT | UNDERSCORE) {
            self.bump();
        }
        self.finish();
        if self.eat(COLON) {
            type_(self);
        }
        self.finish();
        true
    }
}
