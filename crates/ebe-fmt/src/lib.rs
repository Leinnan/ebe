//! Source formatter driven by the lossless syntax tree.
//!
//! The formatter works on the token stream with syntactic context from the tree. It
//! normalises indentation and the spacing between tokens, puts every statement on its own
//! line and opens multi-statement blocks, while otherwise keeping the author's line breaks
//! (at most one blank line in a row). Comments are preserved. Formatting is idempotent.

use std::collections::HashSet;

use ebe_syntax::SyntaxKind::{self, *};
use ebe_syntax::{NodeOrToken, SyntaxNode};

const INDENT: &str = "    ";

struct Tok {
    kind: SyntaxKind,
    text: String,
    parent: SyntaxKind,
    grandparent: SyntaxKind,
    /// Line breaks in the source between the previous token and this one.
    newlines: usize,
    /// First token of a statement or item.
    starts_unit: bool,
    /// The `|` that starts the parameters of a closure.
    opens_closure: bool,
}

fn is_open(kind: SyntaxKind) -> bool {
    matches!(kind, L_BRACE | L_PAREN | L_BRACK)
}

fn is_close(kind: SyntaxKind) -> bool {
    matches!(kind, R_BRACE | R_PAREN | R_BRACK)
}

fn is_generic(tok: &Tok) -> bool {
    matches!(tok.parent, GENERIC_ARGS | GENERIC_PARAMS)
}

fn is_unary(tok: &Tok) -> bool {
    matches!(tok.kind, MINUS | BANG | STAR | AMP)
        && matches!(
            tok.parent,
            PREFIX_EXPR | REF_EXPR | REF_TYPE | PTR_TYPE | SELF_PARAM | LITERAL_PAT | NEVER_TYPE
        )
        // the sign of a number among the arguments of an attribute: `#[range(min = -1)]`
        || (tok.kind == MINUS && matches!(tok.parent, ATTR | SCHEMA_CONSTRAINT))
        // `impl !Sync for Cell<T> {}`
        || (tok.kind == BANG && tok.parent == IMPL)
        // `&&x` and `&&T`, a reference to a reference, which the lexer reads as one token
        || (tok.kind == AMP2 && matches!(tok.parent, REF_EXPR | REF_TYPE))
}

fn is_line_comment(tok: &Tok) -> bool {
    tok.kind == COMMENT && tok.text.starts_with("//")
}

/// A `;` that ends a statement or item (as opposed to the one in `[T; N]`).
fn is_stmt_semi(tok: &Tok) -> bool {
    tok.kind == SEMI
        && matches!(
            tok.parent,
            LET_STMT
                | EXPR_STMT
                | DEFER_STMT
                | USE
                | CONST
                | STATIC
                | FN
                | ASSOC_TYPE
                | TYPE_ALIAS
                | SCHEMA_NEWTYPE
                | OPENAPI_IMPORT
                | API_SECURITY
                | API_ROUTE
        )
}

/// A `}` that ends an item.
fn is_item_end(tok: &Tok) -> bool {
    tok.kind == R_BRACE
        && (matches!(tok.parent, IMPL | TRAIT | EXTERN_BLOCK | VARIANT_LIST | API_DECL | API_INFO)
            || (tok.parent == BLOCK_EXPR && tok.grandparent == FN)
            || (tok.parent == FIELD_LIST && tok.grandparent == STRUCT))
}

fn collect(root: &SyntaxNode) -> (Vec<Tok>, bool) {
    let mut unit_starts: HashSet<u32> = HashSet::new();
    for node in root.descendants() {
        if matches!(
            node.kind(),
            FN | STRUCT
                | ENUM
                | IMPL
                | TRAIT
                | ASSOC_TYPE
                | TYPE_ALIAS
                | SCHEMA_NEWTYPE
                | API_DECL
                | API_INFO
                | API_SECURITY
                | API_ROUTE
                | OPENAPI_IMPORT
                | CONST
                | STATIC
                | USE
                | EXTERN_BLOCK
                | LET_STMT
                | EXPR_STMT
                | DEFER_STMT
        ) {
            unit_starts.insert(node.text_range().start().into());
        }
    }
    let mut out = Vec::new();
    let mut newlines = 0;
    let mut crlf = false;
    for el in root.descendants_with_tokens() {
        let NodeOrToken::Token(tok) = el else { continue };
        if tok.kind() == WHITESPACE {
            newlines += tok.text().matches('\n').count();
            crlf |= tok.text().contains("\r\n");
            continue;
        }
        let parent = tok.parent();
        let offset: u32 = tok.text_range().start().into();
        out.push(Tok {
            kind: tok.kind(),
            text: tok.text().trim_end().to_string(),
            parent: parent.as_ref().map_or(ERROR, |p| p.kind()),
            grandparent: parent.and_then(|p| p.parent()).map_or(ERROR, |p| p.kind()),
            newlines,
            starts_unit: unit_starts.contains(&offset),
            // the first bar of the closure, which `send` or `sync` may stand before
            opens_closure: tok.kind() == PIPE
                && tok.parent().is_some_and(|p| {
                    matches!(p.kind(), CLOSURE_EXPR | CLOSURE_TYPE)
                        && p.children_with_tokens()
                            .filter_map(|el| el.into_token())
                            .find(|t| t.kind() == PIPE)
                            .is_some_and(|first| first.text_range() == tok.text_range())
                }),
        });
        newlines = 0;
    }
    (out, crlf)
}

fn needs_space(p: &Tok, t: &Tok) -> bool {
    // the `-` inside a name, as in `#[allow(unused-variable)]`, and not the sign of a number
    if t.kind == MINUS && t.parent == ATTR && !matches!(p.kind, EQ | COMMA | L_PAREN) {
        return false;
    }
    if t.kind == COMMENT || p.kind == COMMENT {
        return true;
    }
    // the question mark of `?Sized` belongs to the name after it, not to what is before it
    let maybe = |tok: &Tok| tok.kind == QUESTION && tok.parent == TYPE_BOUND;
    if maybe(p) {
        return false;
    }
    if matches!(t.kind, COMMA | SEMI | R_PAREN | R_BRACK | QUESTION | DOT | COLON2 | COLON)
        && !maybe(t)
    {
        return false;
    }
    match p.kind {
        L_PAREN | L_BRACK | DOT | COLON2 | HASH => return false,
        COMMA | SEMI | COLON => return true,
        _ => {}
    }
    // braces
    if t.kind == R_BRACE {
        return p.kind != L_BRACE && t.parent != USE_TREE_LIST;
    }
    if p.kind == L_BRACE {
        return p.parent != USE_TREE_LIST;
    }
    if t.kind == L_BRACE {
        return true;
    }
    // the bar that closes the parameters of a closure hugs them: `|a, b|`, `|Vec<i32>|`
    if t.kind == PIPE && matches!(t.parent, CLOSURE_EXPR | CLOSURE_TYPE) && !t.opens_closure {
        return false;
    }
    // generic argument and parameter lists
    if (t.kind == LT || t.kind == GT) && is_generic(t) {
        return false;
    }
    if p.kind == LT && is_generic(p) {
        return false;
    }
    if p.kind == GT && is_generic(p) {
        return t.kind != L_PAREN;
    }
    if is_unary(p) {
        return false;
    }
    // the bar that opens the parameters of a closure hugs them too: `|a, b| a + b`
    if p.opens_closure {
        return false;
    }
    // `>>` and `>=` are two tokens in the tree
    if p.kind == GT && p.parent == BIN_EXPR && t.parent == BIN_EXPR && matches!(t.kind, GT | EQ) {
        return false;
    }
    // the `...` of a C function keeps its space after the comma: `cmd: i32, ...`
    if t.kind == DOT2 && t.parent == VARIADIC_PARAM {
        return p.kind != L_PAREN;
    }
    if matches!(t.kind, DOT2 | DOT2EQ) || matches!(p.kind, DOT2 | DOT2EQ) {
        return false;
    }
    if t.kind == L_PAREN {
        // call and parameter lists hug the name; `if (`, `= (`, `+ (` keep their space
        return !matches!(
            p.kind,
            IDENT | R_PAREN | R_BRACK | SELF_KW | SELF_TYPE_KW | FN_KW | QUESTION
        );
    }
    if t.kind == L_BRACK {
        // the bracket of an index hugs what it indexes, such as `x[0]`, `t.1[0]` and `f()?[0]`
        return t.parent != INDEX_EXPR;
    }
    true
}

pub fn format(root: &SyntaxNode) -> String {
    let (toks, crlf) = collect(root);
    let newline = if crlf { "\r\n" } else { "\n" };
    let n = toks.len();

    // Match brackets and decide which groups span several lines.
    let mut partner = vec![usize::MAX; n];
    let mut stack = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if is_open(t.kind) {
            stack.push(i);
        } else if is_close(t.kind)
            && let Some(open) = stack.pop()
        {
            partner[open] = i;
            partner[i] = open;
        }
    }
    // From the innermost outwards: a group that holds one that spans lines spans them too,
    // whether the lines are the author's or the formatter's own. Judged from the source
    // alone, `for i in 0..3 { if i == 1 { continue; } }` had its inner block opened and its
    // outer one left on the line, and a second run opened that.
    let mut multiline = vec![false; n];
    for open in (0..n).rev() {
        let close = partner[open];
        if !is_open(toks[open].kind) || close == usize::MAX {
            continue;
        }
        let inner = &toks[open + 1..=close];
        let mut depth = 0usize;
        let mut has_stmt = false;
        let mut holds_lines = false;
        for (t, &opened) in toks[open + 1..close].iter().zip(&multiline[open + 1..close]) {
            if is_open(t.kind) {
                holds_lines |= opened;
                depth += 1;
            } else if is_close(t.kind) {
                depth = depth.saturating_sub(1);
            } else if depth == 0 && (is_stmt_semi(t) || t.starts_unit) {
                has_stmt = true;
            }
        }
        let spans_lines = inner.iter().any(|t| t.newlines > 0)
            || toks[open + 1..close].iter().any(is_line_comment)
            || has_stmt
            || holds_lines;
        multiline[open] = spans_lines;
        multiline[close] = spans_lines;
    }

    // A multi-line group hangs when its contents start on the line of its opening bracket
    // (`f(a,` then `b)`); otherwise the line breaks right after the bracket. A brace that
    // spans lines always breaks after itself.
    let mut hangs = vec![false; n];
    for open in 0..n {
        if multiline[open] && toks[open].kind != L_BRACE && open + 1 < n {
            let first = &toks[open + 1];
            hangs[open] = first.newlines == 0 && !is_line_comment(first);
        }
    }

    let mut out = String::new();
    // Open groups and, for one that spans lines, the indentation of the line it opens on
    // and whether it hangs. Its contents go one level past that line and its closing
    // bracket back to it, so groups that open on the same line add one level between them,
    // not one each: `add("move", |w| {` indents the body of the closure once, as rustfmt
    // does. A line that continues an expression goes one level further, unless the group
    // hangs: then the expression began on the line of the bracket, one level already.
    let mut open_groups: Vec<Option<(usize, bool)>> = Vec::new();
    // the indentation of the line being written
    let mut line_level = 0;
    for i in 0..n {
        let t = &toks[i];
        let closed = if is_close(t.kind) { open_groups.pop().flatten() } else { None };
        if i > 0 {
            let p = &toks[i - 1];
            let trailing_comment = t.kind == COMMENT && t.newlines == 0;
            let mut nl = t.newlines.min(2);
            if is_line_comment(p) {
                nl = nl.max(1);
            }
            if is_stmt_semi(p) && !trailing_comment {
                nl = nl.max(1);
            }
            if t.starts_unit && !(p.kind == L_BRACE && !multiline[i - 1]) {
                nl = nl.max(1);
            }
            if is_item_end(p) && !trailing_comment {
                nl = nl.max(1);
            }
            if p.kind == L_BRACE {
                nl = if multiline[i - 1] { 1 } else { 0 };
            }
            if t.kind == R_BRACE {
                nl = if multiline[i] { 1 } else { 0 };
            }
            if nl > 0 {
                for _ in 0..nl {
                    out.push_str(newline);
                }
                let continuation = !(matches!(
                    p.kind,
                    SEMI | L_BRACE | R_BRACE | COMMA | L_PAREN | L_BRACK | COMMENT
                ) || (p.kind == R_BRACK && p.parent == ATTR)
                    || is_close(t.kind)
                    || t.kind == L_BRACE
                    || t.starts_unit);
                let level = match (closed, open_groups.iter().rev().find_map(|g| *g)) {
                    (Some((opened_at, _)), _) => opened_at,
                    (None, Some((opened_at, true))) => opened_at + 1,
                    (None, Some((opened_at, false))) => opened_at + 1 + continuation as usize,
                    (None, None) => continuation as usize,
                };
                line_level = level;
                for _ in 0..level {
                    out.push_str(INDENT);
                }
            } else if needs_space(p, t) {
                out.push(' ');
            }
        }
        out.push_str(&t.text);
        if is_open(t.kind) {
            open_groups.push(multiline[i].then_some((line_level, hangs[i])));
        }
    }
    if !out.is_empty() {
        out.push_str(newline);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(src: &str) -> String {
        let parsed = ebe_syntax::parse(src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let once = format(&parsed.syntax());
        let reparsed = ebe_syntax::parse(&once);
        assert!(reparsed.errors.is_empty(), "formatting broke the syntax:\n{once}");
        assert_eq!(format(&reparsed.syntax()), once, "formatting must be idempotent");
        once
    }

    #[test]
    fn crlf_is_kept_in_multiline_tokens_and_between_them() {
        let src = "fn main() {\r\n    let text = \"one\r\ntwo\";\r\n}\r\n";
        assert_eq!(fmt(src), src);
        assert_eq!(fmt("// one\r\n// two\r\n"), "// one\r\n// two\r\n");
    }

    #[test]
    fn spacing_and_indentation() {
        let src = "use core::io ;\nuse a::{ b,c };\n#[copy]\nstruct Point{x:f64,y:f64}\n\n\n\nenum E{A,B(u8),C{v:i32}}\nimpl Point{pub fn len(& self)->f64{sqrt(self.x*self.x+self.y*self.y)}}\nfn main()->Result<(),AppError>{let n=parse(\"1\")?;let mut v:Vec<i32>=Vec::new();v.push(n);if n<3&&!done{return Err(E::A);}\nfor b in 0..n{v[b]=-b as i32;}\nlet p=&mut v;let q=unchecked{*ptr.add(1)};match v.pop(){Some(x)=>println(\"{}\",x),None=>{}}\nOk(())}\n";
        let expected = "\
use core::io;
use a::{b, c};
#[copy]
struct Point { x: f64, y: f64 }

enum E { A, B(u8), C { v: i32 } }
impl Point {
    pub fn len(&self) -> f64 { sqrt(self.x * self.x + self.y * self.y) }
}
fn main() -> Result<(), AppError> {
    let n = parse(\"1\")?;
    let mut v: Vec<i32> = Vec::new();
    v.push(n);
    if n < 3 && !done {
        return Err(E::A);
    }
    for b in 0..n {
        v[b] = -b as i32;
    }
    let p = &mut v;
    let q = unchecked { *ptr.add(1) };
    match v.pop() { Some(x) => println(\"{}\", x), None => {} }
    Ok(())
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn a_parenthesis_after_a_comparison_keeps_its_space() {
        let src = "fn f() {\n    let a = 1 > (2) as i32;\n    let b = x >> (y + 1);\n    let c = x >= (y);\n    let d = Vec::<i32>(z);\n}\n";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn an_index_hugs_what_it_indexes() {
        let src = "fn f() {\n    let a = t.1[0];\n    let b = g()?[0];\n    let c = [1, 2][0];\n    let d = \"ab\"[0..1];\n    let e = [t.0, [t.1[0]]];\n}\n";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn keeps_comments_and_line_breaks() {
        let src = "\
// leading comment
fn f(
        a: i32, // first
    b: i32,
) -> i32 {
        // inside

        let x = a
            + b; /* block */ let y = make()
    .chain()
        .more();
    match x {
        1 => {
            y
        }
            _ => 0,
    }
}
";
        let expected = "\
// leading comment
fn f(
    a: i32, // first
    b: i32,
) -> i32 {
    // inside

    let x = a
        + b; /* block */
    let y = make()
        .chain()
        .more();
    match x {
        1 => {
            y
        }
        _ => 0,
    }
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn traits_and_bounds() {
        let src = "pub trait Shape < U >:Named+Sized where U:Clone{type Out ;fn area( & self )->f64 ;fn twice(&self)->f64{self.area()*2.0}}\nimpl< T:Shape<i32,Out=T>+ ? Sized >Shape<i32>for Vec<T>where T:Named{type Out=T ;fn area(&self)->f64{0.0}}\nfn total<T:Shape<i32>>(d:& dyn Named,b:Box<dyn Iterator<Item=T>>)->T :: Out where T:Named{d.go()}\n";
        let expected = "\
pub trait Shape<U>: Named + Sized where U: Clone {
    type Out;
    fn area(&self) -> f64;
    fn twice(&self) -> f64 { self.area() * 2.0 }
}
impl<T: Shape<i32, Out = T> + ?Sized> Shape<i32> for Vec<T> where T: Named {
    type Out = T;
    fn area(&self) -> f64 { 0.0 }
}
fn total<T: Shape<i32>>(d: &dyn Named, b: Box<dyn Iterator<Item = T>>) -> T::Out where T: Named { d.go() }
";
        assert_eq!(fmt(src), expected);
    }

    /// The tokens of `text` other than whitespace, as written.
    fn significant(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut offset = 0;
        for tok in ebe_syntax::lex(text) {
            let piece = &text[offset..offset + tok.len as usize];
            offset += tok.len as usize;
            if tok.kind != WHITESPACE {
                out.push(piece.trim_end().to_string());
            }
        }
        out
    }

    /// The core library, the vendor packages with their examples, the examples, the language
    /// tests and the Ebe ports of the benchmark projects.
    fn shipped_sources() -> Vec<std::path::PathBuf> {
        fn visit(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                // what the compiler made in a project, such as its copy of `core`
                if path.is_dir() && path.file_name().is_some_and(|n| n == ".ebe") {
                    continue;
                }
                if path.is_dir() {
                    visit(&path, files);
                } else if path.extension().is_some_and(|e| e == "ebe") {
                    files.push(path);
                }
            }
        }
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        visit(&repo.join("core"), &mut files);
        assert!(files.len() >= 9);
        for group in ["vendor", "examples"] {
            let mut projects: Vec<_> =
                std::fs::read_dir(repo.join(group)).unwrap().map(|e| e.unwrap().path()).collect();
            projects.sort();
            assert!(!projects.is_empty());
            for project in projects {
                for part in ["src", "examples"] {
                    if project.join(part).is_dir() {
                        visit(&project.join(part), &mut files);
                    }
                }
            }
        }
        // the tests of the language
        visit(&repo.join("tests"), &mut files);
        // the Ebe ports of the benchmark projects, with the libraries some of them bring along
        let before = files.len();
        visit(&repo.join("benchmarks").join("projects"), &mut files);
        assert!(files.len() > before);
        files
    }

    /// Formatting must never change the program: the significant tokens stay the same.
    #[test]
    fn shipped_sources_format_cleanly() {
        for file in shipped_sources() {
            let src = std::fs::read_to_string(&file).unwrap();
            let formatted = fmt(&src);
            assert_eq!(significant(&src), significant(&formatted), "{}", file.display());
            assert_eq!(formatted, src, "{} is not formatted", file.display());
        }
    }

    #[test]
    fn references_to_references() {
        assert_eq!(
            fmt("fn f(){let a=& &x;let b=&& mut x;let c=a & &b;let d=a&&&b;}\n"),
            "\
fn f() {
    let a = &&x;
    let b = &&mut x;
    let c = a & &b;
    let d = a && &b;
}
"
        );
        assert_eq!(fmt("fn g(a:& & T,b:&& T,c:& &&T){}\n"), "fn g(a: &&T, b: &&T, c: &&&T) {}\n");
    }

    /// Every shipped file, with spaces added between its tokens wherever that leaves the
    /// tokens as they are, formats back to itself: the output depends on the tokens and the
    /// line breaks alone, not on the spacing the author happened to use.
    #[test]
    fn respaced_sources_format_back() {
        let mut checked = 0;
        for file in shipped_sources() {
            let src = std::fs::read_to_string(&file).unwrap();
            let toks = ebe_syntax::lex(&src);
            let mut respaced = String::with_capacity(src.len() * 2);
            let mut offset = 0;
            let mut prev: Option<SyntaxKind> = None;
            for (i, tok) in toks.iter().enumerate() {
                let piece = &src[offset..offset + tok.len as usize];
                offset += tok.len as usize;
                if tok.kind == WHITESPACE {
                    // widen the spaces inside a line, keep the line breaks and indentation
                    respaced.push_str(piece);
                    if !piece.contains('\n') && i % 3 == 0 {
                        respaced.push_str("  ");
                    }
                    prev = None;
                    continue;
                }
                if let Some(p) = prev {
                    // `>` `>` and `>` `=` are one operator only while they touch
                    let joined = p == GT && matches!(tok.kind, GT | EQ);
                    if !joined && p != COMMENT && tok.kind != COMMENT && i % 2 == 0 {
                        respaced.push(' ');
                    }
                }
                respaced.push_str(piece);
                prev = Some(tok.kind);
            }
            assert_eq!(significant(&src), significant(&respaced), "{}", file.display());
            let parsed = ebe_syntax::parse(&respaced);
            assert!(parsed.errors.is_empty(), "{}: {:?}", file.display(), parsed.errors);
            let formatted = format(&parsed.syntax());
            assert!(formatted == src, "{} does not format back after respacing", file.display());
            checked += 1;
        }
        assert!(checked > 100);
    }

    /// One run reaches the form a second run leaves alone, whatever lines the author used:
    /// every shipped file is formatted with its line breaks taken out (those after a line
    /// comment stay, which ends at one), with each second one taken out, and with a break
    /// after every opening bracket, and the result is formatted again.
    #[test]
    fn sources_on_other_lines_format_to_a_fixed_point() {
        let mut checked = 0;
        for file in shipped_sources() {
            let src = std::fs::read_to_string(&file).unwrap();
            for variant in 0..3 {
                let toks = ebe_syntax::lex(&src);
                let mut changed = String::with_capacity(src.len());
                let mut offset = 0;
                let mut after_line_comment = false;
                let mut breaks = 0;
                for tok in &toks {
                    let piece = &src[offset..offset + tok.len as usize];
                    offset += tok.len as usize;
                    if tok.kind != WHITESPACE {
                        after_line_comment = tok.kind == COMMENT && piece.starts_with("//");
                        changed.push_str(piece);
                        if variant == 2 && is_open(tok.kind) {
                            changed.push('\n');
                        }
                        continue;
                    }
                    breaks += piece.contains('\n') as usize;
                    let keep = after_line_comment
                        || !piece.contains('\n')
                        || (variant == 1 && breaks % 2 == 0)
                        || variant == 2;
                    changed.push_str(if keep { piece } else { " " });
                }
                assert_eq!(significant(&src), significant(&changed), "{}", file.display());
                let parsed = ebe_syntax::parse(&changed);
                assert!(parsed.errors.is_empty(), "{}: {:?}", file.display(), parsed.errors);
                let once = format(&parsed.syntax());
                let reparsed = ebe_syntax::parse(&once);
                assert!(
                    reparsed.errors.is_empty(),
                    "{}: formatting broke the syntax",
                    file.display()
                );
                assert_eq!(significant(&src), significant(&once), "{}", file.display());
                let twice = format(&reparsed.syntax());
                if twice != once {
                    let at = once.lines().zip(twice.lines()).position(|(a, b)| a != b).unwrap_or(0);
                    let show = |text: &str| {
                        text.lines()
                            .skip(at.saturating_sub(3))
                            .take(8)
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    panic!(
                        "{} (variant {variant}) changes when formatted a second time, at line {}:\n{}\n--- then ---\n{}",
                        file.display(),
                        at + 1,
                        show(&once),
                        show(&twice)
                    );
                }
            }
            checked += 1;
        }
        assert!(checked > 100);
    }

    /// Blocks written on one line, inside each other: the outer ones open with the inner.
    #[test]
    fn nested_one_line_blocks_open_in_one_run() {
        assert_eq!(
            fmt("fn main() {\n    for i in 0..3 { if i == 1 { continue; } }\n}\n"),
            "\
fn main() {
    for i in 0..3 {
        if i == 1 {
            continue;
        }
    }
}
"
        );
        assert_eq!(
            fmt("fn main() { while a { for i in 0..3 { if i == 1 { continue; } } } }\n"),
            "\
fn main() {
    while a {
        for i in 0..3 {
            if i == 1 {
                continue;
            }
        }
    }
}
"
        );
        assert_eq!(
            fmt("fn f(q: i32) {\n    match q { 1 => a(), 2 => { b(); }, _ => {} }\n}\n"),
            "\
fn f(q: i32) {
    match q {
        1 => a(), 2 => {
            b();
        }, _ => {}
    }
}
"
        );
        assert_eq!(
            fmt("fn f(q: i32) { loop { match q { 1 => if c { d(); }, _ => {} } } }\n"),
            "\
fn f(q: i32) {
    loop {
        match q {
            1 => if c {
                d();
            }, _ => {}
        }
    }
}
"
        );
        // a block with no statement stays on its line, and so does what is around it
        assert_eq!(
            fmt("fn f() { let v = xs.map(|x| { x + 1 }); g(|| { h() }, [S { a: 1 }]) }\n"),
            "\
fn f() {
    let v = xs.map(|x| { x + 1 });
    g(|| { h() }, [S { a: 1 }])
}
"
        );
        // a call that holds a block with statements spans lines from the first run on
        assert_eq!(
            fmt("fn f() { run(1, || { a(); b() }, 2); }\n"),
            "\
fn f() {
    run(1, || {
        a();
        b()
    }, 2);
}
"
        );
    }

    /// The byte order mark a file may start with is not written back.
    #[test]
    fn a_byte_order_mark_is_dropped() {
        assert_eq!(fmt("\u{feff}fn main(){}\r\n"), "fn main() {}\r\n");
        assert_eq!(fmt("\u{feff}// first\nfn main() {}\n"), "// first\nfn main() {}\n");
    }

    #[test]
    fn marker_impls() {
        let src = "unchecked  impl<T:Send>Send for Cell<T>{}\nimpl<T> ! Sync for Cell<T>{}\n";
        assert_eq!(
            fmt(src),
            "unchecked impl<T: Send> Send for Cell<T> {}\nimpl<T> !Sync for Cell<T> {}\n"
        );
    }

    #[test]
    fn extern_blocks_and_generics() {
        let src = "extern \"C\"{fn malloc(size:usize)->*u8;fn abort()->!;}\nfn id<T>(x:T)->T{x}\nfn g(){let v=Vec::<Vec<i32>>::new();let f:fn(i32)->i32=id;let a=[0;4];let s=a[1..2];}\n";
        let expected = "\
extern \"C\" {
    fn malloc(size: usize) -> *u8;
    fn abort() -> !;
}
fn id<T>(x: T) -> T { x }
fn g() {
    let v = Vec::<Vec<i32>>::new();
    let f: fn(i32) -> i32 = id;
    let a = [0; 4];
    let s = a[1..2];
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn variadic_extern_functions() {
        let src = "extern \"C\"{fn printf(format:*u8,...)->i32;fn fcntl(fd:i32,command:i32 , ... )->i32;}\n";
        let expected = "\
extern \"C\" {
    fn printf(format: *u8, ...) -> i32;
    fn fcntl(fd: i32, command: i32, ...) -> i32;
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn the_names_in_allow_keep_their_hyphens() {
        let src = "#[allow(unused - variable,unneeded-mut,reason=\"a - b\")]\nfn f() {\n#[allow(large-enum-variant)] let x=1;\n}\n#[range(-1,-2)]\nstruct S;\n";
        let out = fmt(src);
        assert!(
            out.starts_with(
                "#[allow(unused-variable, unneeded-mut, reason = \"a - b\")]\nfn f() {\n"
            ),
            "{out}"
        );
        assert!(out.contains("#[allow(large-enum-variant)] let x = 1;"), "{out}");
        assert!(out.contains("#[range(-1, -2)]"), "{out}");
    }

    #[test]
    fn allow_on_the_value_of_a_block_stays_where_it_is() {
        let src = "fn f() -> i32 { #[allow(deprecated)] old() }\nfn g(b: bool) -> i32 {\n    #[allow(unused-variable)]\n    if b {\n        3\n    } else {\n        4\n    }\n}\nfn h() -> i32 {\n    let a = 1;\n    #[allow(deprecated)] a + old()\n}\n";
        assert_eq!(fmt(src), fmt(&fmt(src)));
        assert_eq!(fmt(src).replace("\n\n", "\n"), src);
        let loose = "fn h()->i32{let a=1;\n#[allow(deprecated)]\n\n  a+old()}\n";
        assert_eq!(fmt(loose), fmt(&fmt(loose)));
    }

    #[test]
    fn attributes_on_fields_and_variants() {
        let src = "#[reflect]\nstruct S{\n/// doc\n#[json(rename=\"n\")]#[skip]\nname:String,\n#[range(min=0,max=-1)]hp:i32}\n#[reflect]\nenum E{#[label(\"a\")]A,\n#[b]\nB{#[c]x:i32}}\n";
        let expected = "\
#[reflect]
struct S {
    /// doc
    #[json(rename = \"n\")] #[skip]
    name: String,
    #[range(min = 0, max = -1)] hp: i32
}
#[reflect]
enum E {
    #[label(\"a\")] A,
    #[b]
    B { #[c] x: i32 }
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn closure_types_that_end_in_a_generic() {
        let src = "struct S{f:|i32,Option<i32>|,g:|Vec<i32>|->bool}\nfn h(f:|Option<i32>|){}\n";
        let expected = "\
struct S { f: |i32, Option<i32>|, g: |Vec<i32>| -> bool }
fn h(f: |Option<i32>|) {}
";
        assert_eq!(fmt(src), expected);
    }

    /// A block closure or a literal passed straight to a call is indented once relative to
    /// the line holding the call, not once for the parentheses and once more for the block.
    #[test]
    fn block_closure_as_the_last_argument() {
        let src = "\
fn main() {
    schedule.add(\"move\", |w| {
            let x = 1;
            w.go(x);
        });
    world.query::<Pos>().each(|p| {
        p.x += 1;
    });
}
";
        let expected = "\
fn main() {
    schedule.add(\"move\", |w| {
        let x = 1;
        w.go(x);
    });
    world.query::<Pos>().each(|p| {
        p.x += 1;
    });
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn block_closure_as_a_middle_argument() {
        let src = "\
fn main() {
    schedule.add(\"spawn\", |w| {
        w.spawn(Enemy {});
    }, Stage::Update);
    schedule.run_if(
        \"tick\",
        |w| {
            w.tick();
        },
        every(2),
    );
}
";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn multiline_literal_arguments() {
        let src = "\
fn main() {
    w.insert(e, Pos {
            x: 1.0,
            y: 2.0,
        });
    w.insert(e, (
        Pos { x: 1.0, y: 2.0 },
        Vel { x: 0.0, y: 0.0 },
    ));
    let s = make()
        .with(Config {
            name: \"a\",
        })
        .build();
}
";
        let expected = "\
fn main() {
    w.insert(e, Pos {
        x: 1.0,
        y: 2.0,
    });
    w.insert(e, (
        Pos { x: 1.0, y: 2.0 },
        Vel { x: 0.0, y: 0.0 },
    ));
    let s = make()
        .with(Config {
            name: \"a\",
        })
        .build();
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn closure_types_that_cross_threads() {
        let src = "fn spawn(f:send||->i32,g:sync|&i32|->bool,h:send |Vec<i32>|){}\nfn send(sync:i32){send|sync;}\n";
        let expected = "\
fn spawn(f: send || -> i32, g: sync |&i32| -> bool, h: send |Vec<i32>|) {}
fn send(sync: i32) {
    send | sync;
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn closure_types_that_are_called_once() {
        let src = "fn run(f:once||,g:send   once|i32|->i32,h:Vec<once||->bool>){}\nfn once(x:i32){once|x;}\n";
        let expected = "\
fn run(f: once ||, g: send once |i32| -> i32, h: Vec<once || -> bool>) {}
fn once(x: i32) {
    once | x;
}
";
        assert_eq!(fmt(src), expected);
    }
}
