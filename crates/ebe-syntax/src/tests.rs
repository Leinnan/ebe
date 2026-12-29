use expect_test::{Expect, expect};

use crate::ast::{self, AstNode};
use crate::{decode_green, encode_green, parse};

fn check(src: &str, expected: Expect) {
    let parsed = parse(src);
    assert_eq!(parsed.syntax().text().to_string(), src, "tree must be lossless");
    expected.assert_eq(&parsed.debug_tree());
}

fn errors(src: &str) -> Vec<String> {
    let parsed = parse(src);
    assert_eq!(parsed.syntax().text().to_string(), src, "tree must be lossless");
    parsed.errors.iter().map(|e| format!("{:?}: {}", e.range, e.message)).collect()
}

const SAMPLE: &str = r#"
use core::io;

#[copy]
struct Point { x: f64, y: f64 }

enum ParseError { Empty, BadDigit(u8) }
enum AppError { Parse(ParseError), Io(io::Error) }

impl Point {
    pub fn len(&self) -> f64 { sqrt(self.x * self.x + self.y * self.y) }
}

fn parse(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 { return Err(ParseError::Empty); }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 { return Err(ParseError::BadDigit(b)); }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

#[link(name = "m")]
extern "C" {
    fn sqrt(x: f64) -> f64;
}

fn main() -> Result<(), AppError> {
    let n = parse("123")?;
    let mut v: Vec<i32> = Vec::new();
    defer println("done");
    v.push(n);
    let p = unchecked { *ptr.offset(1) };
    match v.pop() {
        Some(x) => println("{}", x),
        None => {}
    }
    let big = a >> 2 << 1;
    let q: Vec<Vec<i32>> = Vec::<Vec<i32>>::new();
    println("n = {}, v = {}, p = {}", n, v, Point { x: 3.0, y: 4.0 });
    Ok(())
}
"#;

#[test]
fn sample_program_parses_without_errors() {
    assert_eq!(errors(SAMPLE), Vec::<String>::new());
}

/// A byte order mark at the start of a file is white space: the file parses as it does
/// without it, and the mark stays in the tree. Anywhere else it is no white space.
#[test]
fn a_leading_byte_order_mark_is_white_space() {
    let src = "\u{feff}fn main() {\r\n    println(\"bom\");\r\n}\r\n";
    assert_eq!(errors(src), Vec::<String>::new());
    let tokens = crate::lex(src);
    assert_eq!((tokens[0].kind, tokens[0].len), (crate::SyntaxKind::WHITESPACE, 3));
    assert_eq!(tokens[1].kind, crate::SyntaxKind::FN_KW);
    assert_eq!(errors("\u{feff}"), Vec::<String>::new());
    assert!(!errors("fn main() {}\n\u{feff}fn other() {}\n").is_empty());
}

#[test]
fn green_tree_roundtrips_through_encoding() {
    let parsed = parse(SAMPLE);
    let bytes = encode_green(&parsed.green);
    let decoded = decode_green(&bytes).expect("decodes");
    assert_eq!(decoded, parsed.green);
    assert!(decode_green(&bytes[..bytes.len() - 1]).is_none());
}

#[test]
fn ast_accessors() {
    let parsed = parse(SAMPLE);
    let file = parsed.tree();
    let items: Vec<ast::Item> = file.items().collect();
    assert_eq!(items.len(), 8);
    let ast::Item::Struct(point) = &items[1] else { panic!("expected struct") };
    assert!(ast::has_attr(point.syntax(), "copy"));
    assert_eq!(point.fields().count(), 2);
    let ast::Item::Fn(parse_fn) = &items[5] else { panic!("expected fn") };
    assert_eq!(parse_fn.name().unwrap().text(), "parse");
    let body = parse_fn.body().unwrap();
    assert_eq!(body.stmts().count(), 3);
    assert!(body.tail_expr().is_some());
    let ast::Item::ExternBlock(ext) = &items[6] else { panic!("expected extern") };
    assert_eq!(ext.abi().as_deref(), Some("C"));
    let link = ast::attrs(ext.syntax()).next().unwrap();
    assert_eq!(link.value_of("name").as_deref(), Some("m"));
}

#[test]
fn simple_fn() {
    check(
        "fn add(a: i32, b: i32) -> i32 { a + b * 2 }",
        expect![[r#"
            SOURCE_FILE@0..43
              FN@0..43
                FN_KW "fn"
                NAME@3..6
                  IDENT "add"
                PARAM_LIST@6..22
                  L_PAREN "("
                  PARAM@7..13
                    NAME@7..8
                      IDENT "a"
                    COLON ":"
                    PATH_TYPE@10..13
                      PATH@10..13
                        PATH_SEGMENT@10..13
                          NAME_REF@10..13
                            IDENT "i32"
                  COMMA ","
                  PARAM@15..21
                    NAME@15..16
                      IDENT "b"
                    COLON ":"
                    PATH_TYPE@18..21
                      PATH@18..21
                        PATH_SEGMENT@18..21
                          NAME_REF@18..21
                            IDENT "i32"
                  R_PAREN ")"
                RET_TYPE@23..29
                  ARROW "->"
                  PATH_TYPE@26..29
                    PATH@26..29
                      PATH_SEGMENT@26..29
                        NAME_REF@26..29
                          IDENT "i32"
                BLOCK_EXPR@30..43
                  L_BRACE "{"
                  BIN_EXPR@32..41
                    PATH_EXPR@32..33
                      PATH@32..33
                        PATH_SEGMENT@32..33
                          NAME_REF@32..33
                            IDENT "a"
                    PLUS "+"
                    BIN_EXPR@36..41
                      PATH_EXPR@36..37
                        PATH@36..37
                          PATH_SEGMENT@36..37
                            NAME_REF@36..37
                              IDENT "b"
                      STAR "*"
                      LITERAL@40..41
                        INT "2"
                  R_BRACE "}"
        "#]],
    );
}

#[test]
fn if_let_and_struct_literal_restriction() {
    check(
        "fn f() { if let Some(x) = y { x } else if a { S { b: 1 } } }",
        expect![[r#"
            SOURCE_FILE@0..60
              FN@0..60
                FN_KW "fn"
                NAME@3..4
                  IDENT "f"
                PARAM_LIST@4..6
                  L_PAREN "("
                  R_PAREN ")"
                BLOCK_EXPR@7..60
                  L_BRACE "{"
                  IF_EXPR@9..58
                    IF_KW "if"
                    LET_COND@12..27
                      LET_KW "let"
                      TUPLE_STRUCT_PAT@16..23
                        PATH@16..20
                          PATH_SEGMENT@16..20
                            NAME_REF@16..20
                              IDENT "Some"
                        L_PAREN "("
                        IDENT_PAT@21..22
                          NAME@21..22
                            IDENT "x"
                        R_PAREN ")"
                      EQ "="
                      PATH_EXPR@26..27
                        PATH@26..27
                          PATH_SEGMENT@26..27
                            NAME_REF@26..27
                              IDENT "y"
                    BLOCK_EXPR@28..33
                      L_BRACE "{"
                      PATH_EXPR@30..31
                        PATH@30..31
                          PATH_SEGMENT@30..31
                            NAME_REF@30..31
                              IDENT "x"
                      R_BRACE "}"
                    ELSE_KW "else"
                    IF_EXPR@39..58
                      IF_KW "if"
                      PATH_EXPR@42..43
                        PATH@42..43
                          PATH_SEGMENT@42..43
                            NAME_REF@42..43
                              IDENT "a"
                      BLOCK_EXPR@44..58
                        L_BRACE "{"
                        STRUCT_EXPR@46..56
                          PATH_EXPR@46..47
                            PATH@46..47
                              PATH_SEGMENT@46..47
                                NAME_REF@46..47
                                  IDENT "S"
                          STRUCT_EXPR_FIELD_LIST@48..56
                            L_BRACE "{"
                            STRUCT_EXPR_FIELD@50..54
                              NAME_REF@50..51
                                IDENT "b"
                              COLON ":"
                              LITERAL@53..54
                                INT "1"
                            R_BRACE "}"
                        R_BRACE "}"
                  R_BRACE "}"
        "#]],
    );
}

#[test]
fn recovers_from_missing_brace() {
    let errs = errors("fn a() { let x = 1;\nfn b() {}\n");
    assert_eq!(errs.len(), 1, "{errs:?}");
    let parsed = parse("fn a() { let x = 1;\nfn b() {}\n");
    assert_eq!(parsed.tree().items().count(), 2);
}

#[test]
fn recovers_from_incomplete_expression() {
    let src = "fn a() { let x = ; foo.; bar(1, ; }\nfn b() {}";
    let parsed = parse(src);
    assert_eq!(parsed.syntax().text().to_string(), src);
    assert!(!parsed.errors.is_empty());
    assert_eq!(parsed.tree().items().count(), 2);
}

#[test]
fn garbage_never_panics_or_loops() {
    for src in [
        "}}}} ) ] fn",
        "struct { , }",
        "enum E { A(, B { x }, }",
        "impl { fn }",
        "use a::{b, ::c};",
        "fn f( { match x { => , A => } }",
        "fn f() { x = = 3; let ; for in { } while { } }",
        "#[",
        "struct S { #[a] }",
        "struct S { #[a fn f() {}",
        "enum E { #[a(] , #[b] = 3 }",
        "extern { fn }",
        "fn f() { a.b.c::<; S { ; if { } else }",
        "'",
        "\"unterminated",
        "fn f() -> { [1; ] [ , ] (((( }",
    ] {
        let parsed = parse(src);
        assert_eq!(parsed.syntax().text().to_string(), src, "lossless for {src:?}");
    }
}

#[test]
fn attributes_on_fields_and_variants() {
    let src = r#"
#[reflect]
struct Player {
    /// Shown on the scoreboard.
    #[json(rename = "player_name")]
    pub name: String,
    #[range(min = 0, max = 100, -1.5, clamp, "text",)]
    #[hidden]
    hp: i32,
}

#[reflect]
enum State {
    #[label("resting")]
    Idle,
    Moving { #[unit("m/s")] dx: f32 },
}
"#;
    assert_eq!(errors(src), Vec::<String>::new());
    let parsed = parse(src);
    let items: Vec<ast::Item> = parsed.tree().items().collect();
    let ast::Item::Struct(player) = &items[0] else { panic!("expected struct") };
    let fields: Vec<ast::Field> = player.fields().collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].name().unwrap().text(), "name");
    assert_eq!(ast::doc_comment(fields[0].syntax()).as_deref(), Some("Shown on the scoreboard."));
    assert!(ast::is_pub(fields[0].syntax()));
    let arg =
        |key: &str, value: &str| ast::AttrArg { key: key.to_string(), value: value.to_string() };
    let json = ast::attrs(fields[0].syntax()).next().unwrap();
    assert_eq!(json.name().as_deref(), Some("json"));
    assert_eq!(json.args(), Some(vec![arg("rename", "player_name")]));
    let on_hp: Vec<ast::Attr> = ast::attrs(fields[1].syntax()).collect();
    assert_eq!(
        on_hp[0].args(),
        Some(vec![
            arg("min", "0"),
            arg("max", "100"),
            arg("", "-1.5"),
            arg("clamp", ""),
            arg("", "text")
        ])
    );
    assert_eq!(on_hp[1].args(), Some(Vec::new()));

    let ast::Item::Enum(state) = &items[1] else { panic!("expected enum") };
    let variants: Vec<ast::Variant> = state.variants().collect();
    assert_eq!(variants.len(), 2);
    assert_eq!(
        ast::attrs(variants[0].syntax()).next().unwrap().args(),
        Some(vec![arg("", "resting")])
    );
    let dx = variants[1].record_fields().unwrap().fields().next().unwrap();
    assert!(ast::has_attr(dx.syntax(), "unit"));
}

#[test]
fn doc_comments_keep_the_layout_of_their_text() {
    let src = "//! Shapes and their sizes.\n//!\n//!     area(1.0)\n\n// not part of it\n\
               use core::io;\n\n/// Size of a square.\n///\n/// ```\n/// if big {\n///     area(2.0)\n/// }\n/// ```\n\
               pub fn area(side: f64) -> f64 { side * side }\n";
    assert_eq!(errors(src), Vec::<String>::new());
    let file = parse(src).tree();
    assert_eq!(file.module_doc().as_deref(), Some("Shapes and their sizes.\n\n    area(1.0)"));
    let ast::Item::Fn(area) = file.items().nth(1).unwrap() else { panic!("expected fn") };
    assert_eq!(
        ast::doc_comment(area.syntax()).as_deref(),
        Some("Size of a square.\n\n```\nif big {\n    area(2.0)\n}\n```")
    );

    assert_eq!(parse("fn main() {}\n//! too late\n").tree().module_doc(), None);
    assert_eq!(parse("").tree().module_doc(), None);
}

#[test]
fn attribute_arguments_that_are_not_data() {
    let parsed =
        parse("struct S { #[a(b = c)] x: i32, #[a(1 + 2)] y: i32, #[a(,)] z: i32, #[a()] w: i32 }");
    let ast::Item::Struct(s) = parsed.tree().items().next().unwrap() else {
        panic!("expected struct")
    };
    let args: Vec<_> = s.fields().map(|f| ast::attrs(f.syntax()).next().unwrap().args()).collect();
    assert_eq!(args, vec![None, None, None, Some(Vec::new())]);
}

#[test]
fn traits_bounds_and_impls() {
    check(
        "trait Shape: Named { type Out; fn area(&self) -> f64; }",
        expect![[r#"
            SOURCE_FILE@0..55
              TRAIT@0..55
                TRAIT_KW "trait"
                NAME@6..11
                  IDENT "Shape"
                COLON ":"
                TYPE_BOUND_LIST@13..18
                  TYPE_BOUND@13..18
                    PATH@13..18
                      PATH_SEGMENT@13..18
                        NAME_REF@13..18
                          IDENT "Named"
                L_BRACE "{"
                ASSOC_TYPE@21..30
                  IDENT "type"
                  NAME@26..29
                    IDENT "Out"
                  SEMI ";"
                FN@31..53
                  FN_KW "fn"
                  NAME@34..38
                    IDENT "area"
                  PARAM_LIST@38..45
                    L_PAREN "("
                    SELF_PARAM@39..44
                      AMP "&"
                      SELF_KW "self"
                    R_PAREN ")"
                  RET_TYPE@46..52
                    ARROW "->"
                    PATH_TYPE@49..52
                      PATH@49..52
                        PATH_SEGMENT@49..52
                          NAME_REF@49..52
                            IDENT "f64"
                  SEMI ";"
                R_BRACE "}"
        "#]],
    );
    check(
        "impl<T: A + ?Sized> Add<T> for &dyn It<Item = T> where T: B {}",
        expect![[r#"
            SOURCE_FILE@0..62
              IMPL@0..62
                IMPL_KW "impl"
                GENERIC_PARAMS@4..19
                  LT "<"
                  GENERIC_PARAM@5..18
                    NAME@5..6
                      IDENT "T"
                    COLON ":"
                    TYPE_BOUND_LIST@8..18
                      TYPE_BOUND@8..9
                        PATH@8..9
                          PATH_SEGMENT@8..9
                            NAME_REF@8..9
                              IDENT "A"
                      PLUS "+"
                      TYPE_BOUND@12..18
                        QUESTION "?"
                        PATH@13..18
                          PATH_SEGMENT@13..18
                            NAME_REF@13..18
                              IDENT "Sized"
                  GT ">"
                TRAIT_REF@20..26
                  PATH_TYPE@20..26
                    PATH@20..26
                      PATH_SEGMENT@20..26
                        NAME_REF@20..23
                          IDENT "Add"
                        GENERIC_ARGS@23..26
                          LT "<"
                          PATH_TYPE@24..25
                            PATH@24..25
                              PATH_SEGMENT@24..25
                                NAME_REF@24..25
                                  IDENT "T"
                          GT ">"
                FOR_KW "for"
                REF_TYPE@31..48
                  AMP "&"
                  DYN_TYPE@32..48
                    DYN_KW "dyn"
                    TYPE_BOUND@36..48
                      PATH@36..48
                        PATH_SEGMENT@36..48
                          NAME_REF@36..38
                            IDENT "It"
                          GENERIC_ARGS@38..48
                            LT "<"
                            ASSOC_TYPE_ARG@39..47
                              NAME_REF@39..43
                                IDENT "Item"
                              EQ "="
                              PATH_TYPE@46..47
                                PATH@46..47
                                  PATH_SEGMENT@46..47
                                    NAME_REF@46..47
                                      IDENT "T"
                            GT ">"
                WHERE_CLAUSE@49..59
                  WHERE_KW "where"
                  WHERE_PRED@55..59
                    PATH_TYPE@55..56
                      PATH@55..56
                        PATH_SEGMENT@55..56
                          NAME_REF@55..56
                            IDENT "T"
                    COLON ":"
                    TYPE_BOUND_LIST@58..59
                      TYPE_BOUND@58..59
                        PATH@58..59
                          PATH_SEGMENT@58..59
                            NAME_REF@58..59
                              IDENT "B"
                L_BRACE "{"
                R_BRACE "}"
        "#]],
    );
}

#[test]
fn trait_syntax_through_the_ast() {
    let src = "\
pub trait Shape<U>: Named + Sized where U: Clone {
    type Out;
    fn area(&self) -> f64;
    fn twice(&self) -> f64 { self.area() * 2.0 }
}
impl<T: Shape<i32, Out = T>> Shape<i32> for Vec<T> where T: Named {
    type Out = T;
    fn area(&self) -> f64 { 0.0 }
}
impl Circle { fn new() -> Circle { Circle {} } }
fn total<T: Shape<i32> + Named, U>(items: &Vec<T>, d: &dyn Named) -> f64 where U: ?Sized { 0.0 }
";
    let parsed = parse(src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let items: Vec<ast::Item> = parsed.tree().items().collect();
    let ast::Item::Trait(tr) = &items[0] else { panic!("expected a trait") };
    assert_eq!(tr.name().unwrap().text(), "Shape");
    assert_eq!(tr.supertraits().count(), 2);
    assert_eq!(tr.where_clause().unwrap().preds().count(), 1);
    assert_eq!(tr.assoc_types().count(), 1);
    let fns: Vec<ast::Fn> = tr.fns().collect();
    assert!(fns[0].body().is_none() && fns[1].body().is_some());
    assert_eq!(tr.members().count(), 3);

    let ast::Item::Impl(imp) = &items[1] else { panic!("expected an impl") };
    let trait_path = imp.trait_ref().unwrap().path().unwrap();
    assert_eq!(trait_path.segments().next().unwrap().text().as_deref(), Some("Shape"));
    assert_eq!(imp.target().unwrap().syntax().text().to_string(), "Vec<T>");
    assert!(imp.assoc_types().next().unwrap().ty().is_some());
    let param = imp.generic_params().unwrap().params().next().unwrap();
    let bound = param.bounds().next().unwrap();
    let args = bound.path().unwrap().segments().next().unwrap().generic_args().unwrap();
    assert_eq!(args.types().count(), 1);
    assert_eq!(args.assoc_args().next().unwrap().name_ref().unwrap().text(), "Out");

    let ast::Item::Impl(inherent) = &items[2] else { panic!("expected an impl") };
    assert!(inherent.trait_ref().is_none());
    assert_eq!(inherent.target().unwrap().syntax().text().to_string(), "Circle");

    let ast::Item::Fn(f) = &items[3] else { panic!("expected a function") };
    let pred = f.where_clause().unwrap().preds().next().unwrap();
    assert!(pred.bounds().next().unwrap().is_maybe());
    let dyn_param = f.param_list().unwrap().params().nth(1).unwrap();
    let Some(ast::Type::Ref(r)) = dyn_param.ty() else { panic!("expected a reference") };
    assert!(matches!(r.ty(), Some(ast::Type::Dyn(_))));
}

#[test]
fn trait_syntax_recovers() {
    // `type` stays an ordinary name everywhere else
    assert!(errors("fn f(type: i32) -> i32 { let type = type; type }").is_empty());
    assert_eq!(errors("trait { fn a(&self); }"), vec!["6..7: expected a name"]);
    assert_eq!(
        errors("trait A { let x = 1; }\nfn main() {}")[0],
        "10..13: expected a method (`fn`) or an associated type (`type`)"
    );
    assert_eq!(parse("trait A { let x = 1; }\nfn main() {}").tree().items().count(), 2);
    assert_eq!(errors("fn f<T: >() {}"), vec!["8..9: expected a trait"]);
    assert_eq!(errors("fn f(x: &dyn) {}"), vec!["12..13: expected a trait"]);
    // an unfinished trait does not swallow the next item
    let parsed = parse("trait A {\nstruct B {}\n");
    assert_eq!(parsed.tree().items().count(), 2);
}

/// `&&` is one token, so in front of an expression it stands for two references, as it does
/// in front of a type; between two operands it stays the logical operator.
#[test]
fn two_ampersands_before_an_expression_are_two_references() {
    for src in [
        "fn f() { let a = &&x; }",
        "fn f() { let a = &&mut x; }",
        "fn f() { let a = &&&x; }",
        "fn f() { let a = b && &c; }",
    ] {
        assert_eq!(errors(src), Vec::<String>::new(), "{src}");
    }
    let refs = |src: &str| {
        parse(src)
            .syntax()
            .descendants()
            .filter(|n| n.kind() == crate::SyntaxKind::REF_EXPR)
            .count()
    };
    assert_eq!(refs("fn f() { let a = &&x; }"), 2);
    assert_eq!(refs("fn f() { let a = &&mut x; }"), 2);
    assert_eq!(refs("fn f() { let a = &&&x; }"), 3);
    assert_eq!(refs("fn f() { let a = b && &c; }"), 1);
}

fn height(node: &crate::SyntaxNode) -> usize {
    // iterative: a recursive walk is what the limit protects
    let mut deepest = 0;
    let mut stack = vec![(node.clone(), 1)];
    while let Some((n, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        stack.extend(n.children().map(|c| (c, depth + 1)));
    }
    deepest
}

/// Parse on a thread with the stack the compiler's own threads have.
fn parse_deep(src: String) -> (usize, Vec<String>) {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            let parsed = parse(&src);
            assert_eq!(parsed.syntax().text().to_string(), src, "tree must be lossless");
            (height(&parsed.syntax()), parsed.errors.iter().map(|e| e.message.clone()).collect())
        })
        .unwrap()
        .join()
        .unwrap()
}

/// Code nested deeper than the limit gives one error and a tree no taller than the limit,
/// however it is nested; the code after it is parsed as usual.
#[test]
fn nesting_deeper_than_the_limit_is_one_error() {
    let n = 100_000;
    let cases = [
        ("parentheses", format!("fn f() {{ let x = {}1{}; }}", "(".repeat(n), ")".repeat(n))),
        ("operators", format!("fn f() {{ let x = 1{}; }}", " + 1".repeat(n))),
        ("calls", format!("fn f() {{ let x = a{}; }}", ".b()".repeat(n))),
        ("prefixes", format!("fn f() {{ let x = {}y; }}", "-".repeat(n))),
        ("references", format!("fn f() {{ let x = {}y; }}", "& ".repeat(n))),
        ("types", format!("fn f(x: {}i32) {{}}", "&".repeat(n))),
        ("generics", format!("fn f(x: {}i32{}) {{}}", "Vec<".repeat(n), ">".repeat(n))),
        ("patterns", format!("fn f() {{ let {}x{} = 1; }}", "(".repeat(n), ")".repeat(n))),
        ("blocks", format!("fn f() {{ {}{} }}", "{ ".repeat(n), "} ".repeat(n))),
        ("arrays", format!("fn f() {{ let x = {}1{}; }}", "[".repeat(n), "]".repeat(n))),
    ];
    for (what, body) in cases {
        let (tall, errors) = parse_deep(format!("{body}\nfn after() {{ let y = 2; }}\n"));
        // the nodes the parser opens while it unwinds from the hidden part are empty, and add
        // a few levels at most
        assert!(tall <= crate::parser::MAX_DEPTH + 8, "{what}: the tree is {tall} tall");
        assert_eq!(errors.len(), 1, "{what}: {errors:?}");
        assert!(errors[0].contains("nested too deeply"), "{what}: {errors:?}");
    }
}

/// Nesting below the limit is parsed as written.
#[test]
fn nesting_below_the_limit_is_kept() {
    let n = 200;
    for body in [
        format!("fn f() {{ let x = {}1{}; }}", "(".repeat(n), ")".repeat(n)),
        format!("fn f() {{ let x = 1{}; }}", " + 1".repeat(n)),
        format!("fn f() {{ {}{} }}", "{ ".repeat(n / 4), "} ".repeat(n / 4)),
    ] {
        let (tall, errors) = parse_deep(body);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(tall > n / 4);
    }
}

#[test]
fn string_literals_normalize_crlf_line_endings_but_keep_escapes() {
    assert_eq!(crate::unescape_string("\"one\r\ntwo\r\n\"").unwrap(), "one\ntwo\n");
    assert_eq!(crate::unescape_string("\"one\\r\\ntwo\"").unwrap(), "one\r\ntwo");
    assert_eq!(crate::unescape_c_string("\"a\r\nb\\r\\n\"").unwrap(), b"a\nb\r\n");
}

#[test]
fn struct_update_base() {
    let src = "fn f() { let a = S { a: 1, ..base() }; let b = T { ..d }; if x == U { .. } {} }";
    let parsed = parse(src);
    let exprs: Vec<ast::StructExpr> =
        parsed.syntax().descendants().filter_map(ast::StructExpr::cast).collect();
    assert_eq!(exprs.len(), 2, "a struct literal cannot stand in an `if` header");
    assert_eq!(exprs[0].fields().count(), 1);
    let base = exprs[0].base().and_then(|b| b.expr()).unwrap();
    assert_eq!(base.syntax().text().to_string(), "base()");
    assert_eq!(exprs[1].fields().count(), 0);
    assert_eq!(exprs[1].base().and_then(|b| b.expr()).unwrap().syntax().text().to_string(), "d");
    let errs = errors("fn f() { S { ..b, }; }");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("must come last"), "{errs:?}");
    let errs = errors("fn f() { S { a: 1, .. }; }");
    assert!(errs.iter().any(|e| e.contains("expected an expression")), "{errs:?}");
}

#[test]
fn type_alias_items() {
    let parsed =
        parse("pub type Map2<V> = Map<String, V>;\ntype Meters = f32;\nfn type_of(type: i32) {}");
    let aliases: Vec<ast::TypeAlias> =
        parsed.syntax().descendants().filter_map(ast::TypeAlias::cast).collect();
    assert_eq!(aliases.len(), 2);
    assert_eq!(aliases[0].name().unwrap().text(), "Map2");
    assert_eq!(aliases[0].generic_params().unwrap().syntax().text().to_string(), "<V>");
    assert_eq!(aliases[0].ty().unwrap().syntax().text().to_string(), "Map<String, V>");
    assert!(ast::is_pub(aliases[0].syntax()));
    assert_eq!(aliases[1].ty().unwrap().syntax().text().to_string(), "f32");
    assert!(
        errors("type A = ;").iter().any(|e| e.contains("expected a type")),
        "{:?}",
        errors("type A = ;")
    );
    assert!(!errors("type A i32;").is_empty());
}

#[test]
fn schema_api_and_openapi_items() {
    let src = r#"
pub schema Email = String where { format: "email", max_len: 254 };

#[strict]
pub schema struct User {
    pub email: Email,
    pub name: String where { min_len: 1, max_len: 120 },
}

pub schema enum Payment by "kind" {
    Card { last4: String },
    Bank { iban: String },
}

pub schema enum Envelope by "type" content "data" {
    Ping,
}

pub schema enum AnyId untagged {
    Num(u64),
    Text(String),
}

pub api PetStore {
    info {
        title: "Pet Store",
        version: "1.0.0",
    }
    security BearerAuth: http(bearer, format: "JWT");
    GET "/pets/{id}" as get_pet(
        path id: String,
        header "X-Request-Id" req_id: Option<String>,
    ) -> {
        200: User,
        404: String,
    };
}

pub openapi petstore from "../specs/petstore.yaml";

fn contextual_ok(schema: i32, api: i32, openapi: i32, by: i32, body: i32) -> i32 {
    schema + api + openapi + by + body
}
"#;
    assert_eq!(errors(src), Vec::<String>::new());
    let items: Vec<ast::Item> = parse(src).tree().items().collect();
    assert_eq!(items.len(), 8);

    let ast::Item::SchemaNewtype(email) = &items[0] else { panic!("expected SchemaNewtype") };
    assert_eq!(email.name().unwrap().text(), "Email");
    assert_eq!(email.schema_where().unwrap().constraints().count(), 2);

    let ast::Item::Struct(user) = &items[1] else { panic!("expected schema struct") };
    assert!(user.is_schema());
    let fields: Vec<_> = user.fields().collect();
    assert!(fields[1].schema_where().is_some());

    let ast::Item::Enum(pay) = &items[2] else { panic!("expected schema enum") };
    assert!(pay.is_schema());
    assert_eq!(
        pay.tag_clause().unwrap().kind(),
        Some(ast::TagClauseKind::Internal { tag: "kind".to_string() })
    );

    let ast::Item::Enum(env) = &items[3] else { panic!("expected adjacent enum") };
    assert_eq!(
        env.tag_clause().unwrap().kind(),
        Some(ast::TagClauseKind::Adjacent { tag: "type".to_string(), content: "data".to_string() })
    );

    let ast::Item::Enum(any_id) = &items[4] else { panic!("expected untagged enum") };
    assert_eq!(any_id.tag_clause().unwrap().kind(), Some(ast::TagClauseKind::Untagged));

    let ast::Item::ApiDecl(api) = &items[5] else { panic!("expected ApiDecl") };
    assert_eq!(api.name().unwrap().text(), "PetStore");
    assert_eq!(api.routes().count(), 1);
    let route = api.routes().next().unwrap();
    assert_eq!(route.method().unwrap().0, "GET");
    assert_eq!(route.path().unwrap().0, "/pets/{id}");
    assert_eq!(route.params().count(), 2);
    assert_eq!(route.responses().count(), 2);

    let ast::Item::OpenApiImport(imp) = &items[6] else { panic!("expected OpenApiImport") };
    assert_eq!(imp.name().unwrap().text(), "petstore");
    assert_eq!(imp.path().as_deref(), Some("../specs/petstore.yaml"));
}
