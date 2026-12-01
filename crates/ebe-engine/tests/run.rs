//! Running a program: what it writes and how it ends. How programs behave inside is tested
//! in `tests/lang/src/programs`.

mod common;

use common::run;

#[test]
fn exit_code_from_extern_call() {
    let out = run(
        r#"
extern "C" {
    fn puts(s: *u8) -> i32;
}

fn add(a: i32, b: i32) -> i32 { a + b }

fn main() {
    unchecked { puts(c"hello from ebe"); }
    if add(2, 3) != 5 { unchecked { puts(c"bad"); } }
}
"#,
    );
    // C's standard output writes a newline as CRLF on Windows
    assert_eq!(out.stdout.replace("\r\n", "\n"), "hello from ebe\n");
    assert_eq!(out.code, 0);
}

#[test]
fn question_mark_in_main_reports_the_error() {
    let out = run(
        r#"
enum ParseError { Empty, BadDigit(u8) }
enum AppError { Parse(ParseError) }

fn parse(s: str) -> Result<i32, ParseError> {
    if s.len() == 0 { return Err(ParseError::Empty); }
    let mut n = 0;
    for b in s.bytes() {
        if b < 48 || b > 57 { return Err(ParseError::BadDigit(b)); }
        n = n * 10 + (b - 48) as i32;
    }
    Ok(n)
}

fn double(s: str) -> Result<i32, AppError> {
    let n = parse(s)?;
    Ok(n * 2)
}

fn main() -> Result<(), AppError> {
    println("{}", double("21")?);
    double("x")?;
    println("unreachable");
    Ok(())
}
"#,
    );
    assert_eq!(out.stdout, "42\n");
    assert_eq!(out.stderr, "Error: Parse(BadDigit(120))\n");
    assert_eq!(out.code, 1);
}
